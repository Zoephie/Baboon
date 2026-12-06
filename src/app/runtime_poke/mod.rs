//! Campaign Evolved CU2 runtime poking.
//!
//! This module intentionally implements constrained patching, not tag
//! injection. It can alter bytes in allocations the game already owns, but it
//! never allocates remote memory, resizes a block or data payload, or
//! registers a new tag, and it refuses any destination that is not already
//! writable. It cannot promise the page protection never changes: a region
//! can be re-protected between the check and the write, and the system's
//! cross-process write may itself lift a read-only page for the copy.
//!
//! Everything above `platform` — the profiles, the planner, the transaction
//! engine — is plain byte work, but only the Windows `platform` drives it
//! against a live process. Elsewhere only the tests reach it, so a non-Windows
//! build would report the lot as dead; Windows builds still lint it.
#![cfg_attr(not(windows), allow(dead_code))]

use super::*;
use crate::app::shell::{WorkerMessage, spawn_worker};
use crate::app::kits::KitId;
use crate::app::compare::{element_fingerprint, shallow_fingerprint};

const PROCESS_NAME: &str = "HaloCampaignEvolved.exe";
const TAG_DLL_NAME: &str = "HaloSimulation_tag_release.dll";
const TAG_ENTRY_SIZE: usize = 0x30;
const TAG_ENTRY_GROUP_OFFSET: u64 = 0x04;
const TAG_ENTRY_NAME_OFFSET: u64 = 0x10;
const TAG_ENTRY_ROOT_OFFSET: u64 = 0x18;
const MAX_RUNTIME_TAGS: usize = 0x1_0000;
const MAX_RUNTIME_NAME: usize = 4096;
const RUNTIME_PAGE_SIZE: u64 = 0x1000;
const MAX_RUNTIME_NAME_POOL_SPAN: usize = 64 * 1024 * 1024;
const STRING_ID_BUCKET_COUNT: usize = 1_046_528;
const STRING_ID_MAX_ENTRIES: usize = 523_264;
const STRING_ID_VALUE_SIZE: usize = 4;
const STRING_ID_TABLE_HEADER_SIZE: usize = 0x38;
const STRING_ID_NODE_SIZE: usize = 0x1c;
const STRING_ID_STORAGE_CAPACITY: usize = 26_163_200;
const STRING_ID_MAX_NAME_BYTES: usize = 127;
const STRING_ID_BUILTIN_COUNT: usize = 2_678;
const STRING_ID_SET_ZERO_BUILTIN_COUNT: u32 = 1_068;

#[derive(Clone, Debug)]
pub(in crate::app) struct PokePatch {
    pub(in crate::app) address: u64,
    pub(in crate::app) expected: Vec<u8>,
    pub(in crate::app) edited: Vec<u8>,
    pub(in crate::app) field_path: String,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct PokePlan {
    profile: RuntimeBuildProfile,
    identity: RuntimeIdentity,
    tag_path: String,
    group_tag: u32,
    tag_handle: u32,
    tag_entry_address: u64,
    tag_name_pointer: u64,
    root_address: u64,
    pub(in crate::app) patches: Vec<PokePatch>,
    chain_originals: Vec<Option<Vec<u8>>>,
    /// The live tags the plan's reference values name, as preflight found
    /// them. The destination being unchanged says nothing about whether a
    /// handle still names the same tag when Poke is finally clicked.
    reference_targets: Vec<RuntimeTag>,
    /// The registry state the plan's string-id values were resolved in;
    /// `None` when the plan writes no string id.
    string_id_registry: Option<StringIdRegistry>,
}

impl PokePlan {
    pub(in crate::app) fn byte_count(&self) -> usize {
        self.patches.iter().map(|patch| patch.edited.len()).sum()
    }
}

#[derive(Clone, Debug)]
pub(in crate::app) struct LastPoke {
    plan: PokePlan,
    originals: Vec<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct PokeReport {
    pub(in crate::app) written_fields: usize,
    pub(in crate::app) written_bytes: usize,
    pub(in crate::app) skipped_fields: usize,
    pub(in crate::app) message: String,
}

impl PokeReport {
    fn status(&self) -> String {
        format!(
            "{}: {} field(s), {} byte(s), {} no-op(s)",
            self.message, self.written_fields, self.written_bytes, self.skipped_fields
        )
    }
}

pub(in crate::app) struct PokeDialog {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: String,
    pub(in crate::app) state: PokeDialogState,
    /// The "Don't ask again" tick. Kept on the dialog because it has to
    /// survive from the frame it is ticked to the frame Poke is clicked.
    pub(in crate::app) dont_ask: bool,
    /// The preflight this dialog waits for. Only that preflight's answer may
    /// fill it: an older one for the same tag would show a stale plan.
    pub(in crate::app) preflight: u64,
}

/// Numbers every preflight, process-wide, so a dialog reopened on the same tag
/// cannot take an earlier preflight's plan.
static NEXT_POKE_PREFLIGHT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_poke_preflight() -> u64 {
    NEXT_POKE_PREFLIGHT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(in crate::app) enum PokeDialogState {
    Scanning,
    Ready(Box<PokePlan>),
    Writing,
    Error(String),
}

struct PokeRequest {
    kit: KitId,
    key: String,
    source: TagSource,
    /// Shared with the source, not copied.
    entries: Arc<Vec<TagEntry>>,
    entry: TagEntry,
    /// The open document's tag, shared; the worker drops it when done.
    edited: Arc<TagFile>,
    prior: Option<LastPoke>,
}

/// What the poke window can ask for.
pub(in crate::app) enum PokeCommand {
    /// Write the plan on show. With `stop_asking`, also turn the confirmation
    /// off for later pokes — applied only here, when the user commits, so
    /// cancelling out of the dialog never disarms the next one.
    Confirm { stop_asking: bool },
}

impl Baboon {
    pub(in crate::app) fn apply_poke_command(&mut self, command: &PokeCommand, ctx: &egui::Context) {
        match command {
            PokeCommand::Confirm { stop_asking } => {
                if *stop_asking && self.model.prefs.confirm_runtime_poke {
                    self.model.prefs.confirm_runtime_poke = false;
                    self.persist_prefs_if_changed();
                }
                self.confirm_poke(&ctx.clone());
            }
        }
    }
}

/// Memory poking: the record that undoes the last poke, and whether a poke or
/// its undo is running. The poke dialog is in the host.
pub(in crate::app) struct PokeFeature {
    /// The newest guarded, process-bound undo record: what Undo Last Poke
    /// undoes. Never persisted to a project.
    pub(in crate::app) last_poke: Option<LastPoke>,
    /// The records of earlier pokes, one per tag, oldest first. A poke of
    /// another tag used to replace the only record, so the first tag stayed
    /// patched in the game while its next plan, with no record, read the
    /// leftover poke as the shipped value.
    pub(in crate::app) earlier_pokes: Vec<LastPoke>,
    pub(in crate::app) poke_direct_running: bool,
    pub(in crate::app) poke_undo_running: bool,
}

impl PokeFeature {
    /// Keep `last` as the newest record. The newest record of another tag
    /// moves to the earlier ones; an earlier record of `last`'s own tag goes,
    /// since `last` carries its originals forward.
    pub(in crate::app) fn record(&mut self, last: LastPoke) {
        self.earlier_pokes.retain(|earlier| !same_poked_tag(earlier, &last));
        if let Some(previous) = self.last_poke.take()
            && !same_poked_tag(&previous, &last)
        {
            self.earlier_pokes.push(previous);
        }
        self.last_poke = Some(last);
    }

    /// The record of the newest poke of the tag at `path` in `group_tag`, if
    /// any.
    pub(in crate::app) fn record_for(&self, path: &str, group_tag: u32) -> Option<&LastPoke> {
        let path = normalize_tag_path(path);
        self.last_poke
            .iter()
            .chain(self.earlier_pokes.iter().rev())
            .find(|record| record.plan.group_tag == group_tag && record.plan.tag_path == path)
    }
}

/// Whether two records poked the same live tag.
fn same_poked_tag(a: &LastPoke, b: &LastPoke) -> bool {
    a.plan.identity == b.plan.identity
        && a.plan.group_tag == b.plan.group_tag
        && a.plan.tag_path == b.plan.tag_path
}

impl Model {
    pub(super) fn can_poke_current_tag(&self) -> bool {
        cfg!(windows)
            && self
                .selected_entry()
                .is_some_and(|entry| matches!(entry.location, TagEntryLocation::Container { .. }))
            && self
                .kits
                .get(self.active)
                .and_then(|kit| kit.selected_key.as_ref())
                .is_some_and(|key| self.kits[self.active].parsed_tags.contains_key(key))
    }
}

mod index;
mod memory;
mod planner;
mod profiles;
mod transaction;
mod ui;

#[cfg(windows)]
#[path = "platform/windows.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "platform/other.rs"]
mod platform;

pub(in crate::app) use index::*;
use memory::*;
use planner::*;
pub(in crate::app) use profiles::*;
#[cfg_attr(not(windows), allow(unused_imports))]
use transaction::*;

#[cfg(test)]
mod tests;
