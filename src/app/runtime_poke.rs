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

#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct RuntimeBuildProfile {
    pub(in crate::app) label: &'static str,
    /// Recorded with the measurement, never consulted: see [`PROFILES`].
    #[expect(dead_code, reason = "recorded with the measurement, never consulted")]
    host_sha256: &'static str,
    dll_sha256: &'static str,
    tag_table_pointer_rva: u64,
    segment_table_rva: u64,
    string_id_storage_rva: u64,
    string_id_storage_used_rva: u64,
    string_id_strings_rva: u64,
    string_id_count_rva: u64,
    string_id_mapping_table_rva: u64,
    string_id_builtin_table_rva: u64,
}

/// Every build the runtime poker knows how to address, newest first.
///
/// A build is selected by the SHA-256 of the tag module alone — that is the
/// image every RVA below is an offset into. `host_sha256` records which
/// executable the measurement was taken against and is not consulted, which is
/// what lets one set of RVAs serve both the Steam and XboxApp packagings of the
/// same tag module. The RVAs mean nothing for any other tag module.
const PROFILES: &[RuntimeBuildProfile] = &[
    STEAM_2026_08_11_PROFILE,
    STEAM_2026_07_25_PROFILE,
    CU2_PROFILE,
    CU2_XBOXAPP_PROFILE,
];

/// Tag module built 2026-08-11.
///
/// Every RVA below is *the same value* as the 2026-07-25 profile, which is a
/// claim that has to be earned rather than assumed. The two modules are the
/// same size to the byte with every section at the same virtual address, and
/// `.reloc` is identical, so no relocated pointer changed address. `.text` got
/// one 16-byte insertion at 0x1C0AA0, displacing everything up to 0x5C75EC by
/// +0x10 and leaving the rest in place. Measured against that:
///
/// * Each address here is reached by exactly as many RIP-relative instructions
///   in the new module as in the old (1244, 3776, 11, 12, 7, 9, 12 and 2
///   respectively), matching one-for-one under the +0x10 displacement. A global
///   that had moved would have lost every reference to its old address.
/// * All 53 `string_id` reference sites sit in functions that disassemble
///   instruction-for-instruction identically once the code shift is normalised
///   away, so the hardcoded bucket/entry/storage/builtin constants above still
///   describe this build.
/// * 32,639 of 33,052 `.pdata` functions are identical under that
///   normalisation; every remaining difference is either in the two churn
///   clusters at the shift boundaries or trailing jump-table data decoded as
///   code, none of it structural.
const STEAM_2026_08_11_PROFILE: RuntimeBuildProfile = RuntimeBuildProfile {
    label: "Steam post-CU2 (tag module 2026.08.11)",
    host_sha256: "EB1DACA659207F2B5C8A6FD922917195AE9C8AE19E771E396E08906282A4B152",
    dll_sha256: "C8C144404ADF61A9DE821C996682A7E66ABADD7E530397D3BBDE31C123203BF7",
    tag_table_pointer_rva: 0x0182_D1E8,
    segment_table_rva: 0x02C2_CCC0,
    string_id_storage_rva: 0x0135_7490,
    string_id_storage_used_rva: 0x0135_7498,
    string_id_strings_rva: 0x0135_74A0,
    string_id_count_rva: 0x0135_74A8,
    string_id_mapping_table_rva: 0x0135_74C0,
    string_id_builtin_table_rva: 0x0082_F0A0,
};

/// Tag module built 2026-07-25 (the update that shipped after CU2). The game
/// embeds no build number, so the label carries the tag module's PE date.
const STEAM_2026_07_25_PROFILE: RuntimeBuildProfile = RuntimeBuildProfile {
    label: "Steam post-CU2 (tag module 2026.07.25)",
    host_sha256: "4D20DC56611B29CD710D591C86CF5DE55B914EB986838C42E719B82CCD367753",
    dll_sha256: "82B8A3A006BA3F981D6857DC7F4E4E929AE5282587F31F92F77A3FA78F4B2DAC",
    tag_table_pointer_rva: 0x0182_D1E8,
    segment_table_rva: 0x02C2_CCC0,
    string_id_storage_rva: 0x0135_7490,
    string_id_storage_used_rva: 0x0135_7498,
    string_id_strings_rva: 0x0135_74A0,
    string_id_count_rva: 0x0135_74A8,
    string_id_mapping_table_rva: 0x0135_74C0,
    string_id_builtin_table_rva: 0x0082_F0A0,
};

const CU2_XBOXAPP_PROFILE: RuntimeBuildProfile = RuntimeBuildProfile {
    label: "XboxApp post-CU2 (tag module 2026.07.25)",
    host_sha256: "n/a",
    dll_sha256: "6F34B317BB5CDDE87A1A0DB4D5CAFADC78C3C2C9EC6658819FAE11D9F666C595",
    tag_table_pointer_rva: 0x0182_D1E8,
    segment_table_rva: 0x02C2_CCC0,
    string_id_storage_rva: 0x0135_7490,
    string_id_storage_used_rva: 0x0135_7498,
    string_id_strings_rva: 0x0135_74A0,
    string_id_count_rva: 0x0135_74A8,
    string_id_mapping_table_rva: 0x0135_74C0,
    string_id_builtin_table_rva: 0x0082_F0A0,
};

const CU2_PROFILE: RuntimeBuildProfile = RuntimeBuildProfile {
    label: "Steam CU2 2026.06.26.1097863.1",
    host_sha256: "0670FAA751E2553940B90DF6BE43D3B0FF59EA87F22155CF3C3FE9D439367F1D",
    dll_sha256: "8EE1A37F6F0BC89241F47946546EDCA798962F81E2D06B386196BC75DE991705",
    tag_table_pointer_rva: 0x0182_E1E8,
    segment_table_rva: 0x02C2_DCC0,
    string_id_storage_rva: 0x0135_8470,
    string_id_storage_used_rva: 0x0135_8478,
    string_id_strings_rva: 0x0135_8480,
    string_id_count_rva: 0x0135_8488,
    string_id_mapping_table_rva: 0x0135_84A0,
    string_id_builtin_table_rva: 0x0083_0060,
};

impl RuntimeBuildProfile {
    fn rvas(&self) -> [u64; 8] {
        [
            self.tag_table_pointer_rva,
            self.segment_table_rva,
            self.string_id_storage_rva,
            self.string_id_storage_used_rva,
            self.string_id_strings_rva,
            self.string_id_count_rva,
            self.string_id_mapping_table_rva,
            self.string_id_builtin_table_rva,
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RuntimeIdentity {
    process_id: u32,
    creation_time: u64,
    module_base: u64,
    tag_table: u64,
}

#[derive(Clone, Debug)]
struct RuntimeTag {
    path: String,
    group_tag: u32,
    handle: u32,
    entry_address: u64,
    name_pointer: u64,
    root_descriptor: u64,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct RuntimeTagIndex {
    identity: RuntimeIdentity,
    tags: Vec<RuntimeTag>,
    /// Positions in `tags` by group and normalized path, built once with the
    /// index: a lookup used to normalize every live tag's path each time.
    /// The index is rebuilt whole for each runtime identity, so this never
    /// goes stale on its own.
    by_path: HashMap<(u32, String), Vec<usize>>,
}

#[derive(Clone, Debug)]
struct RuntimeStringIdIndex {
    by_name: HashMap<Vec<u8>, u32>,
    /// The registry state this index was read from; `None` for an index not
    /// read from a running game.
    registry: Option<StringIdRegistry>,
}

/// Where the game's string-id registry lives and how full it is. The registry
/// only grows while a level is loaded, and is rebuilt (new allocations, or a
/// count that starts again) when it is torn down. An index read at one state
/// is reused while the state is the same, and a plan whose values came from
/// one state is refused once the state has moved: an id may now mean another
/// name.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
struct StringIdRegistry {
    table_address: u64,
    storage_address: u64,
    strings_address: u64,
    count: usize,
    storage_used: usize,
}

impl RuntimeStringIdIndex {
    fn resolve(&self, name: &str) -> Result<u32, String> {
        let Some(normalized) = normalize_string_id_name(name)? else {
            // An empty name is the null id, 0xFFFFFFFF, unless the running
            // game registered the empty string under an id of its own: the
            // registry parser accepts that name, and then the live encoding
            // of an empty string id is that id, so writing the null value
            // would neither clear a label nor match a shipped empty one.
            return Ok(self.by_name.get(b"".as_slice()).copied().unwrap_or(u32::MAX));
        };
        self.by_name.get(&normalized).copied().ok_or_else(|| {
            let normalized = String::from_utf8_lossy(&normalized);
            format!(
                "'{normalized}' is not registered in the running game; it cannot be poked (restart into a build that loads it)"
            )
        })
    }
}

impl RuntimeTagIndex {
    fn new(identity: RuntimeIdentity, tags: Vec<RuntimeTag>) -> Self {
        let mut by_path: HashMap<(u32, String), Vec<usize>> = HashMap::with_capacity(tags.len());
        for (position, tag) in tags.iter().enumerate() {
            by_path
                .entry((tag.group_tag, normalize_tag_path(&tag.path)))
                .or_default()
                .push(position);
        }
        Self {
            identity,
            tags,
            by_path,
        }
    }

    fn find(&self, path: &str, group_tag: u32) -> Result<&RuntimeTag, String> {
        let path = normalize_tag_path(path);
        let positions = self
            .by_path
            .get(&(group_tag, path))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut matches = positions.iter().filter_map(|&position| self.tags.get(position));
        let first = matches
            .next()
            .ok_or_else(|| "tag is not loaded".to_owned())?;
        if matches.next().is_some() {
            let path = normalize_tag_path(&first.path);
            return Err(format!(
                "runtime tag lookup is ambiguous for {} ({})",
                path,
                format_group_tag(group_tag)
            ));
        }
        Ok(first)
    }
}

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
    entries: Vec<TagEntry>,
    entry: TagEntry,
    edited_bytes: Vec<u8>,
    prior: Option<LastPoke>,
}

trait RuntimeMemory {
    fn read(&self, address: u64, length: usize) -> Result<Vec<u8>, String>;
    fn is_writable(&self, address: u64, length: usize) -> Result<bool, String>;
    fn resolve_offset(&self, encoded: u32) -> Result<u64, String>;
}

trait RuntimeWriteMemory: RuntimeMemory {
    fn write(&self, address: u64, bytes: &[u8]) -> Result<(), String>;
}

fn checked_add(address: u64, offset: u64) -> Result<u64, String> {
    address
        .checked_add(offset)
        .ok_or_else(|| "runtime pointer arithmetic overflow".to_owned())
}

fn checked_index(base: u64, index: usize, stride: usize) -> Result<u64, String> {
    let offset = index
        .checked_mul(stride)
        .and_then(|value| u64::try_from(value).ok())
        .ok_or_else(|| "runtime pointer arithmetic overflow".to_owned())?;
    checked_add(base, offset)
}

/// The page-aligned span to read every tag name from in one go: from the
/// lowest name pointer to `MAX_RUNTIME_NAME` past the highest, but never past
/// `limit`, the end of the committed region that holds the highest pointer.
fn runtime_name_pool_bounds(pointers: &[u64], limit: u64) -> Result<Option<(u64, usize)>, String> {
    let Some(minimum) = pointers.iter().copied().min() else {
        return Ok(None);
    };
    let maximum = pointers.iter().copied().max().unwrap();
    if minimum == 0 {
        return Ok(None);
    }
    let start = minimum & !(RUNTIME_PAGE_SIZE - 1);
    let end = checked_add(maximum, MAX_RUNTIME_NAME as u64)?
        .checked_add(RUNTIME_PAGE_SIZE - 1)
        .ok_or_else(|| "runtime pointer arithmetic overflow".to_owned())?
        & !(RUNTIME_PAGE_SIZE - 1);
    let end = end.min(limit);
    let length = usize::try_from(
        end.checked_sub(start)
            .ok_or_else(|| "runtime pointer arithmetic overflow".to_owned())?,
    )
    .map_err(|_| "runtime name pool is too large".to_owned())?;
    Ok((length <= MAX_RUNTIME_NAME_POOL_SPAN).then_some((start, length)))
}

fn runtime_name_from_pool(pool_start: u64, pool: &[u8], pointer: u64) -> Result<String, String> {
    let offset = usize::try_from(
        pointer
            .checked_sub(pool_start)
            .ok_or_else(|| "runtime tag name pointer is outside the name pool".to_owned())?,
    )
    .map_err(|_| "runtime tag name pointer is outside the name pool".to_owned())?;
    let tail = pool
        .get(offset..)
        .ok_or_else(|| "runtime tag name pointer is outside the name pool".to_owned())?;
    let end = tail
        .iter()
        .take(MAX_RUNTIME_NAME)
        .position(|byte| *byte == 0)
        .ok_or_else(|| "runtime tag name is not terminated".to_owned())?;
    std::str::from_utf8(&tail[..end])
        .map(str::to_owned)
        .map_err(|_| "runtime tag name is not UTF-8".to_owned())
}

/// The segment (top nibble) and byte offset of an encoded runtime offset.
///
/// The byte offset is the whole encoded value times four, segment bits
/// included, so `0x1000_0003` is segment 1 plus `0x4000_000C`. That is not a
/// missed mask: the game's segment bases are pre-biased to cancel the segment
/// bits, which the live address in this module's tests bears out.
fn encoded_offset_parts(encoded: u32) -> Result<(usize, u64), String> {
    if encoded == u32::MAX {
        return Err("null encoded runtime offset".to_owned());
    }
    Ok((
        (encoded >> 28) as usize,
        u64::from(encoded)
            .checked_mul(4)
            .ok_or_else(|| "runtime pointer arithmetic overflow".to_owned())?,
    ))
}

fn read_u32(memory: &dyn RuntimeMemory, address: u64) -> Result<u32, String> {
    let bytes = memory.read(address, 4)?;
    Ok(u32::from_le_bytes(
        bytes.try_into().expect("four bytes requested"),
    ))
}

fn read_u64(memory: &dyn RuntimeMemory, address: u64) -> Result<u64, String> {
    let bytes = memory.read(address, 8)?;
    Ok(u64::from_le_bytes(
        bytes.try_into().expect("eight bytes requested"),
    ))
}

const RUNTIME_CACHE_STALE: &str = "runtime address cache is stale";

/// The start of the error for a reference whose target is not in the index.
/// The target may have loaded after the cached index was built, so this asks
/// for one rediscovery too; the message and the check share this constant so
/// they cannot drift apart.
const REFERENCED_TAG_NOT_LOADED: &str = "referenced tag is not loaded at";
const UNCORROBORATED_REFERENCE_LAYOUT: &str =
    "no other tag reference in this tag confirms the live layout, so a blank reference cannot be filled at";

/// The engine's `s_tag_reference`, 16 bytes: group tag at `+0x0`, name
/// pointer at `+0x4`, name length at `+0x8` and tag index at `+0xc`. A blank
/// reference is `index == -1` alone; the name slots are bookkeeping that
/// poking neither reads nor writes. On disk the inline 16 bytes are a
/// placeholder (group and path live in a separate chunk), so this layout is
/// the only way to the live fields.
const TAG_REFERENCE_SIZE: usize = 0x10;
const TAG_REFERENCE_GROUP_OFFSET: u64 = 0x0;
const TAG_REFERENCE_INDEX_OFFSET: u64 = 0xc;
const NULL_TAG_INDEX: u32 = u32::MAX;

fn should_refresh_runtime_index(error: &str) -> bool {
    error.starts_with(RUNTIME_CACHE_STALE)
        || error == "tag is not loaded"
        || error.starts_with(REFERENCED_TAG_NOT_LOADED)
}

fn validate_runtime_tag_entry(memory: &dyn RuntimeMemory, tag: &RuntimeTag) -> Result<(), String> {
    let entry = memory
        .read(tag.entry_address, TAG_ENTRY_ROOT_OFFSET as usize)
        .map_err(|error| format!("{RUNTIME_CACHE_STALE}: {error}"))?;
    let salt = u16::from_le_bytes(entry[0..2].try_into().unwrap());
    let group_offset = TAG_ENTRY_GROUP_OFFSET as usize;
    let name_offset = TAG_ENTRY_NAME_OFFSET as usize;
    let group_tag = u32::from_le_bytes(entry[group_offset..group_offset + 4].try_into().unwrap());
    let name_pointer = u64::from_le_bytes(entry[name_offset..name_offset + 8].try_into().unwrap());
    if (u32::from(salt) << 16) != tag.handle & 0xffff_0000
        || group_tag != tag.group_tag
        || name_pointer != tag.name_pointer
    {
        return Err(RUNTIME_CACHE_STALE.to_owned());
    }
    Ok(())
}

/// A tag's name as the game's memory or the browser spells it, as one
/// comparable tag path. The game names a tag by its Unreal package as often as
/// by its tag path, `/Game/Tags/Objects/...` or `\Game\Tags\Objects\...`, so
/// both separators are read here; what comes out is a tag path.
fn normalize_tag_path(path: &str) -> String {
    let mut normalized = path
        .trim_matches('\0')
        .trim()
        .replace('/', "\\")
        .to_ascii_lowercase();
    while normalized.starts_with(tag_path::SEPARATOR) {
        normalized.remove(0);
    }
    loop {
        let mut stripped = false;
        for prefix in [r"meteorite\content\", r"content\", r"game\tags\", r"tags\"] {
            if let Some(rest) = normalized.strip_prefix(prefix) {
                normalized = rest.to_owned();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    tag_path::without_extension(&normalized).trim_matches(tag_path::SEPARATOR).to_owned()
}

fn field_path(parent: &str, field: TagField<'_>) -> String {
    let name = field.display_name();
    let component = if name.is_empty() {
        format!("{}#{}", field.type_name(), field.ordinal())
    } else {
        format!("{}#{}", name, field.ordinal())
    };
    if parent.is_empty() {
        component
    } else {
        format!("{parent}/{component}")
    }
}

/// Every field's `(offset, length)` in `st`, in `fields_all` order. A field
/// runs to the next larger offset of any field, or to the struct's end. The
/// offsets are sorted once per struct so each field is a binary search, not a
/// scan of every other field.
fn field_spans(st: TagStruct<'_>) -> Result<Vec<(usize, usize)>, String> {
    let size = st.size();
    let offsets: Vec<usize> = st
        .fields_all()
        .map(|field| field.definition().offset() as usize)
        .collect();
    let mut sorted = offsets.clone();
    sorted.sort_unstable();
    sorted.dedup();
    offsets
        .iter()
        .map(|&start| {
            if start > size {
                return Err(format!("schema offset is outside {}", st.name()));
            }
            let next = sorted.partition_point(|&offset| offset <= start);
            let end = sorted.get(next).copied().unwrap_or(size);
            if end > size {
                return Err(format!("schema field size is invalid in {}", st.name()));
            }
            Ok((start, end - start))
        })
        .collect()
}

fn raw_span<'a>(st: TagStruct<'a>, start: usize, length: usize) -> Result<&'a [u8], String> {
    st.raw()
        .get(start..start.saturating_add(length))
        .ok_or_else(|| format!("tag data for {} is truncated", st.name()))
}

fn probe_inline_scalars(
    memory: &dyn RuntimeMemory,
    baseline: TagStruct<'_>,
    live_address: u64,
    parent_path: &str,
    compared: &mut usize,
) -> Result<(), String> {
    let spans = field_spans(baseline)?;
    for (field, (offset, span)) in baseline.fields_all().zip(spans) {
        if *compared >= 2 {
            break;
        }
        let path = field_path(parent_path, field);
        let field_address = checked_add(live_address, offset as u64)?;
        match field.field_type() {
            TagFieldType::Struct => {
                if let Some(nested) = field.as_struct() {
                    probe_inline_scalars(memory, nested, field_address, &path, compared)?;
                }
            }
            TagFieldType::Array => {
                if let Some(array) = field.as_array() {
                    let element_size = array.definition().struct_definition().size();
                    for index in 0..array.len() {
                        if *compared >= 2 {
                            break;
                        }
                        let element_address = checked_index(field_address, index, element_size)?;
                        probe_inline_scalars(
                            memory,
                            array.element(index).unwrap(),
                            element_address,
                            &format!("{path}[{index}]"),
                            compared,
                        )?;
                    }
                }
            }
            TagFieldType::Block
            | TagFieldType::Data
            | TagFieldType::TagReference
            | TagFieldType::StringId
            | TagFieldType::OldStringId
            | TagFieldType::PageableResource
            | TagFieldType::ApiInterop
            | TagFieldType::VertexBuffer
            | TagFieldType::Pointer
            | TagFieldType::NonCacheRuntimeValue
            | TagFieldType::Custom
            | TagFieldType::Unknown
            | TagFieldType::Pad
            | TagFieldType::UselessPad
            | TagFieldType::Skip
            | TagFieldType::Explanation
            | TagFieldType::Terminator => {}
            _ => {
                let shipped = raw_span(baseline, offset, span)?;
                // Zeroed flags and pads lead many roots, and zeroed memory
                // matches them whatever it holds, so only a non-zero value
                // can tell this tag apart from some other allocation.
                if shipped.iter().all(|&byte| byte == 0) {
                    continue;
                }
                let live = memory.read(field_address, span)?;
                if live != shipped {
                    return Err(format!(
                        "live scalar probe does not match the shipped tag at {path}"
                    ));
                }
                *compared += 1;
            }
        }
    }
    Ok(())
}

/// Whether two fields read as the same value. Compared directly, without
/// formatting either side; only a value that does not equal itself (a NaN
/// float, whose bytes the callers have already compared) falls back to its
/// printed form, which treats two NaNs as the same.
fn same_field_value(before: TagField<'_>, after: TagField<'_>) -> bool {
    let (before, after) = (before.value(), after.value());
    before == after || format!("{before:?}") == format!("{after:?}")
}

fn string_id_text(field: TagField<'_>) -> Result<String, String> {
    match field.value() {
        Some(TagFieldData::StringId(value)) | Some(TagFieldData::OldStringId(value)) => {
            Ok(value.string)
        }
        _ => Err(format!(
            "missing string-id value at {}",
            field.display_name()
        )),
    }
}

fn normalize_string_id_bytes(name: &[u8]) -> Result<Option<Vec<u8>>, String> {
    if name.is_empty() {
        return Ok(None);
    }
    if name.len() > STRING_ID_MAX_NAME_BYTES {
        return Err(format!(
            "string id name is longer than {STRING_ID_MAX_NAME_BYTES} bytes"
        ));
    }
    let mut bytes = name.to_vec();
    for byte in &mut bytes {
        *byte = match *byte {
            b'A'..=b'Z' => *byte + (b'a' - b'A'),
            b' ' | b'-' => b'_',
            byte => byte,
        };
    }
    Ok(Some(bytes))
}

fn normalize_string_id_name(name: &str) -> Result<Option<Vec<u8>>, String> {
    normalize_string_id_bytes(name.as_bytes())
}

fn string_id_storage_name(storage: &[u8], offset: u32) -> Result<&[u8], String> {
    let offset =
        usize::try_from(offset).map_err(|_| "string id storage offset overflow".to_owned())?;
    let tail = storage
        .get(offset..)
        .ok_or_else(|| "string id storage offset is outside the name blob".to_owned())?;
    let length = tail
        .iter()
        .take(STRING_ID_MAX_NAME_BYTES + 1)
        .position(|byte| *byte == 0)
        .ok_or_else(|| "runtime string id name is not terminated within 128 bytes".to_owned())?;
    Ok(&tail[..length])
}

fn parse_runtime_string_id_table(
    table_address: u64,
    table: &[u8],
    storage: &[u8],
    expected_count: usize,
) -> Result<RuntimeStringIdIndex, String> {
    if table.len() < STRING_ID_TABLE_HEADER_SIZE {
        return Err("runtime string id mapping table header is truncated".to_owned());
    }
    let bucket_count = u32::from_le_bytes(table[0..4].try_into().unwrap()) as usize;
    let max_entries = u32::from_le_bytes(table[4..8].try_into().unwrap()) as usize;
    let value_size = u64::from_le_bytes(table[8..16].try_into().unwrap()) as usize;
    if bucket_count != STRING_ID_BUCKET_COUNT
        || max_entries != STRING_ID_MAX_ENTRIES
        || value_size != STRING_ID_VALUE_SIZE
    {
        return Err("unsupported runtime string id mapping-table layout".to_owned());
    }
    if expected_count == 0 {
        return Err("runtime string id registry is not initialized".to_owned());
    }
    if expected_count > max_entries {
        return Err("runtime string id count exceeds the mapping-table capacity".to_owned());
    }
    let buckets_size = bucket_count
        .checked_mul(8)
        .ok_or_else(|| "runtime string id table size overflow".to_owned())?;
    let nodes_start = STRING_ID_TABLE_HEADER_SIZE
        .checked_add(buckets_size)
        .ok_or_else(|| "runtime string id table size overflow".to_owned())?;
    let allocation_size = nodes_start
        .checked_add(
            max_entries
                .checked_mul(STRING_ID_NODE_SIZE)
                .ok_or_else(|| "runtime string id table size overflow".to_owned())?,
        )
        .ok_or_else(|| "runtime string id table size overflow".to_owned())?;
    if table.len() != allocation_size {
        return Err("runtime string id mapping-table allocation is truncated".to_owned());
    }

    let mut visited = HashSet::with_capacity(expected_count);
    let mut by_name = HashMap::with_capacity(expected_count);
    for bucket in 0..bucket_count {
        let bucket_offset = STRING_ID_TABLE_HEADER_SIZE + bucket * 8;
        let mut node_address =
            u64::from_le_bytes(table[bucket_offset..bucket_offset + 8].try_into().unwrap());
        while node_address != 0 {
            if visited.len() >= max_entries || !visited.insert(node_address) {
                return Err("runtime string id mapping table contains a corrupt chain".to_owned());
            }
            let node_offset = usize::try_from(
                node_address
                    .checked_sub(table_address)
                    .ok_or_else(|| "runtime string id node precedes its allocation".to_owned())?,
            )
            .map_err(|_| "runtime string id node offset overflow".to_owned())?;
            if node_offset < nodes_start
                || (node_offset - nodes_start) % STRING_ID_NODE_SIZE != 0
                || node_offset
                    .checked_add(STRING_ID_NODE_SIZE)
                    .is_none_or(|end| end > table.len())
            {
                return Err("runtime string id node is outside its allocation".to_owned());
            }
            let key = u64::from_le_bytes(table[node_offset..node_offset + 8].try_into().unwrap());
            let id = u32::try_from(key)
                .map_err(|_| "runtime string id mapping key exceeds 32 bits".to_owned())?;
            node_address = u64::from_le_bytes(
                table[node_offset + 0x10..node_offset + 0x18]
                    .try_into()
                    .unwrap(),
            );
            let storage_offset = u32::from_le_bytes(
                table[node_offset + 0x18..node_offset + 0x1c]
                    .try_into()
                    .unwrap(),
            );
            let name = string_id_storage_name(storage, storage_offset).map_err(|error| {
                let offset = storage_offset as usize;
                let preview = storage
                    .get(offset..offset.saturating_add(32).min(storage.len()))
                    .unwrap_or_default();
                format!(
                    "{error} for string id 0x{id:08X} at storage offset 0x{storage_offset:08X}: {preview:02X?}"
                )
            })?;
            let normalized = normalize_string_id_bytes(name)?.unwrap_or_default();
            if normalized != name {
                let name = String::from_utf8_lossy(name);
                return Err(format!(
                    "runtime string id registry contains an unnormalized name: {name}"
                ));
            }
            if let Some(previous) = by_name.insert(normalized.clone(), id)
                && previous != id
            {
                let normalized = String::from_utf8_lossy(&normalized);
                return Err(format!(
                    "runtime string id registry maps '{normalized}' to multiple ids"
                ));
            }
        }
    }
    if visited.len() != expected_count || by_name.len() != expected_count {
        return Err(format!(
            "runtime string id registry count mismatch: expected {expected_count}, found {}",
            by_name.len()
        ));
    }
    Ok(RuntimeStringIdIndex {
        by_name,
        registry: None,
    })
}

fn resources_equal(before: TagResource<'_>, after: TagResource<'_>) -> bool {
    std::mem::discriminant(&before.kind()) == std::mem::discriminant(&after.kind())
        && before.inline_bytes() == after.inline_bytes()
        && before.exploded_payload() == after.exploded_payload()
        && before.xsync_payload() == after.xsync_payload()
        && match (before.as_struct(), after.as_struct()) {
            (Some(before), Some(after)) => structs_equal(before, after),
            (None, None) => true,
            _ => false,
        }
}

fn structs_equal(before: TagStruct<'_>, after: TagStruct<'_>) -> bool {
    if before.size() != after.size() || before.raw() != after.raw() {
        return false;
    }
    let before_fields: Vec<_> = before.fields_all().collect();
    let after_fields: Vec<_> = after.fields_all().collect();
    if before_fields.len() != after_fields.len() {
        return false;
    }
    before_fields.into_iter().zip(after_fields).all(
        |(before_field, after_field)| match before_field.field_type() {
            TagFieldType::Struct => match (before_field.as_struct(), after_field.as_struct()) {
                (Some(before), Some(after)) => structs_equal(before, after),
                (None, None) => true,
                _ => false,
            },
            TagFieldType::Array => match (before_field.as_array(), after_field.as_array()) {
                (Some(before), Some(after)) if before.len() == after.len() => (0..before.len())
                    .all(|index| {
                        structs_equal(
                            before.element(index).unwrap(),
                            after.element(index).unwrap(),
                        )
                    }),
                (None, None) => true,
                _ => false,
            },
            TagFieldType::Block => match (before_field.as_block(), after_field.as_block()) {
                (Some(before), Some(after)) if before.len() == after.len() => (0..before.len())
                    .all(|index| {
                        structs_equal(
                            before.element(index).unwrap(),
                            after.element(index).unwrap(),
                        )
                    }),
                (None, None) => true,
                _ => false,
            },
            TagFieldType::Data => before_field.as_data() == after_field.as_data(),
            TagFieldType::PageableResource => {
                match (before_field.as_resource(), after_field.as_resource()) {
                    (Some(before), Some(after)) => resources_equal(before, after),
                    (None, None) => true,
                    _ => false,
                }
            }
            _ => same_field_value(before_field, after_field),
        },
    )
}

fn unique_permutation_reordered(before: &[u64], after: &[u64]) -> bool {
    if before.len() != after.len() || before == after {
        return false;
    }
    let before_unique: HashSet<u64> = before.iter().copied().collect();
    let after_unique: HashSet<u64> = after.iter().copied().collect();
    before_unique.len() == before.len()
        && after_unique.len() == after.len()
        && before_unique == after_unique
}

fn validate_poke_structure(
    baseline: TagStruct<'_>,
    edited: TagStruct<'_>,
    parent_path: &str,
) -> Result<(), String> {
    if baseline.size() != edited.size() {
        return Err(format!("structural edit cannot be poked at {parent_path}"));
    }
    let baseline_fields: Vec<_> = baseline.fields_all().collect();
    let edited_fields: Vec<_> = edited.fields_all().collect();
    if baseline_fields.len() != edited_fields.len() {
        return Err(format!("schema mismatch at {parent_path}"));
    }
    for (before_field, after_field) in baseline_fields.into_iter().zip(edited_fields) {
        if before_field.field_type() != after_field.field_type()
            || before_field.definition().offset() != after_field.definition().offset()
        {
            return Err(format!("schema mismatch at {parent_path}"));
        }
        let path = field_path(parent_path, before_field);
        match before_field.field_type() {
            TagFieldType::Struct => {
                let before = before_field
                    .as_struct()
                    .ok_or_else(|| format!("missing shipped struct at {path}"))?;
                let after = after_field
                    .as_struct()
                    .ok_or_else(|| format!("missing edited struct at {path}"))?;
                validate_poke_structure(before, after, &path)?;
            }
            TagFieldType::Array => {
                let before = before_field
                    .as_array()
                    .ok_or_else(|| format!("missing shipped fixed array at {path}"))?;
                let after = after_field
                    .as_array()
                    .ok_or_else(|| format!("missing edited fixed array at {path}"))?;
                if before.len() != after.len() {
                    return Err(format!("structural edit cannot be poked at {path}"));
                }
                for index in 0..before.len() {
                    validate_poke_structure(
                        before.element(index).unwrap(),
                        after.element(index).unwrap(),
                        &format!("{path}[{index}]"),
                    )?;
                }
            }
            TagFieldType::Block => {
                let before = before_field.as_block();
                let after = after_field.as_block();
                let before_len = before.map_or(0, |block| block.len());
                let after_len = after.map_or(0, |block| block.len());
                if before_len != after_len {
                    return Err(format!("structural edit cannot be poked at {path}"));
                }
                let (Some(before), Some(after)) = (before, after) else {
                    continue;
                };
                let before_full: Vec<u64> = (0..before_len)
                    .map(|index| element_fingerprint(before.element(index)))
                    .collect();
                let after_full: Vec<u64> = (0..after_len)
                    .map(|index| element_fingerprint(after.element(index)))
                    .collect();
                let before_shallow: Vec<u64> = (0..before_len)
                    .map(|index| shallow_fingerprint(before.element(index)))
                    .collect();
                let after_shallow: Vec<u64> = (0..after_len)
                    .map(|index| shallow_fingerprint(after.element(index)))
                    .collect();
                if unique_permutation_reordered(&before_full, &after_full)
                    || unique_permutation_reordered(&before_shallow, &after_shallow)
                {
                    return Err(format!("block reorder cannot be poked at {path}"));
                }
                for index in 0..before_len {
                    validate_poke_structure(
                        before.element(index).unwrap(),
                        after.element(index).unwrap(),
                        &format!("{path}[{index}]"),
                    )?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn append_patch(
    memory: &dyn RuntimeMemory,
    patches: &mut Vec<PokePatch>,
    prior: Option<&LastPoke>,
    address: u64,
    expected: &[u8],
    edited: &[u8],
    path: &str,
) -> Result<(), String> {
    let prior_patch = prior.and_then(|last| {
        last.plan.patches.iter().find(|patch| {
            patch.address == address
                && patch.edited.len() == edited.len()
                && patch.field_path == path
        })
    });
    if expected == edited && prior_patch.is_none() {
        return Ok(());
    }
    let live = memory.read(address, expected.len())?;
    let effective_expected = if live == expected || live == edited {
        expected
    } else if let Some(prior_patch) = prior_patch.filter(|patch| live == patch.edited) {
        prior_patch.edited.as_slice()
    } else {
        return Err(format!(
            "live value conflicts with the shipped tag at {path}"
        ));
    };
    if live == edited && expected == edited {
        return Ok(());
    }
    if !memory.is_writable(address, expected.len())? {
        return Err(format!("destination is not writable at {path}"));
    }
    patches.push(PokePatch {
        address,
        expected: effective_expected.to_vec(),
        edited: edited.to_vec(),
        field_path: path.to_owned(),
    });
    Ok(())
}

fn append_string_id_patch(
    memory: &dyn RuntimeMemory,
    patches: &mut Vec<PokePatch>,
    prior: Option<&LastPoke>,
    string_ids: &RuntimeStringIdIndex,
    address: u64,
    before: &str,
    after: &str,
    path: &str,
) -> Result<(), String> {
    let expected = string_ids
        .resolve(before)
        .map_err(|error| format!("shipped {error} at {path}"))?;
    let edited = string_ids
        .resolve(after)
        .map_err(|error| format!("{error} at {path}"))?;
    append_patch(
        memory,
        patches,
        prior,
        address,
        &expected.to_le_bytes(),
        &edited.to_le_bytes(),
        path,
    )
}

fn rollback<M: RuntimeWriteMemory + ?Sized>(
    memory: &M,
    completed: &[(u64, Vec<u8>)],
) -> Result<(), String> {
    let mut failures = Vec::new();
    for (address, bytes) in completed.iter().rev() {
        if let Err(error) = memory.write(*address, bytes) {
            failures.push(error);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

fn apply_transaction<M: RuntimeWriteMemory + ?Sized>(
    memory: &M,
    patches: &[PokePatch],
) -> Result<(Vec<Vec<u8>>, PokeReport), String> {
    let mut originals = Vec::with_capacity(patches.len());
    for patch in patches {
        let live = memory.read(patch.address, patch.expected.len())?;
        if live != patch.expected && live != patch.edited {
            return Err(format!("live value conflict at {}", patch.field_path));
        }
        if !memory.is_writable(patch.address, patch.edited.len())? {
            return Err(format!(
                "destination is not writable at {}",
                patch.field_path
            ));
        }
        originals.push(live);
    }

    let mut completed: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut written_fields = 0usize;
    let mut written_bytes = 0usize;
    let mut skipped_fields = 0usize;
    for (index, patch) in patches.iter().enumerate() {
        let current = match memory.read(patch.address, patch.expected.len()) {
            Ok(bytes) => bytes,
            Err(error) => {
                return match rollback(memory, &completed) {
                    Ok(()) => Err(format!(
                        "poke pre-write check failed at {}: {error}; completed writes were rolled back",
                        patch.field_path
                    )),
                    Err(rollback_error) => Err(format!(
                        "poke pre-write check failed at {}: {error}; rollback also failed: {rollback_error}",
                        patch.field_path
                    )),
                };
            }
        };
        if current != patch.expected && current != patch.edited {
            return match rollback(memory, &completed) {
                Ok(()) => Err(format!(
                    "live value changed during poke at {}; completed writes were rolled back",
                    patch.field_path
                )),
                Err(rollback_error) => Err(format!(
                    "live value changed during poke at {}; rollback also failed: {rollback_error}",
                    patch.field_path
                )),
            };
        }
        originals[index] = current;
        if originals[index] == patch.edited {
            skipped_fields += 1;
            continue;
        }
        let attempt = memory.write(patch.address, &patch.edited).and_then(|()| {
            let verified = memory.read(patch.address, patch.edited.len())?;
            (verified == patch.edited)
                .then_some(())
                .ok_or_else(|| "write verification failed".to_owned())
        });
        if let Err(error) = attempt {
            let current_restore = memory.write(patch.address, &originals[index]);
            return match rollback(memory, &completed) {
                Ok(()) if current_restore.is_ok() => Err(format!(
                    "poke failed at {}: {error}; all attempted writes were rolled back",
                    patch.field_path
                )),
                Err(rollback_error) => Err(format!(
                    "poke failed at {}: {error}; rollback also failed: {rollback_error}",
                    patch.field_path
                )),
                Ok(()) => Err(format!(
                    "poke failed at {}: {error}; the failing write could not be restored: {}",
                    patch.field_path,
                    current_restore.unwrap_err()
                )),
            };
        }
        completed.push((patch.address, originals[index].clone()));
        written_fields += 1;
        written_bytes += patch.edited.len();
    }
    Ok((
        originals,
        PokeReport {
            written_fields,
            written_bytes,
            skipped_fields,
            message: "Poke complete".to_owned(),
        },
    ))
}

fn undo_transaction<M: RuntimeWriteMemory + ?Sized>(
    memory: &M,
    patches: &[PokePatch],
    originals: &[Vec<u8>],
) -> Result<PokeReport, String> {
    if patches.len() != originals.len() {
        return Err("undo record is inconsistent".to_owned());
    }
    for patch in patches {
        let live = memory.read(patch.address, patch.edited.len())?;
        if live != patch.edited {
            return Err(format!(
                "cannot undo because live memory changed at {}",
                patch.field_path
            ));
        }
    }
    let mut completed: Vec<(u64, Vec<u8>)> = Vec::new();
    for (index, patch) in patches.iter().enumerate() {
        let original = &originals[index];
        if original == &patch.edited {
            continue;
        }
        let current = match memory.read(patch.address, patch.edited.len()) {
            Ok(bytes) => bytes,
            Err(error) => {
                return match rollback(memory, &completed) {
                    Ok(()) => Err(format!(
                        "undo pre-write check failed at {}: {error}; restored bytes were re-applied",
                        patch.field_path
                    )),
                    Err(rollback_error) => Err(format!(
                        "undo pre-write check failed at {}: {error}; undo rollback also failed: {rollback_error}",
                        patch.field_path
                    )),
                };
            }
        };
        if current != patch.edited {
            return match rollback(memory, &completed) {
                Ok(()) => Err(format!(
                    "live memory changed during undo at {}; restored bytes were re-applied",
                    patch.field_path
                )),
                Err(rollback_error) => Err(format!(
                    "live memory changed during undo at {}; undo rollback also failed: {rollback_error}",
                    patch.field_path
                )),
            };
        }
        let attempt = memory.write(patch.address, original).and_then(|()| {
            let verified = memory.read(patch.address, original.len())?;
            (verified == *original)
                .then_some(())
                .ok_or_else(|| "undo verification failed".to_owned())
        });
        if let Err(error) = attempt {
            let current_restore = memory.write(patch.address, &patch.edited);
            return match rollback(memory, &completed) {
                Ok(()) if current_restore.is_ok() => Err(format!(
                    "undo failed at {}: {error}; already-restored bytes were re-applied",
                    patch.field_path
                )),
                Err(rollback_error) => Err(format!(
                    "undo failed at {}: {error}; undo rollback also failed: {rollback_error}",
                    patch.field_path
                )),
                Ok(()) => Err(format!(
                    "undo failed at {}: {error}; the failing restore could not be re-applied: {}",
                    patch.field_path,
                    current_restore.unwrap_err()
                )),
            };
        }
        completed.push((patch.address, patch.edited.clone()));
    }
    Ok(PokeReport {
        written_fields: completed.len(),
        written_bytes: completed.iter().map(|(_, bytes)| bytes.len()).sum(),
        skipped_fields: patches.len() - completed.len(),
        message: "Undo complete".to_owned(),
    })
}

/// Reads the running game's string-id index on demand.
type LoadStringIds<'a> = &'a dyn Fn() -> Result<Arc<RuntimeStringIdIndex>, String>;

/// The running game's string ids, read the first time a planned value needs
/// them. Reading the registry is tens of megabytes and can fail for reasons
/// that have nothing to do with a scalar or reference edit, so an edit that
/// writes no string id never pays for it or fails on it.
struct LazyStringIds<'a> {
    load: LoadStringIds<'a>,
    loaded: Option<Arc<RuntimeStringIdIndex>>,
}

impl<'a> LazyStringIds<'a> {
    fn new(load: LoadStringIds<'a>) -> Self {
        Self { load, loaded: None }
    }

    fn get(&mut self) -> Result<Arc<RuntimeStringIdIndex>, String> {
        let index = match self.loaded.take() {
            Some(index) => index,
            None => (self.load)()?,
        };
        Ok(Arc::clone(self.loaded.insert(index)))
    }
}

struct Planner<'a> {
    memory: &'a dyn RuntimeMemory,
    index: &'a RuntimeTagIndex,
    string_ids: LazyStringIds<'a>,
    prior: Option<&'a LastPoke>,
    patches: Vec<PokePatch>,
    /// Every populated shipped reference the walk passed, for the survey
    /// that must corroborate the layout before a blank reference is filled.
    surveyed_references: Vec<SurveyedReference>,
    /// Blank references the edit fills, planned after the walk.
    deferred_fills: Vec<DeferredFill>,
    /// Every live tag a planned reference value resolved to.
    reference_targets: Vec<RuntimeTag>,
    /// Whether any planned value is a string id.
    writes_string_ids: bool,
}

/// A populated shipped reference: where it lives and what it names.
struct SurveyedReference {
    field_address: u64,
    group_tag: u32,
    name: String,
}

/// A blank reference the edit fills, waiting on the survey.
struct DeferredFill {
    field_address: u64,
    group_tag: u32,
    handle: u32,
    path: String,
}

/// The previous poke's patch at `address` for this field, with the bytes it
/// found there, so a revert can be planned against the poked state.
fn prior_patch_and_original<'p>(
    prior: Option<&'p LastPoke>,
    address: u64,
    path: &str,
) -> Option<(&'p PokePatch, &'p [u8])> {
    let last = prior?;
    last.plan
        .patches
        .iter()
        .zip(&last.originals)
        .find(|(patch, _)| {
            patch.address == address && patch.edited.len() == 4 && patch.field_path == path
        })
        .map(|(patch, original)| (patch, original.as_slice()))
}

impl Planner<'_> {
    fn plan_struct(
        &mut self,
        baseline: TagStruct<'_>,
        edited: TagStruct<'_>,
        live_address: u64,
        parent_path: &str,
    ) -> Result<(), String> {
        if baseline.size() != edited.size() {
            return Err(format!("structural edit cannot be poked at {parent_path}"));
        }
        let baseline_fields: Vec<_> = baseline.fields_all().collect();
        let edited_fields: Vec<_> = edited.fields_all().collect();
        if baseline_fields.len() != edited_fields.len() {
            return Err(format!("schema mismatch at {parent_path}"));
        }
        let spans = field_spans(baseline)?;
        for ((before_field, after_field), (offset, span)) in
            baseline_fields.into_iter().zip(edited_fields).zip(spans)
        {
            if before_field.field_type() != after_field.field_type()
                || before_field.definition().offset() != after_field.definition().offset()
            {
                return Err(format!("schema mismatch at {parent_path}"));
            }
            let path = field_path(parent_path, before_field);
            let field_address = checked_add(live_address, offset as u64)?;
            match before_field.field_type() {
                TagFieldType::Struct => {
                    let before = before_field
                        .as_struct()
                        .ok_or_else(|| format!("missing shipped struct at {path}"))?;
                    let after = after_field
                        .as_struct()
                        .ok_or_else(|| format!("missing edited struct at {path}"))?;
                    self.plan_struct(before, after, field_address, &path)?;
                }
                TagFieldType::Array => {
                    self.plan_array(before_field, after_field, field_address, &path)?;
                }
                TagFieldType::Block => {
                    self.plan_block(before_field, after_field, field_address, &path)?;
                }
                TagFieldType::Data => {
                    self.plan_data(before_field, after_field, field_address, span, &path)?;
                }
                TagFieldType::TagReference => {
                    self.plan_reference(before_field, after_field, field_address, span, &path)?;
                }
                TagFieldType::PageableResource => {
                    let before = before_field.as_resource();
                    let after = after_field.as_resource();
                    let unchanged = match (before, after) {
                        (Some(before), Some(after)) => resources_equal(before, after),
                        (None, None) => true,
                        _ => false,
                    };
                    if !unchanged {
                        return Err(format!("pageable-resource edit cannot be poked at {path}"));
                    }
                }
                TagFieldType::StringId | TagFieldType::OldStringId => {
                    let before = string_id_text(before_field)?;
                    let after = string_id_text(after_field)?;
                    if before != after {
                        self.writes_string_ids = true;
                        let string_ids = self.string_ids.get()?;
                        append_string_id_patch(
                            self.memory,
                            &mut self.patches,
                            self.prior,
                            &string_ids,
                            field_address,
                            &before,
                            &after,
                            &path,
                        )?;
                    } else if let Some((_, original)) = self.prior.and_then(|last| {
                        last.plan
                            .patches
                            .iter()
                            .enumerate()
                            .find(|(_, patch)| {
                                patch.address == field_address
                                    && patch.field_path == path
                                    && patch.edited.len() == 4
                            })
                            .and_then(|(index, patch)| {
                                last.originals.get(index).map(|original| (patch, original))
                            })
                    }) {
                        self.writes_string_ids = true;
                        append_patch(
                            self.memory,
                            &mut self.patches,
                            self.prior,
                            field_address,
                            original,
                            original,
                            &path,
                        )?;
                    }
                }
                TagFieldType::ApiInterop
                | TagFieldType::VertexBuffer
                | TagFieldType::Pointer
                | TagFieldType::NonCacheRuntimeValue
                | TagFieldType::Unknown => {
                    let before = raw_span(baseline, offset, span)?;
                    let after = raw_span(edited, offset, span)?;
                    if before != after
                        || !same_field_value(before_field, after_field)
                    {
                        return Err(format!("unverified field representation at {path}"));
                    }
                }
                TagFieldType::Pad
                | TagFieldType::UselessPad
                | TagFieldType::Skip
                | TagFieldType::Explanation
                | TagFieldType::Custom
                | TagFieldType::Terminator => {}
                _ => {
                    let before = raw_span(baseline, offset, span)?;
                    let after = raw_span(edited, offset, span)?;
                    if before == after
                        && !same_field_value(before_field, after_field)
                    {
                        return Err(format!("unverified field representation at {path}"));
                    }
                    append_patch(
                        self.memory,
                        &mut self.patches,
                        self.prior,
                        field_address,
                        before,
                        after,
                        &path,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn plan_array(
        &mut self,
        before_field: TagField<'_>,
        after_field: TagField<'_>,
        live_address: u64,
        path: &str,
    ) -> Result<(), String> {
        let before = before_field
            .as_array()
            .ok_or_else(|| format!("missing shipped fixed array at {path}"))?;
        let after = after_field
            .as_array()
            .ok_or_else(|| format!("missing edited fixed array at {path}"))?;
        if before.len() != after.len() {
            return Err(format!("structural edit cannot be poked at {path}"));
        }
        let element_size = before.definition().struct_definition().size();
        if element_size != after.definition().struct_definition().size() {
            return Err(format!("schema mismatch at {path}"));
        }
        for index in 0..before.len() {
            let before_element = before
                .element(index)
                .ok_or_else(|| format!("missing shipped array element at {path}[{index}]"))?;
            let after_element = after
                .element(index)
                .ok_or_else(|| format!("missing edited array element at {path}[{index}]"))?;
            let element_address = checked_index(live_address, index, element_size)?;
            self.plan_struct(
                before_element,
                after_element,
                element_address,
                &format!("{path}[{index}]"),
            )?;
        }
        Ok(())
    }

    fn plan_block(
        &mut self,
        before_field: TagField<'_>,
        after_field: TagField<'_>,
        descriptor_address: u64,
        path: &str,
    ) -> Result<(), String> {
        let before = before_field.as_block();
        let after = after_field.as_block();
        let before_len = before.map_or(0, |block| block.len());
        let after_len = after.map_or(0, |block| block.len());
        if before_len != after_len {
            return Err(format!("structural edit cannot be poked at {path}"));
        }
        let descriptor = self.memory.read(descriptor_address, 12)?;
        let live_count = u32::from_le_bytes(descriptor[0..4].try_into().unwrap()) as usize;
        if live_count != before_len {
            return Err(format!("stale live block count at {path}"));
        }
        if before_len == 0 {
            return Ok(());
        }
        let encoded_data = u32::from_le_bytes(descriptor[4..8].try_into().unwrap());
        let encoded_definition = u32::from_le_bytes(descriptor[8..12].try_into().unwrap());
        let data_address = self.memory.resolve_offset(encoded_data)?;
        let definition_address = self.memory.resolve_offset(encoded_definition)?;
        self.memory
            .read(definition_address, 1)
            .map_err(|_| format!("live block definition pointer is unreadable at {path}"))?;
        let before = before.unwrap();
        let after = after.unwrap();
        if before.element_size() != after.element_size() {
            return Err(format!("structural edit cannot be poked at {path}"));
        }
        for index in 0..before_len {
            let element_address = checked_index(data_address, index, before.element_size())?;
            self.plan_struct(
                before.element(index).unwrap(),
                after.element(index).unwrap(),
                element_address,
                &format!("{path}[{index}]"),
            )?;
        }
        Ok(())
    }

    fn plan_data(
        &mut self,
        before_field: TagField<'_>,
        after_field: TagField<'_>,
        descriptor_address: u64,
        span: usize,
        path: &str,
    ) -> Result<(), String> {
        let before = before_field
            .as_data()
            .ok_or_else(|| format!("missing shipped data at {path}"))?;
        let after = after_field
            .as_data()
            .ok_or_else(|| format!("missing edited data at {path}"))?;
        if before.len() != after.len() {
            return Err(format!("resized data cannot be poked at {path}"));
        }
        if before.is_empty() {
            return if before == after {
                Ok(())
            } else {
                Err(format!("empty data cannot be replaced at {path}"))
            };
        }
        let descriptor = self.memory.read(descriptor_address, span)?;
        let length =
            u32::try_from(before.len()).map_err(|_| format!("data is too large at {path}"))?;
        if !descriptor
            .as_chunks::<4>().0.iter()
            .any(|chunk| u32::from_le_bytes(*chunk) == length)
        {
            return Err(format!("live data length was not found at {path}"));
        }
        let mut descriptor_addresses = Vec::new();
        let mut candidates = Vec::new();
        for chunk in descriptor.as_chunks::<4>().0.iter() {
            let encoded = u32::from_le_bytes(*chunk);
            let Ok(address) = self.memory.resolve_offset(encoded) else {
                continue;
            };
            descriptor_addresses.push(address);
            let Ok(live) = self.memory.read(address, before.len()) else {
                continue;
            };
            if live == before || live == after {
                candidates.push(address);
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        let trusted_prior = self.prior.and_then(|last| {
            let mut matches = last.plan.patches.iter().filter(|patch| {
                patch.field_path == path
                    && patch.edited.len() == before.len()
                    && descriptor_addresses.contains(&patch.address)
                    && self
                        .memory
                        .read(patch.address, patch.edited.len())
                        .is_ok_and(|live| live == patch.edited)
            });
            let first = matches.next();
            first.filter(|_| matches.next().is_none())
        });
        if let Some(prior_patch) = trusted_prior {
            candidates.clear();
            candidates.push(prior_patch.address);
        } else if before == after {
            return Ok(());
        }
        if candidates.len() != 1 {
            return Err(format!(
                "live data descriptor layout is not uniquely verified at {path}"
            ));
        }
        append_patch(
            self.memory,
            &mut self.patches,
            self.prior,
            candidates[0],
            before,
            after,
            path,
        )
    }

    fn reference_handle(
        &mut self,
        reference: Option<&(u32, String)>,
        path: &str,
    ) -> Result<u32, String> {
        match reference {
            None => Ok(NULL_TAG_INDEX),
            Some((group, name)) => {
                let tag = self
                    .index
                    .find(name, *group)
                    .map_err(|_| format!("{REFERENCED_TAG_NOT_LOADED} {path}: {name}"))?;
                validate_runtime_tag_entry(self.memory, tag)?;
                let handle = tag.handle;
                if !self
                    .reference_targets
                    .iter()
                    .any(|known| known.entry_address == tag.entry_address && known.handle == handle)
                {
                    self.reference_targets.push(tag.clone());
                }
                Ok(handle)
            }
        }
    }

    /// Plans a tag reference by the engine's `s_tag_reference` layout: the
    /// index is written at `+0xc`, and the group at `+0x0` when the edit
    /// changes it. Placement is verified, never searched for: `append_patch`
    /// refuses unless `+0xc` already holds the handle the shipped target
    /// resolves to (or one a previous poke wrote there).
    fn plan_reference(
        &mut self,
        before_field: TagField<'_>,
        after_field: TagField<'_>,
        field_address: u64,
        span: usize,
        path: &str,
    ) -> Result<(), String> {
        let before = match before_field.value() {
            Some(TagFieldData::TagReference(reference)) => reference.group_tag_and_name,
            _ => return Err(format!("missing shipped tag reference at {path}")),
        };
        let after = match after_field.value() {
            Some(TagFieldData::TagReference(reference)) => reference.group_tag_and_name,
            _ => return Err(format!("missing edited tag reference at {path}")),
        };
        if span != TAG_REFERENCE_SIZE {
            return Err(format!("unexpected tag-reference size at {path}"));
        }
        // Every populated shipped reference can vouch for the layout when a
        // blank one is filled later in the walk. Nothing is read here: the
        // survey only runs if a fill needs it, so an untouched reference never
        // costs a read or gates the plan.
        if let Some((group_tag, name)) = &before {
            self.surveyed_references.push(SurveyedReference {
                field_address,
                group_tag: *group_tag,
                name: name.clone(),
            });
        }
        let index_address = checked_add(field_address, TAG_REFERENCE_INDEX_OFFSET)?;
        let group_address = checked_add(field_address, TAG_REFERENCE_GROUP_OFFSET)?;
        let prior_index = prior_patch_and_original(self.prior, index_address, path);
        let prior_group = prior_patch_and_original(self.prior, group_address, path);
        if before == after && prior_index.is_none() && prior_group.is_none() {
            return Ok(());
        }
        let edited = self.reference_handle(after.as_ref(), path)?;
        if before.is_none() && prior_index.is_none() {
            if let Some((group_tag, _)) = &after {
                // A blank reference holds -1 at `+0xc`, which is not distinctive
                // enough to prove placement, so the fill waits for the survey.
                self.deferred_fills.push(DeferredFill {
                    field_address,
                    group_tag: *group_tag,
                    handle: edited,
                    path: path.to_owned(),
                });
            }
            return Ok(());
        }
        let expected = self.reference_handle(before.as_ref(), path)?;
        append_patch(
            self.memory,
            &mut self.patches,
            self.prior,
            index_address,
            &expected.to_le_bytes(),
            &edited.to_le_bytes(),
            path,
        )?;
        self.plan_reference_group(
            group_address,
            before.as_ref().map(|(group, _)| *group),
            after.as_ref().map(|(group, _)| *group),
            prior_group,
            path,
        )
    }

    /// The group half of a populated reference's edit. The engine matches a
    /// reference on its group as well as its index, so a change of group must
    /// reach `+0x0`. The slot is only overwritten when it already holds the
    /// shipped group (or the value a previous poke wrote): a value that
    /// disagrees means the encoding is not what we think, and nothing derived
    /// from it is written. An unchanged group never gates the edit, since
    /// `append_patch` has already proven placement through the index.
    fn plan_reference_group(
        &mut self,
        group_address: u64,
        before_group: Option<u32>,
        after_group: Option<u32>,
        prior_group: Option<(&PokePatch, &[u8])>,
        path: &str,
    ) -> Result<(), String> {
        // Clearing a reference leaves its group alone (emptiness is the index
        // alone), unless a previous poke wrote the group: then the revert
        // restores what that poke found there.
        let desired = match (after_group, prior_group) {
            (Some(group), _) => group.to_le_bytes().to_vec(),
            (None, Some((_, original))) => original.to_vec(),
            (None, None) => return Ok(()),
        };
        let live = self.memory.read(group_address, 4)?;
        if live == desired {
            return Ok(());
        }
        let trusted = before_group.is_some_and(|group| live == group.to_le_bytes())
            || prior_group.is_some_and(|(patch, _)| live == patch.edited);
        if !trusted {
            return if after_group.is_some() && before_group != after_group {
                Err(format!(
                    "live tag-reference group does not match the shipped tag at {path}; a change of group cannot be verified"
                ))
            } else {
                Ok(())
            };
        }
        if !self.memory.is_writable(group_address, 4)? {
            return Err(format!("destination is not writable at {path}"));
        }
        self.patches.push(PokePatch {
            address: group_address,
            expected: live,
            edited: desired,
            field_path: path.to_owned(),
        });
        Ok(())
    }

    /// Walks the tag, then plans the fills of blank references that the walk
    /// deferred. This is the only entry point, so a deferred fill cannot be
    /// dropped by forgetting the second step.
    fn plan(
        &mut self,
        baseline: TagStruct<'_>,
        edited: TagStruct<'_>,
        root_address: u64,
    ) -> Result<(), String> {
        self.plan_struct(baseline, edited, root_address, "")?;
        self.finish_deferred_references()
    }

    /// Fills blank references once at least one other reference in the tag
    /// shows the shipped group at `+0x0` and its target's handle at `+0xc`.
    /// With no such corroboration the layout is unproven for this tag and the
    /// fill is refused rather than written blind.
    fn finish_deferred_references(&mut self) -> Result<(), String> {
        let fills = std::mem::take(&mut self.deferred_fills);
        let Some(first) = fills.first() else {
            return Ok(());
        };
        let corroborated = self
            .surveyed_references
            .iter()
            .any(|reference| self.reference_layout_agrees(reference));
        if !corroborated {
            return Err(format!("{UNCORROBORATED_REFERENCE_LAYOUT} {}", first.path));
        }
        for fill in &fills {
            let index_address = checked_add(fill.field_address, TAG_REFERENCE_INDEX_OFFSET)?;
            append_patch(
                self.memory,
                &mut self.patches,
                self.prior,
                index_address,
                &NULL_TAG_INDEX.to_le_bytes(),
                &fill.handle.to_le_bytes(),
                &fill.path,
            )?;
            // A blank reference's group slot holds whatever was last there,
            // so what it holds now is the expected value for the write.
            let group_address = checked_add(fill.field_address, TAG_REFERENCE_GROUP_OFFSET)?;
            let live = self.memory.read(group_address, 4)?;
            let desired = fill.group_tag.to_le_bytes();
            if live != desired {
                if !self.memory.is_writable(group_address, 4)? {
                    return Err(format!("destination is not writable at {}", fill.path));
                }
                self.patches.push(PokePatch {
                    address: group_address,
                    expected: live,
                    edited: desired.to_vec(),
                    field_path: fill.path.clone(),
                });
            }
        }
        Ok(())
    }

    /// Best effort: a reference whose target is not loaded, or whose bytes
    /// cannot be read, simply does not count.
    fn reference_layout_agrees(&self, reference: &SurveyedReference) -> bool {
        let Ok(tag) = self.index.find(&reference.name, reference.group_tag) else {
            return false;
        };
        let Ok(live) = self.memory.read(reference.field_address, TAG_REFERENCE_SIZE) else {
            return false;
        };
        let word = |offset: u64| {
            let start = offset as usize;
            live.get(start..start + 4)
                .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
                .map(u32::from_le_bytes)
        };
        word(TAG_REFERENCE_GROUP_OFFSET) == Some(reference.group_tag)
            && word(TAG_REFERENCE_INDEX_OFFSET) == Some(tag.handle)
    }
}

fn root_data_address(
    memory: &dyn RuntimeMemory,
    tag: &RuntimeTag,
    expected_size: usize,
) -> Result<u64, String> {
    let descriptor = memory.read(tag.root_descriptor, 12)?;
    let count = u32::from_le_bytes(descriptor[0..4].try_into().unwrap());
    if count != 1 {
        return Err("load a mission first (root tag block is unavailable)".to_owned());
    }
    let data = memory.resolve_offset(u32::from_le_bytes(descriptor[4..8].try_into().unwrap()))?;
    let definition =
        memory.resolve_offset(u32::from_le_bytes(descriptor[8..12].try_into().unwrap()))?;
    memory
        .read(definition, 1)
        .map_err(|_| "root block definition is unreadable".to_owned())?;
    memory
        .read(data, expected_size)
        .map_err(|_| "root tag data is unreadable".to_owned())?;
    Ok(data)
}

fn compile_plan(
    memory: &dyn RuntimeMemory,
    profile: RuntimeBuildProfile,
    index: &RuntimeTagIndex,
    string_ids: LoadStringIds<'_>,
    baseline: &TagFile,
    edited: &TagFile,
    tag_path: &str,
    group_tag: u32,
    prior: Option<&LastPoke>,
) -> Result<PokePlan, String> {
    let live_tag = index.find(tag_path, group_tag)?.clone();
    validate_runtime_tag_entry(memory, &live_tag)?;
    let root_address = root_data_address(memory, &live_tag, baseline.root().size())?;
    let normalized_path = normalize_tag_path(tag_path);
    let prior = prior.filter(|last| {
        last.originals.len() == last.plan.patches.len()
            && last.plan.identity == index.identity
            && last.plan.tag_path == normalized_path
            && last.plan.group_tag == group_tag
            && last.plan.tag_handle == live_tag.handle
            && last.plan.tag_entry_address == live_tag.entry_address
            && last.plan.tag_name_pointer == live_tag.name_pointer
            && last.plan.root_address == root_address
    });
    let mut planner = Planner {
        memory,
        index,
        string_ids: LazyStringIds::new(string_ids),
        prior,
        patches: Vec::new(),
        surveyed_references: Vec::new(),
        deferred_fills: Vec::new(),
        reference_targets: Vec::new(),
        writes_string_ids: false,
    };
    planner.plan(baseline.root(), edited.root(), root_address)?;
    // A plan that restores a previous poke's string id writes one without
    // resolving a name, but it is still refused if the registry is rebuilt
    // before the write, so it records the registry state too.
    let string_id_registry = if planner.writes_string_ids {
        planner.string_ids.get()?.registry.clone()
    } else {
        None
    };
    planner
        .patches
        .sort_by_key(|patch| (patch.address, patch.edited.len()));
    for pair in planner.patches.windows(2) {
        let first_end = checked_add(pair[0].address, pair[0].edited.len() as u64)?;
        if first_end > pair[1].address {
            return Err(format!(
                "overlapping runtime patches at {} and {}",
                pair[0].field_path, pair[1].field_path
            ));
        }
    }
    let chain_originals = planner
        .patches
        .iter()
        .map(|patch| {
            prior.and_then(|last| {
                last.plan
                    .patches
                    .iter()
                    .position(|prior_patch| {
                        prior_patch.address == patch.address
                            && prior_patch.edited.len() == patch.edited.len()
                            && prior_patch.field_path == patch.field_path
                    })
                    .and_then(|index| last.originals.get(index).cloned())
            })
        })
        .collect();
    Ok(PokePlan {
        profile,
        identity: index.identity.clone(),
        tag_path: normalized_path,
        group_tag,
        tag_handle: live_tag.handle,
        tag_entry_address: live_tag.entry_address,
        tag_name_pointer: live_tag.name_pointer,
        root_address,
        patches: planner.patches,
        chain_originals,
        reference_targets: planner.reference_targets,
        string_id_registry,
    })
}

/// Whether what the plan's values denote is still what preflight saw: every
/// referenced tag still in its slot under the same salt and name, and the
/// string-id registry (`registry`, read now) in the state the plan's ids were
/// resolved in. Checked before a write and before an undo, which restores
/// preflight-era values.
#[cfg_attr(not(windows), allow(dead_code))]
fn validate_plan_targets(
    memory: &dyn RuntimeMemory,
    plan: &PokePlan,
    registry: Option<&StringIdRegistry>,
) -> Result<(), String> {
    if plan
        .reference_targets
        .iter()
        .any(|target| validate_runtime_tag_entry(memory, target).is_err())
    {
        return Err("a referenced tag was unloaded or moved; run preflight again".to_owned());
    }
    if let Some(planned) = &plan.string_id_registry
        && registry != Some(planned)
    {
        return Err("the game's string ids were rebuilt; run preflight again".to_owned());
    }
    Ok(())
}

#[cfg(windows)]
mod platform {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::ffi::c_void;
    use std::fs::File;
    use std::io::Read;
    use std::mem::size_of;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, OnceLock};
    use windows::Win32::Foundation::{CloseHandle, ERROR_BAD_LENGTH, FILETIME, HANDLE};
    use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, PROCESSENTRY32W,
        Process32FirstW, Process32NextW, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY,
        PAGE_GUARD, PAGE_NOACCESS, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQueryEx,
    };
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION,
        PROCESS_VM_READ, PROCESS_VM_WRITE,
    };

    /// A remote address as the pointer type the memory calls take. It is
    /// never dereferenced here, but a plain cast to a narrower pointer would
    /// silently truncate it and name some other address in the game.
    pub(super) fn remote_pointer(address: u64) -> Result<*const c_void, String> {
        usize::try_from(address)
            .map(|address| address as *const c_void)
            .map_err(|_| "runtime address does not fit this build's pointers".to_owned())
    }

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful open and is owned by
            // this value alone (neither `Clone` nor `Copy`), so it is closed
            // exactly once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    pub(super) struct ProcessMemory {
        handle: OwnedHandle,
        identity: RuntimeIdentity,
        profile: RuntimeBuildProfile,
        segment_table: u64,
    }

    /// Shared rather than cloned out: the index holds up to 65,536 tags, each
    /// with its own path, and a preflight only reads it.
    static RUNTIME_INDEX_CACHE: OnceLock<Mutex<Option<Arc<RuntimeTagIndex>>>> = OnceLock::new();
    static VERIFIED_PROCESS_CACHE: OnceLock<Mutex<Option<VerifiedProcess>>> = OnceLock::new();
    /// The last string-id index read, with the process it was read from; see
    /// [`runtime_string_id_index`].
    static STRING_ID_INDEX_CACHE: OnceLock<Mutex<Option<StringIdCacheEntry>>> = OnceLock::new();

    /// A string-id index, and the process it was read from.
    type StringIdCacheEntry = (RuntimeIdentity, Arc<RuntimeStringIdIndex>);

    fn string_id_cache() -> &'static Mutex<Option<StringIdCacheEntry>> {
        STRING_ID_INDEX_CACHE.get_or_init(|| Mutex::new(None))
    }

    /// A process whose two binaries have already been hashed, so a repeat
    /// attach can skip re-hashing 245 MiB. The profile is cached alongside the
    /// identity because it is the result of that hashing.
    #[derive(Clone, Copy)]
    struct VerifiedProcess {
        process_id: u32,
        creation_time: u64,
        module_base: u64,
        profile: RuntimeBuildProfile,
    }

    fn index_cache() -> &'static Mutex<Option<Arc<RuntimeTagIndex>>> {
        RUNTIME_INDEX_CACHE.get_or_init(|| Mutex::new(None))
    }

    fn cache_guard() -> std::sync::MutexGuard<'static, Option<Arc<RuntimeTagIndex>>> {
        index_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn verified_process_cache() -> &'static Mutex<Option<VerifiedProcess>> {
        VERIFIED_PROCESS_CACHE.get_or_init(|| Mutex::new(None))
    }

    fn verified_profile(
        process_id: u32,
        creation_time: u64,
        module_base: u64,
    ) -> Option<RuntimeBuildProfile> {
        verified_process_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .filter(|verified| {
                verified.process_id == process_id
                    && verified.creation_time == creation_time
                    && verified.module_base == module_base
            })
            .map(|verified| verified.profile)
    }

    fn store_verified_process(
        process_id: u32,
        creation_time: u64,
        module_base: u64,
        profile: RuntimeBuildProfile,
    ) {
        *verified_process_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(VerifiedProcess {
            process_id,
            creation_time,
            module_base,
            profile,
        });
    }

    fn cached_index(identity: &RuntimeIdentity) -> Option<Arc<RuntimeTagIndex>> {
        cache_guard()
            .as_ref()
            .filter(|index| index.identity == *identity)
            .cloned()
    }

    fn cached_identity_matches(identity: &RuntimeIdentity) -> bool {
        cache_guard()
            .as_ref()
            .is_some_and(|index| index.identity == *identity)
    }

    fn store_cached_index(index: Arc<RuntimeTagIndex>) {
        *cache_guard() = Some(index);
    }

    fn clear_cached_index() {
        *cache_guard() = None;
    }

    pub(super) fn clear_runtime_cache() {
        clear_cached_index();
        *string_id_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    impl RuntimeMemory for ProcessMemory {
        fn read(&self, address: u64, length: usize) -> Result<Vec<u8>, String> {
            if length == 0 {
                return Ok(Vec::new());
            }
            self.query_region(address, length, false)?;
            let source = remote_pointer(address)?;
            let mut bytes = vec![0u8; length];
            let mut read = 0usize;
            // SAFETY: the destination is `bytes`, an owned buffer of exactly
            // `length` bytes; the source address is in the other process and
            // never dereferenced here. `read` is a live local.
            unsafe {
                ReadProcessMemory(
                    self.handle.0,
                    source,
                    bytes.as_mut_ptr().cast(),
                    length,
                    Some(&mut read),
                )
                .map_err(|error| format!("could not read game memory: {error}"))?;
            }
            if read != length {
                return Err("short read from game memory".to_owned());
            }
            Ok(bytes)
        }

        fn is_writable(&self, address: u64, length: usize) -> Result<bool, String> {
            // A committed page that is merely read-only is an answer, not a
            // failure: the callers name the field it belongs to.
            match self.query_region(address, length, true) {
                Ok(()) => Ok(true),
                Err(error) if error == DESTINATION_NOT_WRITABLE => Ok(false),
                Err(error) => Err(error),
            }
        }

        fn resolve_offset(&self, encoded: u32) -> Result<u64, String> {
            let (segment, byte_offset) = encoded_offset_parts(encoded)?;
            let segment_entry = checked_index(self.segment_table, segment, 8)?;
            let base = read_u64(self, segment_entry)?;
            if base == 0 {
                return Err("runtime segment is not loaded".to_owned());
            }
            checked_add(base, byte_offset)
        }
    }

    /// What `query_region` reports for a committed page that cannot be
    /// written, so `is_writable` can tell it from a page that cannot be read.
    const DESTINATION_NOT_WRITABLE: &str = "runtime destination is not writable";

    impl ProcessMemory {
        /// The committed region that holds `address`, and where it ends.
        fn committed_region(&self, address: u64) -> Result<(MEMORY_BASIC_INFORMATION, u64), String> {
            let mut info = MEMORY_BASIC_INFORMATION::default();
            let queried = remote_pointer(address)?;
            // SAFETY: `info` is a live local of the size passed, as the
            // call requires; the queried address is only an input.
            let returned = unsafe {
                VirtualQueryEx(
                    self.handle.0,
                    Some(queried),
                    &mut info,
                    size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            if returned == 0 || info.State != MEM_COMMIT {
                return Err("runtime pointer references uncommitted memory".to_owned());
            }
            let base = info.BaseAddress as usize as u64;
            let region_end = checked_add(base, info.RegionSize as u64)?;
            if region_end <= address {
                return Err("invalid runtime memory region".to_owned());
            }
            Ok((info, region_end))
        }

        fn query_region(&self, address: u64, length: usize, write: bool) -> Result<(), String> {
            let end = checked_add(address, length as u64)?;
            let mut cursor = address;
            while cursor < end {
                let (info, region_end) = self.committed_region(cursor)?;
                let protection = info.Protect;
                if protection.contains(PAGE_GUARD) || protection.contains(PAGE_NOACCESS) {
                    return Err("runtime pointer references inaccessible memory".to_owned());
                }
                if write
                    && ![
                        PAGE_READWRITE,
                        PAGE_WRITECOPY,
                        PAGE_EXECUTE_READWRITE,
                        PAGE_EXECUTE_WRITECOPY,
                    ]
                    .iter()
                    .any(|allowed| protection.contains(*allowed))
                {
                    return Err(DESTINATION_NOT_WRITABLE.to_owned());
                }
                cursor = region_end.min(end);
            }
            Ok(())
        }
    }

    impl RuntimeWriteMemory for ProcessMemory {
        fn write(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
            self.query_region(address, bytes.len(), true)?;
            let destination = remote_pointer(address)?;
            let mut written = 0usize;
            // SAFETY: the source is `bytes`, readable for its own length,
            // which is the length passed; the destination is in the other
            // process. `written` is a live local.
            unsafe {
                WriteProcessMemory(
                    self.handle.0,
                    destination,
                    bytes.as_ptr().cast(),
                    bytes.len(),
                    Some(&mut written),
                )
                .map_err(|error| format!("could not write game memory: {error}"))?;
            }
            if written != bytes.len() {
                return Err("short write to game memory".to_owned());
            }
            Ok(())
        }
    }

    #[derive(Clone)]
    struct ModuleInfo {
        name: String,
        path: PathBuf,
        base: u64,
        size: usize,
    }

    fn wide_string(value: &[u16]) -> String {
        let end = value
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(value.len());
        String::from_utf16_lossy(&value[..end])
    }

    fn process_ids() -> Result<Vec<u32>, String> {
        // SAFETY: no pointers are passed; the returned handle is owned by
        // `OwnedHandle`, which closes it.
        let snapshot = OwnedHandle(unsafe {
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
                .map_err(|error| format!("could not enumerate processes: {error}"))?
        });
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ids = Vec::new();
        // SAFETY (both calls below): `entry` is a live local with `dwSize`
        // set to its size, as Toolhelp requires, and `snapshot` is open.
        if unsafe { Process32FirstW(snapshot.0, &mut entry) }.is_ok() {
            loop {
                if wide_string(&entry.szExeFile).eq_ignore_ascii_case(PROCESS_NAME) {
                    ids.push(entry.th32ProcessID);
                }
                if unsafe { Process32NextW(snapshot.0, &mut entry) }.is_err() {
                    break;
                }
            }
        }
        Ok(ids)
    }

    fn modules(process_id: u32) -> Result<Vec<ModuleInfo>, String> {
        // Toolhelp documents that a module snapshot fails with
        // ERROR_BAD_LENGTH while the target is loading or unloading modules,
        // and that the caller should try again. A mission load does exactly
        // that, and it is when a poke is most likely.
        const ATTEMPTS: u32 = 5;
        let mut attempt = 1;
        let snapshot = loop {
            // SAFETY: no pointers are passed; the returned handle is owned by
            // `OwnedHandle`, which closes it.
            let result = unsafe {
                CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, process_id)
            };
            match result {
                Ok(handle) => break OwnedHandle(handle),
                Err(error)
                    if error.code() == ERROR_BAD_LENGTH.to_hresult() && attempt < ATTEMPTS =>
                {
                    attempt += 1;
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(error) => return Err(format!("could not enumerate game modules: {error}")),
            }
        };
        let mut entry = MODULEENTRY32W {
            dwSize: size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        let mut modules = Vec::new();
        // SAFETY (both calls below): `entry` is a live local with `dwSize`
        // set to its size, as Toolhelp requires, and `snapshot` is open.
        if unsafe { Module32FirstW(snapshot.0, &mut entry) }.is_ok() {
            loop {
                modules.push(ModuleInfo {
                    name: wide_string(&entry.szModule),
                    path: PathBuf::from(wide_string(&entry.szExePath)),
                    base: entry.modBaseAddr as usize as u64,
                    size: entry.modBaseSize as usize,
                });
                if unsafe { Module32NextW(snapshot.0, &mut entry) }.is_err() {
                    break;
                }
            }
        }
        Ok(modules)
    }

    fn sha256(path: &Path) -> Result<String, String> {
        let mut file = File::open(path)
            .map_err(|error| format!("could not open {}: {error}", path.display()))?;
        let mut hasher = Sha256::new();
        // On the heap: a worker thread's default stack is 2 MiB, and an
        // overflow there aborts the app where no panic handler can catch it.
        let mut buffer = vec![0u8; 1024 * 1024];
        loop {
            let count = file
                .read(&mut buffer)
                .map_err(|error| format!("could not hash {}: {error}", path.display()))?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
        }
        Ok(format!("{:X}", hasher.finalize()))
    }

    fn creation_time(handle: HANDLE) -> Result<u64, String> {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: every out-parameter is a live local `FILETIME`, and the
        // handle is open for the duration of the call.
        unsafe {
            GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
                .map_err(|error| format!("could not identify game process: {error}"))?;
        }
        Ok((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
    }

    fn attach(write: bool) -> Result<(ProcessMemory, ModuleInfo), String> {
        let ids = process_ids()?;
        let process_id = match ids.as_slice() {
            [] => return Err("game not running".to_owned()),
            [only] => *only,
            _ => return Err("multiple matching game processes are running".to_owned()),
        };
        let modules = modules(process_id)?;
        modules
            .iter()
            .find(|module| module.name.eq_ignore_ascii_case(PROCESS_NAME))
            .ok_or_else(|| "game executable module is missing".to_owned())?;
        let dll = modules
            .iter()
            .find(|module| module.name.eq_ignore_ascii_case(TAG_DLL_NAME))
            .cloned()
            .ok_or_else(|| "load a mission first (tag module is not loaded)".to_owned())?;
        let mut rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ;
        if write {
            rights |= PROCESS_VM_WRITE | PROCESS_VM_OPERATION;
        }
        // SAFETY: no pointers are passed; the returned handle is owned by
        // `OwnedHandle`, which closes it.
        let handle = OwnedHandle(unsafe {
            OpenProcess(rights, false, process_id)
                .map_err(|error| format!("could not open game process: {error}"))?
        });
        let creation_time = creation_time(handle.0)?;
        let profile = match verified_profile(process_id, creation_time, dll.base) {
            Some(profile) => profile,
            None => {
                clear_cached_index();
                // Only the tag module picks the profile (see `PROFILES`), so
                // the host executable is not hashed.
                let dll_sha256 = sha256(&dll.path)?;
                println!("Tag module SHA256: {}", dll_sha256);
                let profile = *PROFILES
                    .iter()
                    .find(|profile| {
                        profile.dll_sha256 == dll_sha256
                    })
                    .ok_or_else(|| {
                        "Unsupported game build, please check you have the latest game and Baboon version."
                            .to_owned()
                    })?;

                println!("Profile selected: {}", profile.label);
                store_verified_process(process_id, creation_time, dll.base, profile);
                profile
            }
        };
        let table_pointer = checked_add(dll.base, profile.tag_table_pointer_rva)?;
        if profile.rvas().iter().any(|rva| *rva >= dll.size as u64) {
            return Err("unsupported tag module layout".to_owned());
        }
        let provisional = ProcessMemory {
            handle,
            identity: RuntimeIdentity {
                process_id,
                creation_time,
                module_base: dll.base,
                tag_table: 0,
            },
            profile,
            segment_table: checked_add(dll.base, profile.segment_table_rva)?,
        };
        let tag_table = read_u64(&provisional, table_pointer)?;
        if tag_table == 0 {
            return Err("load a mission first (tag table is empty)".to_owned());
        }
        let mut memory = provisional;
        memory.identity.tag_table = tag_table;
        if !cached_identity_matches(&memory.identity) {
            clear_cached_index();
        }
        Ok((memory, dll))
    }

    fn read_c_string(memory: &ProcessMemory, address: u64) -> Result<String, String> {
        if address == 0 {
            return Err("runtime tag has a null name".to_owned());
        }
        let mut bytes = Vec::new();
        let mut cursor = address;
        while bytes.len() < MAX_RUNTIME_NAME {
            // Never ask past the end of the region: a name that ends within
            // one chunk of it is readable, the bytes after it may not be.
            let (_, region_end) = memory.committed_region(cursor)?;
            let available = usize::try_from(region_end - cursor).unwrap_or(usize::MAX);
            let chunk = memory.read(cursor, available.min(64))?;
            if let Some(end) = chunk.iter().position(|&byte| byte == 0) {
                bytes.extend_from_slice(&chunk[..end]);
                return String::from_utf8(bytes)
                    .map_err(|_| "runtime tag name is not UTF-8".to_owned());
            }
            bytes.extend_from_slice(&chunk);
            cursor = checked_add(cursor, chunk.len() as u64)?;
        }
        Err("runtime tag name is not terminated".to_owned())
    }

    fn discover_index(memory: &ProcessMemory) -> Result<RuntimeTagIndex, String> {
        let object = memory.identity.tag_table;
        let element_size = read_u32(memory, checked_add(object, 0x20)?)? as usize;
        let maximum = read_u32(memory, checked_add(object, 0x2c)?)? as usize;
        let high_water = read_u32(memory, checked_add(object, 0x44)?)? as usize;
        let used = read_u32(memory, checked_add(object, 0x48)?)? as usize;
        let entries = read_u64(memory, checked_add(object, 0x50)?)?;
        let bitset = read_u64(memory, checked_add(object, 0x58)?)?;
        if element_size != TAG_ENTRY_SIZE
            || maximum == 0
            || maximum > MAX_RUNTIME_TAGS
            || high_water > maximum
            || used > high_water
            || entries == 0
            || bitset == 0
        {
            return Err("unsupported live tag-table layout".to_owned());
        }
        let bits = memory.read(bitset, high_water.div_ceil(8))?;
        let entries_length = high_water
            .checked_mul(TAG_ENTRY_SIZE)
            .ok_or_else(|| "runtime tag-table size overflow".to_owned())?;
        let entry_bytes = memory.read(entries, entries_length)?;
        struct PendingTag {
            index: usize,
            salt: u16,
            group_tag: u32,
            name_pointer: u64,
            entry_address: u64,
        }

        let mut pending = Vec::with_capacity(used);
        for index in 0..high_water {
            if bits[index / 8] & (1 << (index % 8)) == 0 {
                continue;
            }
            let entry = checked_index(entries, index, TAG_ENTRY_SIZE)?;
            let entry_offset = index * TAG_ENTRY_SIZE;
            let bytes = &entry_bytes[entry_offset..entry_offset + TAG_ENTRY_SIZE];
            let group_offset = TAG_ENTRY_GROUP_OFFSET as usize;
            let name_offset = TAG_ENTRY_NAME_OFFSET as usize;
            let salt = u16::from_le_bytes(bytes[0..2].try_into().unwrap());
            let group_tag =
                u32::from_le_bytes(bytes[group_offset..group_offset + 4].try_into().unwrap());
            let name_pointer =
                u64::from_le_bytes(bytes[name_offset..name_offset + 8].try_into().unwrap());
            pending.push(PendingTag {
                index,
                salt,
                group_tag,
                name_pointer,
                entry_address: entry,
            });
        }
        let pointers: Vec<u64> = pending.iter().map(|tag| tag.name_pointer).collect();
        // The last name usually sits near the end of its allocation, so the
        // pool stops where the region holding it does rather than reading
        // into memory that may not be committed.
        let pool_limit = pointers
            .iter()
            .copied()
            .max()
            .filter(|&maximum| maximum != 0)
            .and_then(|maximum| memory.committed_region(maximum).ok())
            .map_or(u64::MAX, |(_, region_end)| region_end);
        let name_pool = match runtime_name_pool_bounds(&pointers, pool_limit)? {
            Some((start, length)) => match memory.read(start, length) {
                Ok(bytes) => Some((start, bytes)),
                Err(error) => {
                    eprintln!(
                        "Runtime tag-name pool is unreadable ({error}); reading names one at a time"
                    );
                    None
                }
            },
            None => None,
        };
        let mut tags = Vec::with_capacity(used);
        for pending in pending {
            // A name the pool cannot hold whole (one that runs past its
            // region) is read on its own instead.
            let pooled = name_pool.as_ref().and_then(|(start, bytes)| {
                runtime_name_from_pool(*start, bytes, pending.name_pointer).ok()
            });
            let path = match pooled {
                Some(path) => path,
                None => read_c_string(memory, pending.name_pointer)?,
            };
            let handle = (u32::from(pending.salt) << 16) | pending.index as u32;
            tags.push(RuntimeTag {
                path,
                group_tag: pending.group_tag,
                handle,
                entry_address: pending.entry_address,
                name_pointer: pending.name_pointer,
                root_descriptor: checked_add(pending.entry_address, TAG_ENTRY_ROOT_OFFSET)?,
            });
        }
        if tags.len() != used {
            return Err("live tag-table allocation map is inconsistent".to_owned());
        }
        Ok(RuntimeTagIndex::new(memory.identity.clone(), tags))
    }

    fn validate_baseline_sample(
        memory: &ProcessMemory,
        index: &RuntimeTagIndex,
        tag: &RuntimeTag,
        baseline: &TagFile,
    ) -> Result<bool, String> {
        let root = baseline.root();
        let live_root = root_data_address(memory, tag, root.size())?;
        let mut compared = 0usize;
        probe_inline_scalars(memory, root, live_root, "", &mut compared)?;
        if index.find(&tag.path, tag.group_tag)?.entry_address != tag.entry_address {
            return Err("runtime tag index changed during discovery".to_owned());
        }
        Ok(compared > 0)
    }

    fn validate_discovery(
        memory: &ProcessMemory,
        index: &RuntimeTagIndex,
        source: &TagSource,
        entries: &[TagEntry],
        current_path: &str,
        current_group: u32,
        current_baseline: &TagFile,
    ) -> Result<(), String> {
        let current = index.find(current_path, current_group)?;
        let mut groups = HashSet::new();
        let mut validated = 0usize;
        if validate_baseline_sample(memory, index, current, current_baseline)? {
            groups.insert(current_group);
            validated += 1;
        }
        for entry in entries {
            if validated >= 3 || groups.contains(&entry.group_tag) {
                continue;
            }
            if entry.group_tag == current_group
                && normalize_tag_path(&entry.display_path) == normalize_tag_path(current_path)
            {
                continue;
            }
            let Ok(live) = index.find(&entry.display_path, entry.group_tag) else {
                continue;
            };
            let Ok(baseline) = read_entry(source, entry) else {
                continue;
            };
            // Another tag only corroborates the index. One that is resident
            // but unpopulated, or changed at runtime, fails to corroborate it;
            // it must not block poking this tag.
            if let Ok(true) = validate_baseline_sample(memory, index, live, &baseline) {
                groups.insert(entry.group_tag);
                validated += 1;
            }
        }
        if validated < 3 {
            return Err(
                "load a mission first (not enough known tag groups passed the discovery probe)"
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// The string-id index for the registry as it is now: the one read last
    /// while the registry has not moved, else a fresh read. A fresh read is
    /// the 23 MB mapping table, up to 26 MB of names and the pointer table,
    /// across processes, which every Ctrl+P used to pay.
    fn runtime_string_id_index(
        memory: &ProcessMemory,
    ) -> Result<Arc<RuntimeStringIdIndex>, String> {
        let registry = read_string_id_registry(memory)?;
        let mut cache = string_id_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((identity, index)) = cache.as_ref()
            && *identity == memory.identity
            && index.registry.as_ref() == Some(&registry)
        {
            return Ok(Arc::clone(index));
        }
        let index = Arc::new(build_runtime_string_id_index(memory, registry)?);
        *cache = Some((memory.identity.clone(), Arc::clone(&index)));
        Ok(index)
    }

    /// The registry's addresses and counters, checked for sanity. Cheap: five
    /// small reads.
    fn read_string_id_registry(memory: &ProcessMemory) -> Result<StringIdRegistry, String> {
        let address = |rva| checked_add(memory.identity.module_base, rva);
        let storage_address = read_u64(memory, address(memory.profile.string_id_storage_rva)?)?;
        let storage_used =
            read_u32(memory, address(memory.profile.string_id_storage_used_rva)?)? as usize;
        let strings_address = read_u64(memory, address(memory.profile.string_id_strings_rva)?)?;
        let count = read_u32(memory, address(memory.profile.string_id_count_rva)?)? as usize;
        let table_address = read_u64(memory, address(memory.profile.string_id_mapping_table_rva)?)?;
        if storage_address == 0 || strings_address == 0 || table_address == 0 || count == 0 {
            return Err("runtime string id registry is not initialized".to_owned());
        }
        if storage_used == 0 || storage_used > STRING_ID_STORAGE_CAPACITY {
            return Err("runtime string id name storage has an invalid size".to_owned());
        }
        if !(STRING_ID_BUILTIN_COUNT..=STRING_ID_MAX_ENTRIES).contains(&count) {
            return Err(
                "runtime string id registry count is outside the supported range".to_owned(),
            );
        }
        Ok(StringIdRegistry {
            table_address,
            storage_address,
            strings_address,
            count,
            storage_used,
        })
    }

    fn build_runtime_string_id_index(
        memory: &ProcessMemory,
        registry: StringIdRegistry,
    ) -> Result<RuntimeStringIdIndex, String> {
        let address = |rva| checked_add(memory.identity.module_base, rva);
        let StringIdRegistry {
            table_address,
            storage_address,
            strings_address,
            count,
            storage_used,
        } = registry;

        let header = memory.read(table_address, STRING_ID_TABLE_HEADER_SIZE)?;
        let bucket_count = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
        let max_entries = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let value_size = u64::from_le_bytes(header[8..16].try_into().unwrap()) as usize;
        if bucket_count != STRING_ID_BUCKET_COUNT
            || max_entries != STRING_ID_MAX_ENTRIES
            || value_size != STRING_ID_VALUE_SIZE
        {
            return Err("unsupported runtime string id mapping-table layout".to_owned());
        }
        let allocation_size = STRING_ID_TABLE_HEADER_SIZE
            .checked_add(
                bucket_count
                    .checked_mul(8)
                    .ok_or_else(|| "runtime string id table size overflow".to_owned())?,
            )
            .and_then(|size| {
                max_entries
                    .checked_mul(STRING_ID_NODE_SIZE)
                    .and_then(|nodes| size.checked_add(nodes))
            })
            .ok_or_else(|| "runtime string id table size overflow".to_owned())?;
        let table = memory.read(table_address, allocation_size)?;
        let storage = memory.read(storage_address, storage_used)?;
        let mut index = parse_runtime_string_id_table(table_address, &table, &storage, count)?;
        index.registry = Some(registry);

        let strings_size = count
            .checked_mul(8)
            .ok_or_else(|| "runtime string id pointer table size overflow".to_owned())?;
        let strings = memory.read(strings_address, strings_size)?;
        let builtins_address = address(memory.profile.string_id_builtin_table_rva)?;
        let builtins = memory.read(
            builtins_address,
            STRING_ID_BUILTIN_COUNT
                .checked_mul(16)
                .ok_or_else(|| "runtime built-in string id table size overflow".to_owned())?,
        )?;
        for registration_index in 0..count {
            let pointer_offset = registration_index * 8;
            let name_pointer = u64::from_le_bytes(
                strings[pointer_offset..pointer_offset + 8]
                    .try_into()
                    .unwrap(),
            );
            let storage_offset =
                u32::try_from(name_pointer.checked_sub(storage_address).ok_or_else(|| {
                    "runtime string id pointer precedes the name storage".to_owned()
                })?)
                .map_err(|_| "runtime string id pointer is outside the name storage".to_owned())?;
            let name = string_id_storage_name(&storage, storage_offset)?;
            let expected = if registration_index < STRING_ID_BUILTIN_COUNT {
                let offset = registration_index * 16;
                u32::from_le_bytes(builtins[offset..offset + 4].try_into().unwrap())
            } else {
                STRING_ID_SET_ZERO_BUILTIN_COUNT
                    .checked_add(
                        u32::try_from(registration_index - STRING_ID_BUILTIN_COUNT)
                            .map_err(|_| "dynamic string id index overflow".to_owned())?,
                    )
                    .ok_or_else(|| "dynamic string id index overflow".to_owned())?
            };
            let normalized = normalize_string_id_bytes(name)?.unwrap_or_default();
            if index.by_name.get(&normalized) != Some(&expected) {
                let normalized = String::from_utf8_lossy(&normalized);
                return Err(format!(
                    "runtime string id registration cross-check failed at index {registration_index} ({normalized})"
                ));
            }
        }
        Ok(index)
    }

    pub(super) fn prepare(
        source: &TagSource,
        entries: &[TagEntry],
        entry: &TagEntry,
        edited_bytes: &[u8],
        prior: Option<&LastPoke>,
    ) -> Result<PokePlan, String> {
        let baseline = read_entry(source, entry)
            .map_err(|error| format!("could not read shipped tag: {error:#}"))?;
        let edited = TagFile::read_from_bytes(edited_bytes)
            .map_err(|error| format!("could not snapshot edited tag: {error}"))?;
        if baseline.header.group_tag != edited.header.group_tag
            || edited.header.group_tag != entry.group_tag
        {
            return Err("edited tag group does not match the shipped tag".to_owned());
        }
        validate_poke_structure(baseline.root(), edited.root(), "")?;
        let (memory, _) = attach(false)?;
        let string_ids = || runtime_string_id_index(&memory);
        if let Some(index) = cached_index(&memory.identity) {
            match compile_plan(
                &memory,
                memory.profile,
                &index,
                &string_ids,
                &baseline,
                &edited,
                &entry.display_path,
                entry.group_tag,
                prior,
            ) {
                Ok(plan) => return Ok(plan),
                Err(error) if should_refresh_runtime_index(&error) => {
                    clear_cached_index();
                }
                Err(error) => return Err(error),
            }
        }
        let index = Arc::new(discover_index(&memory)?);
        validate_discovery(
            &memory,
            &index,
            source,
            entries,
            &entry.display_path,
            entry.group_tag,
            &baseline,
        )?;
        store_cached_index(Arc::clone(&index));
        compile_plan(
            &memory,
            memory.profile,
            &index,
            &string_ids,
            &baseline,
            &edited,
            &entry.display_path,
            entry.group_tag,
            prior,
        )
    }

    fn validate_identity(memory: &ProcessMemory, plan: &PokePlan) -> Result<(), String> {
        if memory.identity != plan.identity {
            return Err("game process or tag table changed; run preflight again".to_owned());
        }
        let tag = RuntimeTag {
            path: plan.tag_path.clone(),
            group_tag: plan.group_tag,
            handle: plan.tag_handle,
            entry_address: plan.tag_entry_address,
            name_pointer: plan.tag_name_pointer,
            root_descriptor: checked_add(plan.tag_entry_address, TAG_ENTRY_ROOT_OFFSET)?,
        };
        if validate_runtime_tag_entry(memory, &tag).is_err()
            || root_data_address(memory, &tag, 1)? != plan.root_address
        {
            return Err("live tag allocation changed; run preflight again".to_owned());
        }
        // A registry that cannot be read now is not the one the plan used.
        let registry = plan
            .string_id_registry
            .as_ref()
            .and_then(|_| read_string_id_registry(memory).ok());
        validate_plan_targets(memory, plan, registry.as_ref())
    }

    pub(super) fn execute(plan: PokePlan) -> Result<(LastPoke, PokeReport), String> {
        let (memory, _) = attach(true)?;
        validate_identity(&memory, &plan)?;
        let (mut originals, report) = apply_transaction(&memory, &plan.patches)?;
        for (original, chain_original) in originals.iter_mut().zip(&plan.chain_originals) {
            if let Some(chain_original) = chain_original {
                *original = chain_original.clone();
            }
        }
        Ok((LastPoke { plan, originals }, report))
    }

    pub(super) fn undo(last: &LastPoke) -> Result<PokeReport, String> {
        let (memory, _) = attach(true)?;
        validate_identity(&memory, &last.plan)?;
        undo_transaction(&memory, &last.plan.patches, &last.originals)
    }

    /// Memory access to this very process, for exercising the real read,
    /// write and protection checks on buffers a test controls. It addresses
    /// no game, so the profile and tag table are placeholders never read.
    #[cfg(test)]
    pub(super) fn current_process_memory() -> Result<ProcessMemory, String> {
        use windows::Win32::System::Threading::GetCurrentProcessId;
        // SAFETY: no pointers are passed; the returned handle is owned by
        // `OwnedHandle`, which closes it.
        let (process_id, handle) = unsafe {
            let process_id = GetCurrentProcessId();
            let handle = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION
                    | PROCESS_VM_READ
                    | PROCESS_VM_WRITE
                    | PROCESS_VM_OPERATION,
                false,
                process_id,
            )
            .map_err(|error| format!("could not open this process: {error}"))?;
            (process_id, OwnedHandle(handle))
        };
        Ok(ProcessMemory {
            handle,
            identity: RuntimeIdentity {
                process_id,
                creation_time: 0,
                module_base: 0,
                tag_table: 0,
            },
            profile: CU2_PROFILE,
            segment_table: 0,
        })
    }

    #[cfg(test)]
    pub(super) fn manual_read_only_discovery() -> Result<usize, String> {
        let (memory, _) = attach(false)?;
        discover_index(&memory).map(|index| index.tags.len())
    }

    #[cfg(test)]
    pub(super) fn manual_read_only_string_id_index_diagnostic() -> Result<String, String> {
        let (memory, _) = attach(false)?;
        let index = runtime_string_id_index(&memory)?;
        let warthog = index.resolve("warthog_d")?;
        let fork = index.resolve("fork_d")?;
        let empty = match index.by_name.get(b"".as_slice()) {
            Some(id) => format!("0x{id:08X}"),
            None => "not registered".to_owned(),
        };
        Ok(format!(
            "{} registered string ids; warthog_d=0x{warthog:08X}; fork_d=0x{fork:08X}; empty name {empty}; all {} built-ins cross-checked",
            index.by_name.len(),
            STRING_ID_BUILTIN_COUNT
        ))
    }

    #[cfg(test)]
    pub(super) fn manual_read_only_root_diagnostic(path: &str) -> Result<String, String> {
        let (memory, _) = attach(false)?;
        let index = match cached_index(&memory.identity) {
            Some(index) => index,
            None => {
                let index = Arc::new(discover_index(&memory)?);
                store_cached_index(Arc::clone(&index));
                index
            }
        };
        let normalized = normalize_tag_path(path);
        let tag = index
            .tags
            .iter()
            .find(|tag| normalize_tag_path(&tag.path) == normalized)
            .ok_or_else(|| "tag is not loaded".to_owned())?;
        let descriptor = memory.read(tag.root_descriptor, 12)?;
        let count = u32::from_le_bytes(descriptor[0..4].try_into().unwrap());
        let data = u32::from_le_bytes(descriptor[4..8].try_into().unwrap());
        let definition = u32::from_le_bytes(descriptor[8..12].try_into().unwrap());
        let describe = |encoded: u32| -> Result<String, String> {
            let (segment, byte_offset) = encoded_offset_parts(encoded)?;
            let segment_entry = checked_index(memory.segment_table, segment, 8)?;
            let base = read_u64(&memory, segment_entry)?;
            let resolved = checked_add(base, byte_offset)?;
            let readable = memory
                .read(resolved, 1)
                .map(|bytes| format!("yes ({:02X})", bytes[0]))
                .unwrap_or_else(|error| format!("no ({error})"));
            Ok(format!(
                "encoded=0x{encoded:08X} segment={segment} base=0x{base:X} byte_offset=0x{byte_offset:X} resolved=0x{resolved:X} readable={readable}"
            ))
        };
        Ok(format!(
            "entry=0x{:X} descriptor=0x{:X} count={count}\ndata: {}\ndefinition: {}",
            tag.entry_address,
            tag.root_descriptor,
            describe(data)?,
            describe(definition)?
        ))
    }

    #[cfg(test)]
    pub(super) fn manual_read_only_cache_diagnostic() -> Result<String, String> {
        use std::time::Instant;

        clear_cached_index();
        let cold_started = Instant::now();
        let (memory, _) = attach(false)?;
        let index = discover_index(&memory)?;
        let count = index.tags.len();
        store_cached_index(Arc::new(index));
        let cold = cold_started.elapsed();

        clear_runtime_cache();
        let reopened_started = Instant::now();
        let (memory, _) = attach(false)?;
        let reopened_index = discover_index(&memory)?;
        if reopened_index.tags.len() != count {
            return Err("runtime index changed while testing source reopen".to_owned());
        }
        store_cached_index(Arc::new(reopened_index));
        let reopened = reopened_started.elapsed();

        let warm_started = Instant::now();
        let (memory, _) = attach(false)?;
        cached_index(&memory.identity)
            .ok_or_else(|| "runtime address cache was not reused".to_owned())?;
        let warm = warm_started.elapsed();
        Ok(format!(
            "{count} tags; cold={}ms reopened={}ms warm={}ms",
            cold.as_millis(),
            reopened.as_millis(),
            warm.as_millis()
        ))
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub(super) fn clear_runtime_cache() {}

    pub(super) fn prepare(
        _source: &TagSource,
        _entries: &[TagEntry],
        _entry: &TagEntry,
        _edited_bytes: &[u8],
        _prior: Option<&LastPoke>,
    ) -> Result<PokePlan, String> {
        Err("Runtime poking is only available on Windows".to_owned())
    }

    pub(super) fn execute(_plan: PokePlan) -> Result<(LastPoke, PokeReport), String> {
        Err("Runtime poking is only available on Windows".to_owned())
    }

    pub(super) fn undo(_last: &LastPoke) -> Result<PokeReport, String> {
        Err("Runtime poking is only available on Windows".to_owned())
    }
}

impl Baboon {
    pub(super) fn reset_runtime_poke_source_state(&mut self) {
        platform::clear_runtime_cache();
        self.dialogs.close::<PokeDialog>();
    }

    fn current_poke_request(&self) -> Result<PokeRequest, String> {
        if !cfg!(windows) {
            return Err("Runtime poking is only available on Windows".to_owned());
        }
        let key = self.model.kits[self.model.active]
            .selected_key
            .clone()
            .ok_or_else(|| "No tag selected".to_owned())?;
        let entry = self
            .model.entry_for_key(&key)
            .cloned()
            .ok_or_else(|| "Selected tag is no longer in the source".to_owned())?;
        if !matches!(entry.location, TagEntryLocation::Container { .. }) {
            return Err(match entry.location {
                TagEntryLocation::NewContainer { .. } => {
                    "New tags cannot be poked; export them as a mod".to_owned()
                }
                _ => "Poke Current Tag is only for Campaign Evolved container tags".to_owned(),
            });
        }
        let source_data = self.model.kits[self.model.active]
            .source
            .as_ref()
            .ok_or_else(|| "No source loaded".to_owned())?;
        let document = self.model.kits[self.model.active]
            .parsed_tags
            .get(&key)
            .ok_or_else(|| "Load the selected tag before poking".to_owned())?;
        let edited_bytes = document
            .tag
            .write_to_bytes()
            .map_err(|error| format!("Could not snapshot edited tag: {error}"))?;
        Ok(PokeRequest {
            kit: self.model.active_kit_id(),
            key,
            source: source_data.source.clone(),
            entries: source_data.full_entry_set().to_vec(),
            prior: self.poke.record_for(&entry.display_path, entry.group_tag).cloned(),
            entry,
            edited_bytes,
        })
    }

    /// The single entry point for File → Poke Current Tag and Ctrl+P. Whether
    /// the preflight plan is shown for confirmation first is the user's
    /// `confirm_runtime_poke` preference, not a property of how it was invoked.
    pub(super) fn begin_poke_current_tag(&mut self, ctx: &egui::Context) {
        if !self.model.prefs.confirm_runtime_poke {
            self.begin_poke_current_tag_direct(ctx);
            return;
        }
        // A write in flight belongs to the open dialog; replacing that dialog
        // would orphan the write's answer, or let it close the new dialog.
        let writing = self
            .dialogs
            .get::<PokeDialog>()
            .is_some_and(|dialog| matches!(dialog.state, PokeDialogState::Writing));
        if self.poke.poke_direct_running || self.poke.poke_undo_running || writing {
            self.model.status = "A runtime poke or undo is already in progress".to_owned();
            return;
        }
        let request = match self.current_poke_request() {
            Ok(request) => request,
            Err(error) => {
                self.model.status = error;
                return;
            }
        };
        let PokeRequest {
            kit,
            key,
            source,
            entries,
            entry,
            edited_bytes,
            prior,
        } = request;
        let tx = self.tx.clone();
        self.model.status = "Preparing runtime poke…".to_owned();
        let preflight = next_poke_preflight();
        self.dialogs.open(PokeDialog {
            kit,
            key: key.clone(),
            state: PokeDialogState::Scanning,
            dont_ask: false,
            preflight,
        });
        // Every poke job goes through `spawn_worker`, so one that panics still
        // answers and its dialog or running flag settles.
        let panic_key = key.clone();
        spawn_worker(
            &tx,
            ctx,
            move || WorkerMessage::PokePreflightFinished {
                kit,
                key,
                preflight,
                result: platform::prepare(&source, &entries, &entry, &edited_bytes, prior.as_ref()),
            },
            move |error| WorkerMessage::PokePreflightFinished {
                kit,
                key: panic_key,
                preflight,
                result: Err(error),
            },
        );
    }

    pub(super) fn begin_poke_current_tag_direct(&mut self, ctx: &egui::Context) {
        if self.poke.poke_direct_running
            || self.poke.poke_undo_running
            || self.dialogs.get::<PokeDialog>().is_some()
        {
            self.model.status = "A runtime poke or undo is already in progress".to_owned();
            return;
        }
        let request = match self.current_poke_request() {
            Ok(request) => request,
            Err(error) => {
                self.model.status = format!("Poke failed: {error}");
                return;
            }
        };
        let PokeRequest {
            kit,
            key,
            source,
            entries,
            entry,
            edited_bytes,
            prior,
        } = request;
        self.poke.poke_direct_running = true;
        self.model.status = "Poking current tag…".to_owned();
        let panic_key = key.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let result = platform::prepare(&source, &entries, &entry, &edited_bytes, prior.as_ref())
                    .and_then(|plan| {
                        if plan.patches.is_empty() {
                            Ok(None)
                        } else {
                            platform::execute(plan).map(Some)
                        }
                    });
                WorkerMessage::PokeDirectFinished { kit, key, result }
            },
            move |error| WorkerMessage::PokeDirectFinished {
                kit,
                key: panic_key,
                result: Err(error),
            },
        );
    }

    fn confirm_poke(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialogs.get_mut::<PokeDialog>() else {
            return;
        };
        let PokeDialogState::Ready(plan) = &dialog.state else {
            return;
        };
        let plan = plan.clone();
        let kit = dialog.kit;
        let key = dialog.key.clone();
        dialog.state = PokeDialogState::Writing;
        self.model.status = "Poking current tag…".to_owned();
        let panic_key = key.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::PokeWriteFinished {
                kit,
                key,
                result: platform::execute(*plan),
            },
            move |error| WorkerMessage::PokeWriteFinished {
                kit,
                key: panic_key,
                result: Err(error),
            },
        );
    }

    pub(super) fn begin_undo_last_poke(&mut self, ctx: &egui::Context) {
        if self.poke.poke_undo_running
            || self.poke.poke_direct_running
            || self.dialogs.get::<PokeDialog>().is_some()
        {
            self.model.status = "A runtime poke or undo is already in progress".to_owned();
            return;
        }
        let Some(last) = self.poke.last_poke.take() else {
            self.model.status = "There is no runtime poke to undo".to_owned();
            return;
        };
        // The next Undo Last Poke takes the poke before this one, on another
        // tag, which is still in the game.
        self.poke.last_poke = self.poke.earlier_pokes.pop();
        self.poke.poke_undo_running = true;
        // Kept for a panic: the record was taken to run the undo, and an undo
        // that panicked used to lose it, leaving the game patched with no way
        // back. Its writes restore the original bytes, so offering it again
        // is safe.
        let record = last.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::PokeUndoFinished {
                result: platform::undo(&last),
                unapplied: None,
            },
            move |error| WorkerMessage::PokeUndoFinished {
                result: Err(error),
                unapplied: Some(record),
            },
        );
    }

    pub(super) fn handle_poke_preflight(
        &mut self,
        kit: KitId,
        key: &str,
        preflight: u64,
        result: Result<PokePlan, String>,
    ) {
        let Some(dialog) = self.dialogs.get::<PokeDialog>() else {
            return;
        };
        // Only the preflight this dialog started, and only while it still
        // waits: a late answer must not turn a Writing dialog back to Ready.
        if dialog.kit != kit
            || dialog.key != key
            || dialog.preflight != preflight
            || !matches!(dialog.state, PokeDialogState::Scanning)
        {
            return;
        }
        // Mirror the outcome to the status line as well as the dialog, so the
        // two poke paths report the same way and the result survives the
        // dialog being dismissed.
        let (state, status) = match result {
            Ok(plan) => {
                let status = if plan.patches.is_empty() {
                    "Runtime poke preflight: no changed fields".to_owned()
                } else {
                    format!(
                        "Runtime poke ready: {} field change(s), {} byte(s)",
                        plan.patches.len(),
                        plan.byte_count()
                    )
                };
                (PokeDialogState::Ready(Box::new(plan)), status)
            }
            Err(error) => {
                let status = format!("Poke failed: {error}");
                (PokeDialogState::Error(error), status)
            }
        };
        if let Some(dialog) = self.dialogs.get_mut::<PokeDialog>() {
            dialog.state = state;
        }
        self.model.status = status;
    }

    pub(super) fn handle_poke_write(
        &mut self,
        kit: KitId,
        key: &str,
        result: Result<(LastPoke, PokeReport), String>,
    ) {
        // Which dialog this answer belongs to decides what *window* state it may
        // touch. It does not decide whether the poke happened: the write lands in
        // the game before the answer comes back, so a dialog the user closed, or a
        // tag they moved away from, cannot undo it. Dropping the result there left
        // the process patched with no undo record and nothing saying so.
        let this_dialog = self
            .dialogs
            .get::<PokeDialog>()
            .is_some_and(|dialog| dialog.kit == kit && dialog.key == key);
        match result {
            Ok((last, report)) => {
                self.poke.record(last);
                self.model.status = report.status();
                if this_dialog {
                    self.dialogs.close::<PokeDialog>();
                }
            }
            Err(error) => {
                self.model.status = format!("Poke failed: {error}");
                if this_dialog
                    && let Some(dialog) = self.dialogs.get_mut::<PokeDialog>()
                {
                    dialog.state = PokeDialogState::Error(error);
                }
            }
        }
    }

    pub(super) fn handle_poke_direct(
        &mut self,
        kit: KitId,
        key: &str,
        result: Result<Option<(LastPoke, PokeReport)>, String>,
    ) {
        self.poke.poke_direct_running = false;
        // There used to be a check here that the kit still held `key`, with an
        // early `return` under it: close the tab while the worker is writing and the
        // answer was dropped. The poke had already reached the game, so that left it
        // patched with no undo record and no word about either.
        let shown_in_dialog = self
            .dialogs
            .get::<PokeDialog>()
            .is_some_and(|dialog| dialog.kit == kit && dialog.key == key);
        match result {
            Ok(Some((last, report))) => {
                let target = last.plan.tag_path.clone();
                self.poke.record(last);
                // The dialog is where the target normally appears. With it gone the
                // status line has to name the tag the poke landed on, or "poked" is
                // not enough to know what to undo.
                let status = report.status();
                self.model.status = if shown_in_dialog {
                    status
                } else {
                    format!("{status} — {target}")
                };
            }
            Ok(None) => {
                self.model.status = "Poke complete: no changed fields".to_owned();
            }
            Err(error) => {
                self.model.status = format!("Poke failed: {error}");
            }
        }
    }

    pub(super) fn handle_poke_undo(
        &mut self,
        result: Result<PokeReport, String>,
        unapplied: Option<LastPoke>,
    ) {
        self.poke.poke_undo_running = false;
        match result {
            Ok(report) => self.model.status = report.status(),
            Err(error) => {
                self.model.status = format!("Undo Last Poke failed: {error}");
                // A failed undo is intentionally not offered again. Its
                // process-bound state may now be only partially applicable.
                // An undo that crashed is the exception: its record comes back
                // so the game is not left patched with no way to undo it.
                // No poke can land while an undo runs, so the newest record
                // now is the earlier one this undo uncovered; the crashed one
                // goes back on top of it.
                if let Some(record) = unapplied {
                    self.poke.record(record);
                    self.model.status.push_str("; it can be tried again");
                }
            }
        }
    }
}

/// The poke window, while a poke is being planned, confirmed or written.
impl Dialog for PokeDialog {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let mut dont_ask = self.dont_ask;
        let dialog = &*self;
        let ctx = cx.egui;
        // A poke that never ran reports as cancelled; an error already put its
        // own message on the status line, so closing that must not erase it.
        let cancellable = matches!(
            dialog.state,
            PokeDialogState::Scanning | PokeDialogState::Ready(_)
        );
        let mut open = true;
        let mut confirm = false;
        let mut close = false;
        egui::Window::new("Poke Current Tag")
            .id(egui::Id::unique("poke_current_tag"))
            .constrain_to(window_work_area(ctx))
            .collapsible(false)
            .resizable(true)
            .default_width(window_width(ctx, 620.0))
            .title_bar(false)
            .show(ctx, |ui| {
                crate::app::search::draw_icon_window_header(ui, "Poke Current Tag", ButtonIcon::Poke, &mut open);
                ui.add_space(8.0);
                match &dialog.state {
                PokeDialogState::Scanning => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            "Resolving the live tag, validating the game build, and building a read-only plan…",
                        );
                    });
                }
                PokeDialogState::Writing => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Writing and verifying runtime memory…");
                    });
                }
                PokeDialogState::Error(error) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    ui.add_space(8.0);
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                }
                PokeDialogState::Ready(plan) => {
                    ui.label(format!(
                        "Process: {} (PID {})",
                        PROCESS_NAME, plan.identity.process_id
                    ));
                    ui.label(format!("Build: {}", plan.profile.label));
                    ui.label(format!(
                        "Live tag: {}.{}",
                        plan.tag_path,
                        format_group_tag(plan.group_tag)
                    ));
                    ui.label(format!(
                        "{} supported field change(s), {} byte(s)",
                        plan.patches.len(),
                        plan.byte_count()
                    ));
                    ui.separator();
                    if plan.patches.is_empty() {
                        // Said of the tag, not of the game: with no record of an
                        // earlier poke, a value poked before and reverted here is
                        // not seen.
                        ui.label("No supported field differs from the shipped tag.");
                    } else {
                        // Only the visible rows are formatted: a plan can
                        // hold hundreds of patches and this draws every frame.
                        // Rows are truncated so each stays one line high.
                        let row_height = ui.text_style_height(&egui::TextStyle::Body);
                        ScrollArea::vertical().max_height(300.0).show_rows(
                            ui,
                            row_height,
                            plan.patches.len(),
                            |ui, rows| {
                                for patch in plan.patches.get(rows).unwrap_or_default() {
                                    ui.add(
                                        egui::Label::new(format!(
                                            "{} — {} byte(s) at 0x{:X}",
                                            patch.field_path,
                                            patch.edited.len(),
                                            patch.address
                                        ))
                                        .truncate(),
                                    );
                                }
                            },
                        );
                    }
                    ui.separator();
                    ui.baboon_checkbox(&mut dont_ask, "Don't ask again (changeable in Settings)");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!plan.patches.is_empty(), egui::Button::new("Poke"))
                            .clicked()
                        {
                            confirm = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
            }
            });
        self.dont_ask = dont_ask;
        if !open || close {
            if cancellable {
                cx.set_status("Runtime poke cancelled");
            }
            return false;
        }
        // Left open for the poke, which reports into it.
        if confirm {
            cx.send(PokeCommand::Confirm {
                stop_asking: dont_ask,
            });
        }
        true
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::document::apply::{add_block_element, apply_field_edit};
    use std::cell::{Cell, RefCell};

    struct MockMemory {
        bytes: RefCell<Vec<u8>>,
        fail_write: Cell<Option<usize>>,
        writes: Cell<usize>,
        writable: Cell<bool>,
    }

    impl MockMemory {
        fn new(bytes: Vec<u8>) -> Self {
            Self {
                bytes: RefCell::new(bytes),
                fail_write: Cell::new(None),
                writes: Cell::new(0),
                writable: Cell::new(true),
            }
        }

        fn fail_once_at(&self, write: usize) {
            self.fail_write.set(Some(write));
            self.writes.set(0);
        }

        fn snapshot(&self) -> Vec<u8> {
            self.bytes.borrow().clone()
        }
    }

    impl RuntimeMemory for MockMemory {
        fn read(&self, address: u64, length: usize) -> Result<Vec<u8>, String> {
            let start = usize::try_from(address).map_err(|_| "bad mock address".to_owned())?;
            self.bytes
                .borrow()
                .get(start..start.saturating_add(length))
                .map(<[u8]>::to_vec)
                .ok_or_else(|| "bad mock read".to_owned())
        }

        fn is_writable(&self, _address: u64, _length: usize) -> Result<bool, String> {
            Ok(self.writable.get())
        }

        fn resolve_offset(&self, encoded: u32) -> Result<u64, String> {
            let (_, byte_offset) = encoded_offset_parts(encoded)?;
            Ok(byte_offset)
        }
    }

    impl RuntimeWriteMemory for MockMemory {
        fn write(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
            let attempt = self.writes.get();
            self.writes.set(attempt + 1);
            if self.fail_write.get() == Some(attempt) {
                self.fail_write.set(None);
                return Err("injected write failure".to_owned());
            }
            let start = usize::try_from(address).map_err(|_| "bad mock address".to_owned())?;
            let end = start
                .checked_add(bytes.len())
                .ok_or_else(|| "bad mock write".to_owned())?;
            let mut memory = self.bytes.borrow_mut();
            let destination = memory
                .get_mut(start..end)
                .ok_or_else(|| "bad mock write".to_owned())?;
            destination.copy_from_slice(bytes);
            Ok(())
        }
    }

    fn transaction_patches() -> Vec<PokePatch> {
        vec![
            PokePatch {
                address: 0,
                expected: vec![1, 1],
                edited: vec![9, 9],
                field_path: "a".to_owned(),
            },
            PokePatch {
                address: 4,
                expected: vec![2, 2],
                edited: vec![8, 8],
                field_path: "b".to_owned(),
            },
            PokePatch {
                address: 8,
                expected: vec![3, 3],
                edited: vec![7, 7],
                field_path: "c".to_owned(),
            },
        ]
    }

    fn last_poke_for_test(patch: PokePatch, original: Vec<u8>) -> LastPoke {
        LastPoke {
            plan: PokePlan {
                profile: CU2_PROFILE,
                identity: RuntimeIdentity {
                    process_id: 1,
                    creation_time: 2,
                    module_base: 3,
                    tag_table: 4,
                },
                tag_path: "objects/test".to_owned(),
                group_tag: u32::from_be_bytes(*b"test"),
                tag_handle: 5,
                tag_entry_address: 6,
                tag_name_pointer: 7,
                root_address: 8,
                patches: vec![patch],
                chain_originals: vec![None],
                reference_targets: Vec::new(),
                string_id_registry: None,
            },
            originals: vec![original],
        }
    }

    /// The profile table is searched by tag-module hash and the first match wins,
    /// so a duplicate hash would silently shadow a profile, and a hash written in
    /// the wrong case or length would never match at all — either way the profile
    /// is dead code that looks alive.
    #[test]
    fn profile_table_hashes_are_unique_and_comparable() {
        let mut seen = Vec::new();
        for profile in PROFILES {
            assert_eq!(
                profile.dll_sha256.len(),
                64,
                "{} has a malformed tag-module hash",
                profile.label
            );
            assert!(
                profile
                    .dll_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'A'..=b'F').contains(&byte)),
                "{} must spell its tag-module hash in uppercase hex to match `format!(\"{{:X}}\")`",
                profile.label
            );
            assert!(
                !seen.contains(&profile.dll_sha256),
                "{} repeats a tag-module hash already claimed by an earlier profile",
                profile.label
            );
            seen.push(profile.dll_sha256);
        }
    }

    #[test]
    fn checked_rva_math_rejects_overflow() {
        assert_eq!(
            checked_add(0x1_8000_0000, 0x0182_e1e8).unwrap(),
            0x1_8182_e1e8
        );
        assert!(checked_add(u64::MAX, 1).is_err());
        assert!(checked_index(u64::MAX - 3, 1, 8).is_err());
    }

    #[test]
    fn runtime_name_pool_is_bounded_and_parsed_from_one_snapshot() {
        assert_eq!(runtime_name_pool_bounds(&[], u64::MAX).unwrap(), None);
        assert_eq!(
            runtime_name_pool_bounds(&[0x1234, 0x5678], u64::MAX).unwrap(),
            Some((0x1000, 0x6000))
        );
        assert_eq!(
            runtime_name_pool_bounds(
                &[0x1000, 0x1000 + MAX_RUNTIME_NAME_POOL_SPAN as u64],
                u64::MAX
            )
            .unwrap(),
            None
        );
        assert!(runtime_name_pool_bounds(&[u64::MAX], u64::MAX).is_err());

        let mut pool = vec![0u8; 32];
        pool[4..15].copy_from_slice(b"objects/foo");
        assert_eq!(
            runtime_name_from_pool(0x1000, &pool, 0x1004).unwrap(),
            "objects/foo"
        );
        assert!(runtime_name_from_pool(0x1000, &pool, 0x0fff).is_err());
    }

    #[test]
    fn the_discovery_probe_does_not_count_zeroed_scalars_as_agreement() {
        // Impulse duration and rotation stay zero; only pushback is set.
        let mut shipped =
            TagFile::new(test_definition_path("haloreach_mcc/camera_shake.json")).unwrap();
        apply_field_edit(&mut shipped, "camera impulse/pushback", "1.5").unwrap();
        let mut compared = 0usize;
        let zeroed = MockMemory::new(vec![0u8; 0x1000]);
        assert!(probe_inline_scalars(&zeroed, shipped.root(), 0x100, "", &mut compared).is_err());

        let raw = shipped.root().raw();
        let mut bytes = vec![0u8; 0x1000];
        bytes[0x100..0x100 + raw.len()].copy_from_slice(raw);
        let live = MockMemory::new(bytes);
        let mut compared = 0usize;
        probe_inline_scalars(&live, shipped.root(), 0x100, "", &mut compared).unwrap();
        assert_eq!(compared, 1);
    }

    #[test]
    fn field_spans_run_to_the_next_offset_or_the_struct_end() {
        let shipped =
            TagFile::new(test_definition_path("haloreach_mcc/camera_shake.json")).unwrap();
        let root = shipped.root();
        let spans = field_spans(root).unwrap();
        assert_eq!(spans.len(), root.fields_all().count());
        for ((offset, length), field) in spans.iter().zip(root.fields_all()) {
            assert_eq!(*offset, field.definition().offset() as usize);
            assert!(offset + length <= root.size());
        }
        // Explanations take no room, so the impulse struct starts at zero and
        // runs to the shake struct.
        let impulse = root
            .fields_all()
            .position(|field| field.field_type() == TagFieldType::Struct)
            .unwrap();
        assert_eq!(spans[impulse], (0, 40));
    }

    #[test]
    fn the_name_pool_stops_at_the_end_of_the_region_holding_the_last_name() {
        // The last name sits at 0x5678 in a region that ends at 0x6000; the
        // name allowance would otherwise carry the read on to 0x7000.
        assert_eq!(
            runtime_name_pool_bounds(&[0x1234, 0x5678], 0x6000).unwrap(),
            Some((0x1000, 0x5000))
        );
    }

    #[test]
    fn stale_entries_and_tags_missing_from_the_cached_index_refresh_it() {
        assert!(should_refresh_runtime_index(RUNTIME_CACHE_STALE));
        assert!(should_refresh_runtime_index(
            "runtime address cache is stale: unreadable"
        ));
        assert!(should_refresh_runtime_index("tag is not loaded"));
        // A referenced tag loaded after the index was built is only missing
        // from the cached index, so it gets one rediscovery as well.
        assert!(should_refresh_runtime_index(
            "referenced tag is not loaded at barrels/projectile: objects\\a"
        ));
        assert!(!should_refresh_runtime_index(
            "live value conflicts with the shipped tag at barrels/projectile"
        ));
    }

    #[test]
    fn encoded_offset_uses_top_nibble_and_word_units() {
        struct Memory;
        impl RuntimeMemory for Memory {
            fn read(&self, _address: u64, _length: usize) -> Result<Vec<u8>, String> {
                unreachable!()
            }
            fn is_writable(&self, _address: u64, _length: usize) -> Result<bool, String> {
                Ok(true)
            }
            fn resolve_offset(&self, encoded: u32) -> Result<u64, String> {
                let bases = [0x1000u64, 0x8000];
                let (segment, byte_offset) = encoded_offset_parts(encoded)?;
                checked_add(bases[segment], byte_offset)
            }
        }
        assert_eq!(Memory.resolve_offset(0x0000_0003).unwrap(), 0x100c);
        assert_eq!(Memory.resolve_offset(0x1000_0003).unwrap(), 0x4000_800c);
        assert_eq!(
            encoded_offset_parts(0xa123_4567).unwrap(),
            (10, 0x2_848d_159c)
        );
        assert_eq!(
            encoded_offset_parts(0xebd8_5054).unwrap(),
            (14, 0x3_af61_4150)
        );
        assert_eq!(
            checked_add(0x7ffb_4000_0000, 0x3_af61_4150).unwrap(),
            0x7ffe_ef61_4150
        );
        assert!(encoded_offset_parts(u32::MAX).is_err());
    }

    #[test]
    fn path_normalization_matches_runtime_and_browser_forms() {
        assert_eq!(
            normalize_tag_path(r"\Game\Tags\Objects\Weapons\Pistol.weapon"),
            r"objects\weapons\pistol"
        );
        assert_eq!(
            normalize_tag_path("/Meteorite/Content/Tags/levels/a/scenario.scenario"),
            r"levels\a\scenario"
        );
        assert_eq!(normalize_tag_path(r"objects\a\biped"), r"objects\a\biped");
    }

    #[test]
    fn lookup_requires_path_and_group() {
        let index = RuntimeTagIndex::new(
            RuntimeIdentity {
                process_id: 1,
                creation_time: 2,
                module_base: 3,
                tag_table: 4,
            },
            vec![
                RuntimeTag {
                    path: "objects/a".to_owned(),
                    group_tag: 10,
                    handle: 1,
                    entry_address: 100,
                    name_pointer: 1_000,
                    root_descriptor: 124,
                },
                RuntimeTag {
                    path: "objects/a".to_owned(),
                    group_tag: 11,
                    handle: 2,
                    entry_address: 200,
                    name_pointer: 2_000,
                    root_descriptor: 224,
                },
            ],
        );
        assert_eq!(index.find("objects/a.weapon", 10).unwrap().handle, 1);
        assert_eq!(index.find("objects/a.weapon", 11).unwrap().handle, 2);
        assert!(index.find("objects/a.weapon", 12).is_err());
    }

    const REFERENCE_DEFINITION: u64 = 0x40;
    const REFERENCE_ROOT: u64 = 0x100;
    const REFERENCE_EFFECT: u64 = 0x200;
    const REFERENCE_SOUNDS: u64 = 0x400;
    const REFERENCE_SOUND_STRIDE: u64 = 44;
    const REFERENCE_PATHS: [&str; 2] = [
        "effects[0]/sounds[0]/tag (effect or sound)",
        "effects[0]/sounds[1]/tag (effect or sound)",
    ];

    fn group(fourcc: [u8; 4]) -> u32 {
        u32::from_be_bytes(fourcc)
    }

    /// Three loaded tags (two effects, one sound) and their live entries.
    fn reference_tags() -> Vec<RuntimeTag> {
        vec![
            RuntimeTag {
                path: "effects\\a".to_owned(),
                group_tag: group(*b"effe"),
                handle: 0x1111_0001,
                entry_address: 0x800,
                name_pointer: 0x9000,
                root_descriptor: 0x800 + TAG_ENTRY_ROOT_OFFSET,
            },
            RuntimeTag {
                path: "sound\\b".to_owned(),
                group_tag: group(*b"snd!"),
                handle: 0x2222_0002,
                entry_address: 0x840,
                name_pointer: 0x9100,
                root_descriptor: 0x840 + TAG_ENTRY_ROOT_OFFSET,
            },
            RuntimeTag {
                path: "effects\\c".to_owned(),
                group_tag: group(*b"effe"),
                handle: 0x3333_0003,
                entry_address: 0x880,
                name_pointer: 0x9200,
                root_descriptor: 0x880 + TAG_ENTRY_ROOT_OFFSET,
            },
        ]
    }

    fn put_u32(bytes: &mut [u8], address: u64, value: u32) {
        let start = address as usize;
        bytes[start..start + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// Live memory for a material_effects tag with one effect holding two
    /// sounds. `live_references` gives each sound's live group word and index.
    fn reference_memory(live_references: [(u32, u32); 2]) -> MockMemory {
        let mut bytes = vec![0u8; 0x1000];
        put_u32(&mut bytes, REFERENCE_ROOT, 1);
        put_u32(&mut bytes, REFERENCE_ROOT + 4, (REFERENCE_EFFECT / 4) as u32);
        put_u32(&mut bytes, REFERENCE_ROOT + 8, (REFERENCE_DEFINITION / 4) as u32);
        // `old materials` and `effects` stay empty; `sounds` holds two.
        put_u32(&mut bytes, REFERENCE_EFFECT + 12, 2);
        put_u32(&mut bytes, REFERENCE_EFFECT + 16, (REFERENCE_SOUNDS / 4) as u32);
        put_u32(&mut bytes, REFERENCE_EFFECT + 20, (REFERENCE_DEFINITION / 4) as u32);
        for (index, (group_word, handle)) in live_references.into_iter().enumerate() {
            let element = REFERENCE_SOUNDS + REFERENCE_SOUND_STRIDE * index as u64;
            put_u32(&mut bytes, element + TAG_REFERENCE_GROUP_OFFSET, group_word);
            put_u32(&mut bytes, element + TAG_REFERENCE_INDEX_OFFSET, handle);
            // The secondary reference is blank.
            put_u32(&mut bytes, element + 16 + TAG_REFERENCE_INDEX_OFFSET, NULL_TAG_INDEX);
        }
        for tag in reference_tags() {
            let entry = tag.entry_address as usize;
            bytes[entry..entry + 2].copy_from_slice(&((tag.handle >> 16) as u16).to_le_bytes());
            put_u32(&mut bytes, tag.entry_address + TAG_ENTRY_GROUP_OFFSET, tag.group_tag);
            let name = entry + TAG_ENTRY_NAME_OFFSET as usize;
            bytes[name..name + 8].copy_from_slice(&tag.name_pointer.to_le_bytes());
        }
        MockMemory::new(bytes)
    }

    /// A shipped and an edited material_effects tag whose two sound
    /// references name the given tags (`None` is blank).
    fn reference_tag_pair(shipped: [Option<&str>; 2], edited: [Option<&str>; 2]) -> (TagFile, TagFile) {
        let mut baseline =
            TagFile::new(test_definition_path("haloreach_mcc/material_effects.json")).unwrap();
        add_block_element(&mut baseline, "effects").unwrap();
        add_block_element(&mut baseline, "effects[0]/sounds").unwrap();
        add_block_element(&mut baseline, "effects[0]/sounds").unwrap();
        for (path, value) in REFERENCE_PATHS.iter().zip(shipped) {
            if let Some(value) = value {
                apply_field_edit(&mut baseline, path, value).unwrap();
            }
        }
        let bytes = baseline.write_to_bytes().unwrap();
        let mut changed = TagFile::read_from_bytes(&bytes).unwrap();
        for (path, (before, after)) in REFERENCE_PATHS.iter().zip(shipped.into_iter().zip(edited)) {
            if before != after {
                apply_field_edit(&mut changed, path, after.unwrap_or("")).unwrap();
            }
        }
        (baseline, changed)
    }

    fn plan_references(
        memory: &MockMemory,
        baseline: &TagFile,
        edited: &TagFile,
    ) -> Result<Vec<PokePatch>, String> {
        let index = RuntimeTagIndex::new(
            RuntimeIdentity {
                process_id: 1,
                creation_time: 2,
                module_base: 3,
                tag_table: 4,
            },
            reference_tags(),
        );
        // A reference edit must plan without reading the string-id registry,
        // so a registry that cannot be read fails the test.
        let string_ids = || -> Result<Arc<RuntimeStringIdIndex>, String> {
            Err("the string-id registry was read".to_owned())
        };
        let mut planner = Planner {
            memory,
            index: &index,
            string_ids: LazyStringIds::new(&string_ids),
            prior: None,
            patches: Vec::new(),
            surveyed_references: Vec::new(),
            deferred_fills: Vec::new(),
            reference_targets: Vec::new(),
            writes_string_ids: false,
        };
        planner.plan(baseline.root(), edited.root(), REFERENCE_ROOT)?;
        Ok(planner.patches)
    }

    fn patch_at(patches: &[PokePatch], address: u64) -> Option<&PokePatch> {
        patches.iter().find(|patch| patch.address == address)
    }

    #[test]
    fn filling_a_blank_reference_writes_its_index_and_group_once_another_reference_confirms_the_layout() {
        let (baseline, edited) = reference_tag_pair(
            [Some("effects\\a.effect"), None],
            [Some("effects\\a.effect"), Some("sound\\b.sound")],
        );
        let memory = reference_memory([(group(*b"effe"), 0x1111_0001), (0, NULL_TAG_INDEX)]);
        let patches = plan_references(&memory, &baseline, &edited).unwrap();

        let blank = REFERENCE_SOUNDS + REFERENCE_SOUND_STRIDE;
        assert_eq!(patches.len(), 2, "{patches:?}");
        let index = patch_at(&patches, blank + TAG_REFERENCE_INDEX_OFFSET).unwrap();
        assert_eq!(index.expected, NULL_TAG_INDEX.to_le_bytes());
        assert_eq!(index.edited, 0x2222_0002u32.to_le_bytes());
        let group_patch = patch_at(&patches, blank + TAG_REFERENCE_GROUP_OFFSET).unwrap();
        assert_eq!(group_patch.expected, 0u32.to_le_bytes());
        assert_eq!(group_patch.edited, group(*b"snd!").to_le_bytes());
    }

    #[test]
    fn filling_a_blank_reference_is_refused_when_no_other_reference_confirms_the_layout() {
        let (baseline, edited) = reference_tag_pair(
            [Some("effects\\a.effect"), None],
            [Some("effects\\a.effect"), Some("sound\\b.sound")],
        );
        // The populated reference does not hold its target's handle at +0xc,
        // so nothing in the tag vouches for the layout.
        let memory = reference_memory([(group(*b"effe"), 0), (0, NULL_TAG_INDEX)]);
        let error = plan_references(&memory, &baseline, &edited).unwrap_err();
        assert!(error.starts_with(UNCORROBORATED_REFERENCE_LAYOUT), "{error}");
    }

    #[test]
    fn retargeting_a_reference_to_another_group_writes_the_group_as_well_as_the_index() {
        let (baseline, edited) = reference_tag_pair(
            [Some("effects\\a.effect"), None],
            [Some("sound\\b.sound"), None],
        );
        let memory = reference_memory([(group(*b"effe"), 0x1111_0001), (0, NULL_TAG_INDEX)]);
        let patches = plan_references(&memory, &baseline, &edited).unwrap();

        assert_eq!(patches.len(), 2, "{patches:?}");
        let index = patch_at(&patches, REFERENCE_SOUNDS + TAG_REFERENCE_INDEX_OFFSET).unwrap();
        assert_eq!(index.expected, 0x1111_0001u32.to_le_bytes());
        assert_eq!(index.edited, 0x2222_0002u32.to_le_bytes());
        let group_patch = patch_at(&patches, REFERENCE_SOUNDS + TAG_REFERENCE_GROUP_OFFSET).unwrap();
        assert_eq!(group_patch.expected, group(*b"effe").to_le_bytes());
        assert_eq!(group_patch.edited, group(*b"snd!").to_le_bytes());
    }

    #[test]
    fn a_change_of_group_is_refused_when_the_live_group_slot_disagrees_with_the_shipped_tag() {
        let (baseline, edited) = reference_tag_pair(
            [Some("effects\\a.effect"), None],
            [Some("sound\\b.sound"), None],
        );
        let memory = reference_memory([(0, 0x1111_0001), (0, NULL_TAG_INDEX)]);
        let error = plan_references(&memory, &baseline, &edited).unwrap_err();
        assert!(error.contains("change of group cannot be verified"), "{error}");
    }

    #[test]
    fn retargeting_within_a_group_writes_only_the_index_even_when_the_group_slot_disagrees() {
        let (baseline, edited) = reference_tag_pair(
            [Some("effects\\a.effect"), None],
            [Some("effects\\c.effect"), None],
        );
        let memory = reference_memory([(0, 0x1111_0001), (0, NULL_TAG_INDEX)]);
        let patches = plan_references(&memory, &baseline, &edited).unwrap();
        assert_eq!(patches.len(), 1, "{patches:?}");
        assert_eq!(patches[0].address, REFERENCE_SOUNDS + TAG_REFERENCE_INDEX_OFFSET);
        assert_eq!(patches[0].edited, 0x3333_0003u32.to_le_bytes());
    }

    #[test]
    fn cached_tag_address_is_rejected_when_its_entry_identity_changes() {
        let mut bytes = vec![0u8; 128];
        let entry = 32usize;
        bytes[entry..entry + 2].copy_from_slice(&0x1234u16.to_le_bytes());
        bytes[entry + TAG_ENTRY_GROUP_OFFSET as usize..entry + TAG_ENTRY_GROUP_OFFSET as usize + 4]
            .copy_from_slice(&0x7061_6577u32.to_le_bytes());
        bytes[entry + TAG_ENTRY_NAME_OFFSET as usize..entry + TAG_ENTRY_NAME_OFFSET as usize + 8]
            .copy_from_slice(&0x7788u64.to_le_bytes());
        let memory = MockMemory::new(bytes);
        let tag = RuntimeTag {
            path: "objects/a".to_owned(),
            group_tag: 0x7061_6577,
            handle: 0x1234_0007,
            entry_address: entry as u64,
            name_pointer: 0x7788,
            root_descriptor: (entry as u64) + TAG_ENTRY_ROOT_OFFSET,
        };
        validate_runtime_tag_entry(&memory, &tag).unwrap();

        memory.bytes.borrow_mut()[entry + TAG_ENTRY_GROUP_OFFSET as usize] ^= 1;
        assert_eq!(
            validate_runtime_tag_entry(&memory, &tag).unwrap_err(),
            RUNTIME_CACHE_STALE
        );
    }

    #[test]
    fn reference_only_edit_inside_a_block_is_not_structural() {
        let mut baseline =
            TagFile::new(test_definition_path("haloreach_mcc/material_effects.json")).unwrap();
        add_block_element(&mut baseline, "effects").unwrap();
        add_block_element(&mut baseline, "effects[0]/effects").unwrap();
        apply_field_edit(
            &mut baseline,
            "effects[0]/effects[0]/tag (effect or sound)",
            "effects\\weapons\\first.effect",
        )
        .unwrap();

        let bytes = baseline.write_to_bytes().unwrap();
        let mut edited = TagFile::read_from_bytes(&bytes).unwrap();
        apply_field_edit(
            &mut edited,
            "effects[0]/effects[0]/tag (effect or sound)",
            "effects\\weapons\\second.effect",
        )
        .unwrap();

        validate_poke_structure(baseline.root(), edited.root(), "").unwrap();
    }

    #[test]
    fn changed_block_count_is_structural() {
        let baseline =
            TagFile::new(test_definition_path("haloreach_mcc/material_effects.json")).unwrap();
        let bytes = baseline.write_to_bytes().unwrap();
        let mut edited = TagFile::read_from_bytes(&bytes).unwrap();
        add_block_element(&mut edited, "effects").unwrap();

        let error = validate_poke_structure(baseline.root(), edited.root(), "").unwrap_err();
        assert!(error.contains("structural edit cannot be poked"), "{error}");
    }

    #[test]
    fn reorder_classifier_does_not_treat_content_edits_as_reorders() {
        assert!(!unique_permutation_reordered(&[1, 2], &[1, 3]));
        assert!(unique_permutation_reordered(&[1, 2], &[2, 1]));
        assert!(!unique_permutation_reordered(&[1, 1], &[1, 1]));
        assert!(!unique_permutation_reordered(&[1, 1], &[1, 2]));
    }

    #[test]
    fn preflight_conflict_blocks_all_writes() {
        let memory = MockMemory::new(vec![1, 1, 0, 0, 5, 5, 0, 0, 3, 3]);
        let result = apply_transaction(&memory, &transaction_patches());
        assert!(result.unwrap_err().contains("live value conflict"));
        assert_eq!(memory.writes.get(), 0);
        assert_eq!(memory.snapshot(), vec![1, 1, 0, 0, 5, 5, 0, 0, 3, 3]);
    }

    #[test]
    fn trusted_previous_poke_can_be_replaced_or_reverted() {
        let prior_patch = PokePatch {
            address: 0,
            expected: vec![1],
            edited: vec![2],
            field_path: "projectile".to_owned(),
        };
        let prior = last_poke_for_test(prior_patch, vec![1]);

        let memory = MockMemory::new(vec![2]);
        let mut replacement = Vec::new();
        append_patch(
            &memory,
            &mut replacement,
            Some(&prior),
            0,
            &[1],
            &[3],
            "projectile",
        )
        .unwrap();
        assert_eq!(replacement[0].expected, vec![2]);
        assert_eq!(replacement[0].edited, vec![3]);

        let mut revert = Vec::new();
        append_patch(
            &memory,
            &mut revert,
            Some(&prior),
            0,
            &[1],
            &[1],
            "projectile",
        )
        .unwrap();
        assert_eq!(revert[0].expected, vec![2]);
        assert_eq!(revert[0].edited, vec![1]);
    }

    #[test]
    fn string_id_patch_uses_verified_runtime_values() {
        let memory = MockMemory::new(0x0000_17d2u32.to_le_bytes().to_vec());
        let string_ids = RuntimeStringIdIndex {
            by_name: HashMap::from([
                (b"warthog_d".to_vec(), 0x0000_17d2),
                (b"fork_d".to_vec(), 0x0000_1677),
            ]),
            registry: None,
        };
        let mut patches = Vec::new();
        append_string_id_patch(
            &memory,
            &mut patches,
            None,
            &string_ids,
            0,
            "warthog_d",
            "fork_d",
            "unit/seats[0]/label",
        )
        .unwrap();

        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].expected, 0x0000_17d2u32.to_le_bytes());
        assert_eq!(patches[0].edited, 0x0000_1677u32.to_le_bytes());
    }

    #[test]
    fn string_id_patch_rejects_unloaded_or_conflicting_values() {
        let string_ids = RuntimeStringIdIndex {
            by_name: HashMap::from([(b"warthog_d".to_vec(), 0x0000_17d2)]),
            registry: None,
        };
        let memory = MockMemory::new(0x0000_17d2u32.to_le_bytes().to_vec());
        let missing = append_string_id_patch(
            &memory,
            &mut Vec::new(),
            None,
            &string_ids,
            0,
            "warthog_d",
            "not_loaded",
            "label",
        )
        .unwrap_err();
        assert!(missing.contains("is not registered"), "{missing}");

        let string_ids = RuntimeStringIdIndex {
            by_name: HashMap::from([
                (b"warthog_d".to_vec(), 0x0000_17d2),
                (b"fork_d".to_vec(), 0x0000_1677),
            ]),
            registry: None,
        };
        let memory = MockMemory::new(0x0000_2222u32.to_le_bytes().to_vec());
        let conflict = append_string_id_patch(
            &memory,
            &mut Vec::new(),
            None,
            &string_ids,
            0,
            "warthog_d",
            "fork_d",
            "label",
        )
        .unwrap_err();
        assert!(conflict.contains("live value conflicts"), "{conflict}");
    }

    #[test]
    fn string_id_names_use_engine_normalization_and_none_encoding() {
        let string_ids = RuntimeStringIdIndex {
            by_name: HashMap::from([(b"fork_d".to_vec(), 0x0000_1677)]),
            registry: None,
        };
        assert_eq!(string_ids.resolve("FORK-D").unwrap(), 0x0000_1677);
        assert_eq!(string_ids.resolve("fork d").unwrap(), 0x0000_1677);
        assert_eq!(string_ids.resolve("").unwrap(), u32::MAX);
        assert!(string_ids.resolve(&"x".repeat(128)).is_err());
    }

    #[test]
    fn an_empty_string_id_resolves_to_the_id_the_game_registered_for_it() {
        let string_ids = RuntimeStringIdIndex {
            by_name: HashMap::from([(Vec::new(), 0), (b"fork_d".to_vec(), 0x0000_1677)]),
            registry: None,
        };
        assert_eq!(string_ids.resolve("").unwrap(), 0);
    }

    #[test]
    fn engine_string_id_hashtable_parser_walks_nodes_and_rejects_corrupt_chains() {
        let table_address = 0x0000_0001_0000_0000u64;
        let buckets_size = STRING_ID_BUCKET_COUNT * 8;
        let nodes_start = STRING_ID_TABLE_HEADER_SIZE + buckets_size;
        let allocation_size = nodes_start + STRING_ID_MAX_ENTRIES * STRING_ID_NODE_SIZE;
        let mut table = vec![0u8; allocation_size];
        table[0..4].copy_from_slice(&(STRING_ID_BUCKET_COUNT as u32).to_le_bytes());
        table[4..8].copy_from_slice(&(STRING_ID_MAX_ENTRIES as u32).to_le_bytes());
        table[8..16].copy_from_slice(&(STRING_ID_VALUE_SIZE as u64).to_le_bytes());

        let node_address = table_address + nodes_start as u64;
        table[STRING_ID_TABLE_HEADER_SIZE..STRING_ID_TABLE_HEADER_SIZE + 8]
            .copy_from_slice(&node_address.to_le_bytes());
        table[nodes_start..nodes_start + 8].copy_from_slice(&0x0000_1677u64.to_le_bytes());
        table[nodes_start + 0x18..nodes_start + 0x1c].copy_from_slice(&0u32.to_le_bytes());

        let parsed = parse_runtime_string_id_table(table_address, &table, b"fork_d\0", 1).unwrap();
        assert_eq!(parsed.by_name.len(), 1);
        assert_eq!(parsed.resolve("fork_d").unwrap(), 0x0000_1677);

        table[nodes_start + 0x10..nodes_start + 0x18].copy_from_slice(&node_address.to_le_bytes());
        let error = parse_runtime_string_id_table(table_address, &table, b"fork_d\0", 1).unwrap_err();
        assert!(error.contains("corrupt chain"), "{error}");
    }

    #[test]
    fn previous_poke_does_not_allow_an_unrelated_live_value() {
        let prior = last_poke_for_test(
            PokePatch {
                address: 0,
                expected: vec![1],
                edited: vec![2],
                field_path: "projectile".to_owned(),
            },
            vec![1],
        );
        let memory = MockMemory::new(vec![4]);
        let error = append_patch(
            &memory,
            &mut Vec::new(),
            Some(&prior),
            0,
            &[1],
            &[3],
            "projectile",
        )
        .unwrap_err();
        assert!(error.contains("conflicts with the shipped tag"), "{error}");
    }

    #[test]
    fn already_edited_values_are_idempotent_and_undo_is_safe() {
        let memory = MockMemory::new(vec![1, 1, 0, 0, 8, 8, 0, 0, 3, 3]);
        let patches = transaction_patches();
        let (originals, report) = apply_transaction(&memory, &patches).unwrap();
        assert_eq!(report.written_fields, 2);
        assert_eq!(report.skipped_fields, 1);
        assert_eq!(memory.snapshot(), vec![9, 9, 0, 0, 8, 8, 0, 0, 7, 7]);
        let undo = undo_transaction(&memory, &patches, &originals).unwrap();
        assert_eq!(undo.written_fields, 2);
        assert_eq!(memory.snapshot(), vec![1, 1, 0, 0, 8, 8, 0, 0, 3, 3]);
    }

    #[test]
    fn every_forward_write_failure_rolls_back_in_reverse() {
        let original = vec![1, 1, 0, 0, 2, 2, 0, 0, 3, 3];
        for fail_at in 0..3 {
            let memory = MockMemory::new(original.clone());
            memory.fail_once_at(fail_at);
            let error = apply_transaction(&memory, &transaction_patches()).unwrap_err();
            assert!(error.contains("rolled back"), "{error}");
            assert_eq!(memory.snapshot(), original, "failure at write {fail_at}");
        }
    }

    #[test]
    fn undo_failure_reapplies_already_restored_bytes() {
        let original = vec![1, 1, 0, 0, 2, 2, 0, 0, 3, 3];
        let memory = MockMemory::new(original);
        let patches = transaction_patches();
        let (originals, _) = apply_transaction(&memory, &patches).unwrap();
        let edited = memory.snapshot();
        memory.fail_once_at(1);
        let error = undo_transaction(&memory, &patches, &originals).unwrap_err();
        assert!(error.contains("re-applied"), "{error}");
        assert_eq!(memory.snapshot(), edited);
    }

    /// Poke re-checks what the plan's values denote, not only the bytes they
    /// overwrite: a referenced tag whose slot was reused, or a string-id
    /// registry rebuilt since preflight, refuses the write.
    #[test]
    fn a_poke_refuses_when_a_referenced_tag_or_the_string_ids_moved_since_preflight() {
        let group_tag = u32::from_be_bytes(*b"weap");
        let mut entry = vec![0u8; TAG_ENTRY_ROOT_OFFSET as usize];
        entry[0..2].copy_from_slice(&0x1234u16.to_le_bytes());
        entry[4..8].copy_from_slice(&group_tag.to_le_bytes());
        entry[0x10..0x18].copy_from_slice(&0x5000u64.to_le_bytes());
        let memory = MockMemory::new(entry);
        let registry = StringIdRegistry {
            table_address: 1,
            storage_address: 2,
            strings_address: 3,
            count: 4,
            storage_used: 5,
        };
        let mut plan = last_poke_for_test(transaction_patches().remove(0), vec![1, 1]).plan;
        plan.reference_targets = vec![RuntimeTag {
            path: "objects\\weapon".to_owned(),
            group_tag,
            handle: 0x1234_0007,
            entry_address: 0,
            name_pointer: 0x5000,
            root_descriptor: TAG_ENTRY_ROOT_OFFSET,
        }];
        plan.string_id_registry = Some(registry.clone());
        validate_plan_targets(&memory, &plan, Some(&registry)).unwrap();

        // The registry was rebuilt (or cannot be read at all).
        let grown = StringIdRegistry { count: 5, ..registry };
        assert!(validate_plan_targets(&memory, &plan, Some(&grown)).unwrap_err().contains("string ids"));
        assert!(validate_plan_targets(&memory, &plan, None).is_err());

        // The referenced tag's slot was reused under a new salt.
        memory.bytes.borrow_mut()[0..2].copy_from_slice(&0x1235u16.to_le_bytes());
        assert!(
            validate_plan_targets(&memory, &plan, Some(&registry))
                .unwrap_err()
                .contains("referenced tag")
        );

        // A plan that writes no string id does not care about the registry.
        memory.bytes.borrow_mut()[0..2].copy_from_slice(&0x1234u16.to_le_bytes());
        plan.string_id_registry = None;
        validate_plan_targets(&memory, &plan, None).unwrap();
    }

    /// A remote address reaches the memory calls whole, or not at all.
    #[cfg(windows)]
    #[test]
    fn a_remote_address_becomes_a_pointer_only_when_it_fits() {
        let address = 0x7ff6_1234_5678u64;
        match usize::try_from(address) {
            Ok(fits) => assert_eq!(platform::remote_pointer(address).unwrap() as usize, fits),
            Err(_) => assert!(platform::remote_pointer(address).is_err()),
        }
    }

    /// The real process-memory calls, on buffers of this process: a read
    /// and a write land, and a committed read-only page reads but is
    /// reported as not writable (rather than failing) and refuses a write.
    #[cfg(windows)]
    #[test]
    fn process_memory_reads_writes_and_reports_a_read_only_page_as_not_writable() {
        use windows::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READONLY, VirtualAlloc, VirtualFree,
        };

        let memory = platform::current_process_memory().unwrap();
        let mut controlled = [1u8, 2, 3, 4];
        let address = controlled.as_mut_ptr() as usize as u64;
        assert_eq!(memory.read(address, 4).unwrap(), [1, 2, 3, 4]);
        assert_eq!(memory.is_writable(address, 4), Ok(true));
        memory.write(address, &[9, 8, 7, 6]).unwrap();
        assert_eq!(memory.read(address, 4).unwrap(), [9, 8, 7, 6]);
        assert_eq!(std::hint::black_box(controlled), [9, 8, 7, 6]);

        // SAFETY: a fresh page of this process, released below and never
        // dereferenced here.
        let page = unsafe {
            VirtualAlloc(None, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READONLY)
        };
        assert!(!page.is_null());
        let page_address = page as usize as u64;
        let read = memory.read(page_address, 4);
        let writable = memory.is_writable(page_address, 4);
        let write = memory.write(page_address, &[1, 2, 3, 4]);
        // SAFETY: the page allocated above, released once.
        unsafe {
            VirtualFree(page, 0, MEM_RELEASE).unwrap();
        }
        assert_eq!(read, Ok(vec![0; 4]));
        assert_eq!(writable, Ok(false));
        assert!(write.is_err());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the exact supported Campaign Evolved CU2 build with a mission loaded"]
    fn manual_cu2_enumerates_live_tags_without_writing() {
        let count = platform::manual_read_only_discovery().unwrap();
        assert!(count > 0);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the exact supported Campaign Evolved CU2 build with a mission loaded"]
    fn manual_cu2_reports_a_live_root_descriptor_without_writing() {
        for path in [
            "objects/weapons/rifle/assault_rifle/assault_rifle",
            "objects/weapons/support_high/rocket_launcher/projectiles/rocket_launcher_rocket",
        ] {
            eprintln!(
                "{path}\n{}",
                platform::manual_read_only_root_diagnostic(path).unwrap()
            );
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the exact supported Campaign Evolved CU2 build with a mission loaded"]
    fn manual_cu2_reuses_validated_runtime_address_cache_without_writing() {
        eprintln!("{}", platform::manual_read_only_cache_diagnostic().unwrap());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the exact supported Campaign Evolved CU2 build with a mission loaded"]
    fn manual_cu2_reads_and_cross_checks_engine_string_id_registry_without_writing() {
        eprintln!(
            "{}",
            platform::manual_read_only_string_id_index_diagnostic().unwrap()
        );
    }

    /// The Campaign Evolved containers named by `BLAM_TEST_CE`, mounted.
    #[cfg(windows)]
    fn manual_mount_ce() -> crate::core::source::LoadedSourceData {
        let paks = crate::core::test_kits::ce_paks();
        let definitions = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("definitions");
        let names = TagNameIndex::load_from_definitions(&definitions);
        crate::core::source::load_iostore_container_set(paks, &names, &definitions)
            .expect("mount Campaign Evolved containers (set BLAM_TEST_CE)")
    }

    /// The entry of `group` at `path`. Paths compare after normalizing both
    /// sides, which spells them with backslashes.
    #[cfg(windows)]
    fn manual_find_entry(
        loaded: &crate::core::source::LoadedSourceData,
        group: [u8; 4],
        path: &str,
    ) -> TagEntry {
        let group = u32::from_be_bytes(group);
        let wanted = normalize_tag_path(path);
        loaded
            .entries
            .iter()
            .find(|entry| entry.group_tag == group && normalize_tag_path(&entry.display_path) == wanted)
            .cloned()
            .unwrap_or_else(|| panic!("find {path}"))
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "temporarily writes and immediately restores the live CU2 assault-rifle projectile reference"]
    fn manual_cu2_pokes_and_undoes_assault_rifle_projectile_reference() {
        fn find_reference_path(st: TagStruct<'_>, parent: &str, wanted_name: &str) -> Option<String> {
            for field in st.fields_all() {
                let path = field_path(parent, field);
                if field.field_type() == TagFieldType::TagReference
                    && field.clean_name().eq_ignore_ascii_case(wanted_name)
                {
                    return Some(path);
                }
                if let Some(nested) = field.as_struct()
                    && let Some(found) = find_reference_path(nested, &path, wanted_name)
                {
                    return Some(found);
                }
                if let Some(array) = field.as_array() {
                    for index in 0..array.len() {
                        if let Some(found) = find_reference_path(
                            array.element(index).unwrap(),
                            &format!("{path}[{index}]"),
                            wanted_name,
                        ) {
                            return Some(found);
                        }
                    }
                }
                if let Some(block) = field.as_block() {
                    for index in 0..block.len() {
                        if let Some(found) = find_reference_path(
                            block.element(index).unwrap(),
                            &format!("{path}[{index}]"),
                            wanted_name,
                        ) {
                            return Some(found);
                        }
                    }
                }
            }
            None
        }

        let loaded = manual_mount_ce();
        let entry = manual_find_entry(&loaded, *b"weap", "objects\\weapons\\rifle\\assault_rifle\\assault_rifle");
        let mut edited = read_entry(&loaded.source, &entry).expect("read shipped assault rifle");
        let projectile_path = find_reference_path(edited.root(), "", "projectile")
            .expect("find projectile tag-reference field");
        apply_field_edit(
            &mut edited,
            &projectile_path,
            "objects/weapons/support_high/rocket_launcher/projectiles/rocket_launcher_rocket.projectile",
        )
        .expect("edit projectile reference");
        let edited_bytes = edited.write_to_bytes().expect("snapshot edited tag");
        let first_plan = platform::prepare(&loaded.source, &loaded.entries, &entry, &edited_bytes, None)
        .expect("build live poke plan");
        assert_eq!(
            first_plan.patches.len(),
            1,
            "expected one reference-handle patch"
        );
        assert!(
            first_plan.patches[0].field_path.contains("projectile"),
            "unexpected patch: {}",
            first_plan.patches[0].field_path
        );

        let (first_last, first_report) =
            platform::execute(first_plan).expect("write or verify first projectile reference");

        apply_field_edit(
            &mut edited,
            &projectile_path,
            "objects/characters/hunter/hunter_fuel_rod/projectiles/hunter_fuel_rod_bolt.projectile",
        )
        .expect("edit projectile reference a second time");
        let second_bytes = edited.write_to_bytes().expect("snapshot second edit");
        let second_plan = match platform::prepare(
            &loaded.source,
            &loaded.entries,
            &entry,
            &second_bytes,
            Some(&first_last),
        ) {
            Ok(plan) => plan,
            Err(error) => {
                platform::undo(&first_last).expect("restore first poke after second preflight failure");
                panic!("build chained live poke plan: {error}");
            }
        };
        assert_eq!(
            second_plan.patches.len(),
            1,
            "expected one chained reference-handle patch"
        );
        let (second_last, second_report) = match platform::execute(second_plan) {
            Ok(result) => result,
            Err(error) => {
                platform::undo(&first_last).expect("restore first poke after second write failure");
                panic!("write and verify second projectile reference: {error}");
            }
        };
        let undo_report = platform::undo(&second_last)
            .expect("restore and verify the projectile reference from before the chain");
        assert!(first_report.written_fields <= 1);
        assert_eq!(second_report.written_fields, 1);
        assert_eq!(undo_report.written_fields, 1);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires Campaign Evolved containers and the exact supported CU2 build"]
    fn manual_cu2_pokes_and_undoes_loaded_string_id() {
        use std::time::Instant;

        let loaded = manual_mount_ce();
        let entry = manual_find_entry(&loaded, *b"vehi", "objects\\vehicles\\human\\warthog\\warthog");
        let baseline = read_entry(&loaded.source, &entry).expect("read warthog vehicle tag");
        let original_bytes = baseline
            .write_to_bytes()
            .expect("snapshot shipped warthog tag");
        let mut edited = TagFile::read_from_bytes(&original_bytes).expect("copy warthog vehicle tag");
        apply_field_edit(&mut edited, "unit#0/seats#79[0]/label#1", "fork_d")
            .expect("edit warthog driver seat label");

        platform::clear_runtime_cache();
        let started = Instant::now();
        let plan = platform::prepare(
            &loaded.source,
            &loaded.entries,
            &entry,
            &edited.write_to_bytes().expect("snapshot warthog tag"),
            None,
        )
        .expect("prepare warthog string-id poke");
        let preflight = started.elapsed();
        assert_eq!(plan.patches.len(), 1);
        assert_eq!(plan.byte_count(), 4);
        assert_eq!(plan.patches[0].expected, 0x0000_17d2u32.to_le_bytes());
        assert_eq!(plan.patches[0].edited, 0x0000_1677u32.to_le_bytes());

        let (first_last, first_report) =
            platform::execute(plan).expect("poke warthog driver seat label");
        let revert = platform::prepare(
            &loaded.source,
            &loaded.entries,
            &entry,
            &original_bytes,
            Some(&first_last),
        )
        .expect("prepare chained string-id revert");
        assert_eq!(revert.patches.len(), 1);
        assert_eq!(revert.patches[0].expected, 0x0000_1677u32.to_le_bytes());
        assert_eq!(revert.patches[0].edited, 0x0000_17d2u32.to_le_bytes());
        let (last, revert_report) =
            platform::execute(revert).expect("restore warthog driver seat label");
        let undo = platform::undo(&last).expect("verify chained string-id undo");
        assert_eq!(first_report.written_fields, 1);
        assert_eq!(revert_report.written_fields, 1);
        assert_eq!(undo.written_fields, 0);
        eprintln!("cold string-id preflight: {}ms", preflight.as_millis());
    }

    fn patch_for_test() -> PokePatch {
        PokePatch {
            address: 0,
            expected: vec![1],
            edited: vec![2],
            field_path: "a".to_owned(),
        }
    }

    /// The undo takes the record of the last poke to run. An undo that panicked
    /// used to lose it with the thread, leaving the game patched with nothing to
    /// undo it with, and left the undo marked running for good.
    #[test]
    fn an_undo_that_panics_keeps_the_record_and_settles() {
        let mut app = Baboon::for_test();
        app.poke.last_poke = Some(last_poke_for_test(patch_for_test(), vec![1]));
        let ctx = egui::Context::default();
        crate::app::shell::with_panicking_workers(|| app.begin_undo_last_poke(&ctx.clone()));
        assert!(app.poke.poke_undo_running);
        assert!(app.poke.last_poke.is_none(), "taken to run the undo");

        assert!(
            crate::app::shell::apply_next_worker_message(&mut app),
            "the undo answered"
        );
        assert!(!app.poke.poke_undo_running, "no longer running");
        assert!(app.poke.last_poke.is_some(), "the record came back");
        assert!(app.model.status.contains("tried again"), "{}", app.model.status);
    }

    /// Poking a second tag used to replace the only undo record, leaving the
    /// first tag patched with nothing to plan against. Each tag keeps its
    /// record, and Undo Last Poke works back through them newest first.
    #[test]
    fn each_poked_tag_keeps_its_record() {
        let mut first = last_poke_for_test(patch_for_test(), vec![1]);
        first.plan.tag_path = normalize_tag_path("objects/a");
        let mut second = last_poke_for_test(patch_for_test(), vec![2]);
        second.plan.tag_path = normalize_tag_path("objects/b");
        let mut app = Baboon::for_test();
        app.poke.record(first);
        app.poke.record(second);
        let group = u32::from_be_bytes(*b"test");
        assert!(app.poke.record_for("objects/a", group).is_some(), "the first tag's record is kept");
        assert!(app.poke.record_for("objects\\b", group).is_some());
        assert!(app.poke.record_for("objects/c", group).is_none());

        let ctx = egui::Context::default();
        crate::app::shell::with_panicking_workers(|| app.begin_undo_last_poke(&ctx.clone()));
        assert_eq!(
            app.poke.last_poke.as_ref().map(|record| record.plan.tag_path.as_str()),
            Some(normalize_tag_path("objects/a").as_str()),
            "the next undo takes the first tag"
        );
    }

    /// A preflight answer fills only the dialog that started it, and only
    /// while that dialog still waits: a late or older answer used to turn a
    /// Writing dialog back to Ready, enabling Poke a second time.
    #[test]
    fn a_stale_or_late_preflight_leaves_the_dialog_alone() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let key = "file:objects/test".to_owned();
        let plan = last_poke_for_test(patch_for_test(), vec![1]).plan;
        app.dialogs.open(PokeDialog {
            kit,
            key: key.clone(),
            state: PokeDialogState::Scanning,
            dont_ask: false,
            preflight: 7,
        });
        app.handle_poke_preflight(kit, &key.clone(), 6, Ok(plan.clone()));
        assert!(matches!(
            app.dialogs.get::<PokeDialog>().map(|dialog| &dialog.state),
            Some(PokeDialogState::Scanning)
        ));

        app.dialogs.get_mut::<PokeDialog>().unwrap().state = PokeDialogState::Writing;
        app.handle_poke_preflight(kit, &key, 7, Ok(plan));
        assert!(matches!(
            app.dialogs.get::<PokeDialog>().map(|dialog| &dialog.state),
            Some(PokeDialogState::Writing)
        ));

        // A second Ctrl+P while the write runs keeps the writing dialog.
        app.begin_poke_current_tag(&egui::Context::default());
        assert!(matches!(
            app.dialogs.get::<PokeDialog>().map(|dialog| &dialog.state),
            Some(PokeDialogState::Writing)
        ));
        assert!(app.model.status.contains("already in progress"), "{}", app.model.status);
    }

    /// A poke whose dialog closed before the answer arrived.
    ///
    /// The write had already landed in the game. The result was thrown away with
    /// the dialog, which left the process patched, `last_poke` empty so Undo had
    /// nothing to take, and the status line still whatever the dialog set when it
    /// opened. The answer now updates the undo record and the status whatever the
    /// window looks like; only the dialog's own state is gated on it still being
    /// the one this poke belongs to.
    #[test]
    fn a_poke_that_lands_after_its_dialog_closed_is_still_undoable() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let key = "file:objects/test".to_owned();
        let plan = last_poke_for_test(patch_for_test(), vec![1]).plan;
        app.dialogs.open(PokeDialog {
            kit,
            key: key.clone(),
            state: PokeDialogState::Ready(Box::new(plan)),
            dont_ask: false,
            preflight: 0,
        });
        app.confirm_poke(&egui::Context::default());
        assert!(app.dialogs.get::<PokeDialog>().is_some(), "the dialog is up while the write runs");

        let record = last_poke_for_test(patch_for_test(), vec![1]);
        let report = PokeReport {
            written_fields: 1,
            written_bytes: 4,
            skipped_fields: 0,
            message: "poked".to_owned(),
        };
        app.dialogs.close::<PokeDialog>();
        app.handle_poke_write(kit, &key, Ok((record, report)));

        assert!(app.poke.last_poke.is_some(), "the poke was undone by closing a window");
        assert!(app.model.status.contains("poked"), "{}", app.model.status);
    }

    /// The same for a direct poke whose tag tab has gone: the record and the
    /// status are the user's only account of what happened to the process.
    #[test]
    fn a_direct_poke_that_lands_after_its_tab_closed_is_still_undoable() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let record = last_poke_for_test(patch_for_test(), vec![1]);
        app.poke.poke_direct_running = true;

        app.handle_poke_direct(
            kit,
            "file:gone/away",
            Ok(Some((
                record,
                PokeReport {
                    written_fields: 1,
                    written_bytes: 4,
                    skipped_fields: 0,
                    message: "poked directly".to_owned(),
                },
            ))),
        );

        assert!(!app.poke.poke_direct_running, "the run flag settled");
        assert!(app.poke.last_poke.is_some(), "the record was dropped with the tab");
        assert!(
            app.model.status.contains("poked directly"),
            "{}",
            app.model.status,
        );
    }

    /// A confirmed poke that panicked left its dialog on "Writing" for good.
    #[test]
    fn a_poke_write_that_panics_leaves_the_dialog_with_an_error() {
        let mut app = Baboon::for_test();
        let plan = last_poke_for_test(patch_for_test(), vec![1]).plan;
        app.dialogs.open(PokeDialog {
            kit: app.model.kits[0].id,
            key: "file:objects/test".to_owned(),
            state: PokeDialogState::Ready(Box::new(plan)),
            dont_ask: false,
            preflight: 0,
        });
        let ctx = egui::Context::default();
        crate::app::shell::with_panicking_workers(|| app.confirm_poke(&ctx.clone()));
        assert!(matches!(
            app.dialogs.get::<PokeDialog>().map(|dialog| &dialog.state),
            Some(PokeDialogState::Writing)
        ));

        assert!(
            crate::app::shell::apply_next_worker_message(&mut app),
            "the write answered"
        );
        assert!(matches!(
            app.dialogs.get::<PokeDialog>().map(|dialog| &dialog.state),
            Some(PokeDialogState::Error(_))
        ));
    }
}
