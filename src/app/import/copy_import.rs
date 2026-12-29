//! Import Tags from a kit of the same game, or a downloaded folder of its
//! tags: nothing to convert, so the tags are copied. The window reviews what
//! each incoming tag meets in the kit, the user settles every clash, and one
//! journalled worker copies them, fixes the references between them for
//! where they landed, and rolls everything back if anything fails or the
//! user cancels.
//!
//! Where tags land and what they clash with is `core::kit_import`; the
//! rollback journal and recovery copies are folder merging's.

use super::*;
use crate::core::folder_merge::{self as disk, Choice, Transaction, Undoable};
use crate::core::group_folders::TagNaming;
use crate::core::kit_import::{
    self, Clash, Incoming, ReferenceCheck, SourceLayout, SourceTag,
};
use crate::core::recovery::{self, RecoveryOrigin};
use crate::core::source::read_entry_if_it_names;
use crate::core::tag_key::{file_entry_key, key_identity, path_identity, path_within, rel_within};
use std::collections::BTreeSet;
use blam_tags::ChangeCause;
use crate::app::documents::changes::ChangedTag;
use crate::app::documents::commit::written_changes;
use crate::app::shell::{FolderRefactorProgress, FolderRefactorUiState};
use crate::app::tag_ops::folder_merge_review::MergeControl;
use std::fmt::Write as _;

/// The lock's title while a port runs. The lock is the folder operations'
/// one, so nothing can edit, save or reload the kit meanwhile; this title
/// gives it the port's icon and wording.
pub(in crate::app) const PORT_LOCK_TITLE: &str = "Porting Tags";
/// The lock's title while Undo Port takes a port back.
pub(in crate::app) const UNDO_PORT_LOCK_TITLE: &str = "Undoing Port";
/// A check's reading of the source's files: which are tags, and what each
/// references. Reading every tag's references is most of a check, and a
/// tick or an option changed between checks changes none of it.
pub(in crate::app) struct SourceScan {
    /// What it was read from: the picked path, its tags folder, the
    /// destination kit (whose group names identified the files), the game,
    /// and the files' sizes and times.
    key: (PathBuf, PathBuf, PathBuf, Option<GameId>, u64),
    /// Every tag file, with its group.
    tags: Vec<(PathBuf, u32)>,
    references: HashMap<PathBuf, Vec<(u32, String)>>,
}

/// The finished port's summary once Undo Port has taken it back.
pub(in crate::app) const PORT_UNDONE: &str = "Port undone";

/// The copy half of [`TagImportDialog`]: used when the source is already the
/// kit's game.
#[derive(Default)]
pub(in crate::app) struct CopyImport {
    /// What each incoming tag meets in the kit, once checked.
    pub(in crate::app) review: Option<CopyReview>,
    /// The last check's reading of the source, for the next check of the
    /// same files: a tick or an option changes only what is filtered.
    pub(in crate::app) source_scan: Arc<std::sync::Mutex<Option<SourceScan>>>,
    /// The source and destination the last check was started for, so the
    /// window starts one only when either changes (and never retries one
    /// that failed until something does).
    pub(in crate::app) checked_for: Option<CopyKey>,
    pub(in crate::app) checking: bool,
    /// The key of the check now running. `checked_for` can be reset while it
    /// runs (an Include option staging a conversion), and that check's
    /// answer must still end `checking`, or no check ever starts again.
    pub(in crate::app) checking_key: Option<CopyKey>,
    /// Stops the running check once a newer one replaces it: each tick
    /// starts a check that walks every source tag, and nothing used to stop
    /// the ones whose answers would be dropped.
    pub(in crate::app) check_stop: Option<StopOnDrop>,
    pub(in crate::app) applying: bool,
    /// Set by the lock's Cancel while copying: the worker stops and rolls
    /// back.
    pub(in crate::app) cancel: Option<Arc<MergeControl>>,
    /// Tests only: the port's worker waits here before it starts, so a test
    /// can press Cancel while it's under way however fast the machine is.
    #[cfg(test)]
    pub(in crate::app) hold: Option<Arc<std::sync::Barrier>>,
    /// What the finished import did, in one line.
    pub(in crate::app) summary: Option<String>,
    /// The finished import can still be undone (see `undo_import`).
    pub(in crate::app) can_undo: bool,
    /// Undo Import was clicked this frame.
    pub(in crate::app) undo_requested: bool,
    /// Port Tags' Conflicts dropdown.
    pub(in crate::app) conflicts: ConflictPolicy,
    /// Port Tags' Missing References dropdown is on one of its Include
    /// options: the referenced tags the source has come along.
    pub(in crate::app) include_missing: bool,
    /// Where those tags go: at the paths they have in the source, or
    /// beside the ported tags.
    pub(in crate::app) include_place: IncludePlace,
    /// Whether the Conflicts and Missing References dropdowns have been
    /// answered. Neither has a default: Port waits for both, as the tab not
    /// showing hides its choice.
    pub(in crate::app) conflicts_chosen: bool,
    pub(in crate::app) missing_chosen: bool,
    /// The review box's tab. When it has no rows, the box shows the other.
    pub(in crate::app) tab: PortTab,
    /// Decide for Each is asking about the conflicts, one at a time.
    pub(in crate::app) deciding: bool,
    /// The finished port's tags (file and group), for Fix Dependencies of
    /// Ported Tags, and how many references it left missing.
    pub(in crate::app) landed: Vec<(PathBuf, u32)>,
    pub(in crate::app) missing_after: usize,
    /// Fix Dependencies of Ported Tags: clicked this frame, running, and
    /// what it did.
    pub(in crate::app) fix_requested: bool,
    pub(in crate::app) fixing: bool,
    pub(in crate::app) fixed: Option<String>,
    /// Another game's tags: the source and game being converted now, and
    /// the converted copy the review is of (see `port_convert`).
    pub(in crate::app) staging: Option<StageKey>,
    pub(in crate::app) staged: Option<Staged>,
    /// The source and game whose conversion failed: not tried again until
    /// the source or game changes, so the error stays in view.
    pub(in crate::app) stage_failed: Option<StageKey>,
    /// Include These is converting the tags that staged conversion's tags
    /// reference.
    pub(in crate::app) including: Option<StageKey>,
    /// Stop the staging run and the Include These run when they are let go.
    pub(in crate::app) stage_stop: Option<StopOnDrop>,
    pub(in crate::app) include_stop: Option<StopOnDrop>,
    /// The tags unticked on All Tags, and the missing ones unticked under an
    /// Include option, as identity keys of their paths in the source; and
    /// the source they were unticked for. Another source starts with every
    /// tag ticked.
    pub(in crate::app) left_out: BTreeSet<String>,
    pub(in crate::app) left_missing: BTreeSet<String>,
    pub(in crate::app) ticks_for: String,
}

/// The tabs of Port Tags' review box, one per kind of list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum PortTab {
    /// Every tag picked, ticked or not.
    #[default]
    AllTags,
    Conflicts,
    MissingReferences,
    CantPort,
    FieldLosses,
}

/// Port Tags' Conflicts dropdown: one answer for every tag already here, or
/// a question about each after Port is clicked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum ConflictPolicy {
    #[default]
    DecideForEach,
    ReplaceAll,
    SkipAll,
    KeepBoth,
}

impl ConflictPolicy {
    pub(in crate::app) const ALL: [Self; 4] =
        [Self::ReplaceAll, Self::SkipAll, Self::KeepBoth, Self::DecideForEach];

    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Self::DecideForEach => "Decide for Each",
            Self::ReplaceAll => "Replace All",
            Self::SkipAll => "Skip All",
            Self::KeepBoth => "Keep Both",
        }
    }

    /// The line under the option in the dropdown, and beside it once chosen.
    pub(in crate::app) fn hint(self) -> &'static str {
        match self {
            Self::DecideForEach => "After selecting Port, you will be asked about each tag",
            Self::ReplaceAll => "The kit's tags go to its Deleted Tags folder",
            Self::SkipAll => "The kit keeps its own; the ported tags point at them",
            Self::KeepBoth => "The ported tags get numbered names",
        }
    }

    /// The answer it gives every conflict, if it gives one.
    pub(in crate::app) fn choice(self) -> Option<Choice> {
        match self {
            Self::DecideForEach => None,
            Self::ReplaceAll => Some(Choice::Replace),
            Self::SkipAll => Some(Choice::Skip),
            Self::KeepBoth => Some(Choice::KeepBoth),
        }
    }
}

/// What a check was started for: the source, the destination, whether the
/// referenced tags the source has were included, and where they go; and
/// the tags unticked on All Tags and on Missing References; and the kit.
pub(in crate::app) type CopyKey = (String, String, bool, IncludePlace, Vec<String>, Vec<String>, KitId);

/// A tag picked for the port, ticked or not: its path in the source and
/// its group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct PickedTag {
    pub(in crate::app) rel: String,
    pub(in crate::app) group_tag: u32,
}

/// Where Port Tags' Include options put the referenced tags they bring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum IncludePlace {
    /// At the paths they have in the source, where the ported tags'
    /// references already point.
    #[default]
    Matching,
    /// Beside the ported tags: under the destination folder, keeping their
    /// own folders, with the ported tags' references fixed to match. Tags
    /// the game looks for by path (its globals) stay at matching paths.
    Alongside,
}

/// A tag an Include option brings along: its path in the source, and
/// where it lands in the kit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct IncludedTag {
    pub(in crate::app) from: String,
    pub(in crate::app) to: String,
}

/// The review of a same-game import.
pub(in crate::app) struct CopyReview {
    pub(in crate::app) items: Vec<Incoming>,
    /// One per item: the user's answer to its clash, `None` until given (and
    /// always for items with nothing to answer).
    pub(in crate::app) choices: Vec<Option<Choice>>,
    /// One per item: the kit's tag at its path is open with unsaved edits,
    /// which Replace discards.
    pub(in crate::app) unsaved: Vec<bool>,
    /// "Apply this choice to all remaining conflicts".
    pub(in crate::app) apply_to_rest: bool,
    /// References that won't resolve once the tags are in, and where the
    /// tags expect to live.
    pub(in crate::app) references: ReferenceCheck,
    /// The tags an Include option brought along, and where they land.
    pub(in crate::app) included: Vec<IncludedTag>,
    /// The Missing References list's rows.
    pub(in crate::app) chain: Vec<MissingRow>,
    /// Every tag picked, the unticked ones too, in path order.
    pub(in crate::app) all: Vec<PickedTag>,
    /// Its lists' lookups by tag identity, worked out on first use. A
    /// review is replaced, never changed in place, once it lands.
    pub(in crate::app) lookups: std::sync::OnceLock<ReviewLookups>,
}

/// What the review's lists look up by tag identity ([`key_identity`]),
/// worked out once per review: done every frame, each row of a whole-kit
/// port allocated a handful of identities and searched lists for them.
#[derive(Default)]
pub(in crate::app) struct ReviewLookups {
    /// The source files the port takes.
    pub(in crate::app) ported: HashSet<String>,
    /// Each item's index, by the identity of where it lands.
    pub(in crate::app) item_by_id: HashMap<String, usize>,
    /// How many tags reference each Missing References row.
    pub(in crate::app) needed_by_id: HashMap<String, usize>,
    /// Each included tag's index, by the identity of its source path.
    pub(in crate::app) included_by_id: HashMap<String, usize>,
    /// The identity of each of `all`, in order.
    pub(in crate::app) all_ids: Vec<String>,
    /// The identity of each Missing References row, in order.
    pub(in crate::app) chain_ids: Vec<String>,
}

impl CopyReview {
    pub(in crate::app) fn lookups(&self) -> &ReviewLookups {
        self.lookups.get_or_init(|| ReviewLookups {
            ported: self.items.iter().map(|item| path_identity(&item.source)).collect(),
            item_by_id: self
                .items
                .iter()
                .enumerate()
                .map(|(index, item)| (key_identity(&item.rel), index))
                .collect(),
            needed_by_id: self
                .chain
                .iter()
                .map(|row| (key_identity(&row.path), row.needed_by.len()))
                .collect(),
            included_by_id: self
                .included
                .iter()
                .enumerate()
                .map(|(index, tag)| (key_identity(&tag.from), index))
                .collect(),
            all_ids: self.all.iter().map(|tag| key_identity(&tag.rel)).collect(),
            chain_ids: self.chain.iter().map(|row| key_identity(&row.path)).collect(),
        })
    }

    pub(in crate::app) fn clashes(&self) -> usize {
        self.items.iter().filter(|item| item.clash.needs_choice()).count()
    }

    pub(in crate::app) fn unanswered(&self) -> usize {
        let unanswered = |clash: &Clash, choice: &Option<Choice>| clash.needs_choice() && choice.is_none();
        self.items
            .iter()
            .zip(&self.choices)
            .filter(|(item, choice)| unanswered(&item.clash, choice))
            .count()
    }

    /// Whether the import would bring nothing: every tag is already here.
    /// Unticking every tag counts too; Port says to tick some first.
    pub(in crate::app) fn nothing_new(&self) -> bool {
        self.items.iter().all(|item| matches!(item.clash, Clash::Identical))
    }

    pub(in crate::app) fn identical(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.clash, Clash::Identical))
            .count()
    }

    pub(in crate::app) fn new_tags(&self) -> usize {
        self.items
            .iter()
            .filter(|item| matches!(item.clash, Clash::None))
            .count()
    }

    /// Answer item `index`'s clash; with "apply to all remaining" ticked,
    /// every unanswered clash after it gets the same answer (Skip in place
    /// of Replace where a folder is in the way).
    pub(in crate::app) fn choose(&mut self, index: usize, choice: Choice) {
        let clashes: Vec<&Clash> = self.items.iter().map(|item| &item.clash).collect();
        if !answer(&clashes, &mut self.choices, index, choice) || !self.apply_to_rest {
            return;
        }
        answer_rest(&clashes, &mut self.choices, index + 1, choice);
    }

    /// Answer every conflict with `policy`'s answer
    /// (Keep Both in place of Replace where a folder is in the way), or
    /// clear every answer for Decide for Each to ask afresh.
    pub(in crate::app) fn apply_policy(&mut self, policy: ConflictPolicy) {
        let fill = |clashes: Vec<&Clash>, choices: &mut [Option<Choice>]| {
            for (clash, choice) in clashes.into_iter().zip(choices.iter_mut()) {
                *choice = match policy.choice() {
                    Some(_) if !clash.needs_choice() => None,
                    Some(Choice::Replace) if !clash.replace_allowed() => Some(Choice::KeepBoth),
                    answer => answer,
                };
            }
        };
        fill(self.items.iter().map(|item| &item.clash).collect(), &mut self.choices);
    }

    /// Whether Include These would bring any of the missing tags: the
    /// source has at least one. With none, there is nothing to choose and
    /// Missing References is Fix Later.
    pub(in crate::app) fn includable(&self) -> bool {
        self.chain.iter().any(|row| row.in_source)
    }

    /// The first conflict still to answer.
    pub(in crate::app) fn next_unanswered(&self) -> Option<usize> {
        self.items
            .iter()
            .zip(&self.choices)
            .position(|(item, choice)| item.clash.needs_choice() && choice.is_none())
    }
}

/// Give clash `index` the answer `choice`, if it needs one and allows it.
fn answer(clashes: &[&Clash], choices: &mut [Option<Choice>], index: usize, choice: Choice) -> bool {
    let clash = clashes[index];
    if !clash.needs_choice() || (choice == Choice::Replace && !clash.replace_allowed()) {
        return false;
    }
    choices[index] = Some(choice);
    true
}

/// Give every unanswered clash from `from` on the answer `choice`: Skip in
/// place of Replace where a folder is in the way.
fn answer_rest(clashes: &[&Clash], choices: &mut [Option<Choice>], from: usize, choice: Choice) {
    for later in from..clashes.len() {
        let clash = clashes[later];
        if !clash.needs_choice() || choices[later].is_some() {
            continue;
        }
        choices[later] = Some(if choice == Choice::Replace && !clash.replace_allowed() {
            Choice::Skip
        } else {
            choice
        });
    }
}

/// What checking a same-game source found: its tags and what each meets in
/// the kit, and what their references say.
pub(in crate::app) struct CopyCheck {
    pub(in crate::app) items: Vec<Incoming>,
    pub(in crate::app) references: ReferenceCheck,
    /// The tags an Include option brought along, and where they land.
    pub(in crate::app) included: Vec<IncludedTag>,
    /// Every row of the Missing References list, the same under both of its
    /// options.
    pub(in crate::app) chain: Vec<MissingRow>,
    /// Every tag picked, the unticked ones too.
    pub(in crate::app) all: Vec<PickedTag>,
}

/// A row of Port Tags' Missing References list: a tag the port needs that
/// the kit hasn't got, followed down the references of the ones the source
/// has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct MissingRow {
    /// Its tag path, with the group's extension.
    pub(in crate::app) path: String,
    /// The source has it, so Include These ports it.
    pub(in crate::app) in_source: bool,
    /// A picked tag references it; otherwise only a tag Include These would
    /// port does, and it doesn't matter under Fix Later.
    pub(in crate::app) direct: bool,
    /// The tags that reference it.
    pub(in crate::app) needed_by: Vec<String>,
}

/// What a finished copy did.
pub(in crate::app) struct CopyImportDone {
    pub(in crate::app) copied: usize,
    /// Tag paths in the kit whose tags were replaced.
    pub(in crate::app) replaced: Vec<String>,
    pub(in crate::app) identical: usize,
    pub(in crate::app) skipped: usize,
    pub(in crate::app) references_fixed: usize,
    /// Tags the imported ones reference that neither they nor the kit have.
    pub(in crate::app) missing: usize,
    /// The import's journal, kept so it can be undone in one step.
    pub(in crate::app) undo: Option<Undoable>,
    /// The recovery batch holding the replaced files, which undoing the
    /// import makes needless.
    pub(in crate::app) recovery_batch: Option<PathBuf>,
    /// Every tag file the import wrote, under its final name.
    pub(in crate::app) landed: Vec<PathBuf>,
    /// The group of each of `landed`.
    pub(in crate::app) landed_groups: Vec<u32>,
    /// What whoever shows one of `landed` is told, worked out on the worker:
    /// it asks the disk about every one of them.
    pub(in crate::app) written: Vec<ChangedTag>,
}

impl CopyImportDone {
    /// "142 copied · 3 replaced (in recovery folder) · 2 already here",
    /// with `verb` for "copied" (or "converted").
    pub(in crate::app) fn summary(&self, verb: &str) -> String {
        let mut parts = vec![format!("{} {verb}", self.copied - self.replaced.len())];
        if !self.replaced.is_empty() {
            parts.push(format!("{} replaced (in recovery folder)", self.replaced.len()));
        }
        if self.identical > 0 {
            parts.push(format!("{} already here", self.identical));
        }
        if self.skipped > 0 {
            parts.push(format!("{} skipped", self.skipped));
        }
        if self.references_fixed > 0 {
            parts.push(format!("{} reference(s) fixed", self.references_fixed));
        }
        if self.missing > 0 {
            parts.push(format!("{} missing reference(s)", self.missing));
        }
        parts.join(" \u{b7} ")
    }
}

impl TagImportDialog {
    /// Whether this import is a copy: the source is the kit's own game.
    pub(in crate::app) fn is_copy(&self) -> bool {
        self.source_game == self.target_game
    }

    /// The destination as a tag path: empty for the top of the tags folder.
    pub(in crate::app) fn copy_destination(&self) -> String {
        normalize_import_rel(&self.destination_rel)
    }

    /// Whether the review on show was checked for the source and
    /// destination now in the window.
    pub(in crate::app) fn copy_review_is_current(&self) -> bool {
        self.copy.review.is_some() && !self.copy.checking && self.copy.checked_for == Some(self.copy_key())
    }

    /// Whether the window should start a check: a same-game source is
    /// resolved, and nothing has been checked for it and this destination.
    pub(in crate::app) fn copy_check_wanted(&self) -> bool {
        self.port_source().is_some()
            && self.facts_are_current()
            && self.facts.as_ref().is_some_and(|facts| facts.tag_files > 0)
            && !self.copy.checking
            && !self.copy.applying
            && !self.is_including()
            && !self.include_wanted()
            && self.copy.checked_for.as_ref() != Some(&self.copy_key())
    }

    /// The source a check is for: what the review copies from.
    fn copy_source(&self) -> String {
        self.port_source()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| self.resolved_input.clone())
    }

    pub(in crate::app) fn copy_key(&self) -> CopyKey {
        let source = self.copy_source();
        // Where included tags go only matters while they're included.
        let place = if self.copy.include_missing {
            self.copy.include_place
        } else {
            IncludePlace::default()
        };
        // Ticks belong to the source they were made for.
        let ticked_here = self.copy.ticks_for == source;
        let left_out = if ticked_here { self.copy.left_out.iter().cloned().collect() } else { Vec::new() };
        let left_missing = if ticked_here && self.copy.include_missing {
            self.copy.left_missing.iter().cloned().collect()
        } else {
            Vec::new()
        };
        (source, self.copy_destination(), self.copy.include_missing, place, left_out, left_missing, self.kit)
    }

    /// Whether `rel` (a tag path in the source) is ticked on All Tags.
    /// Every All Tags row's tick and every Missing References row's, as
    /// [`Self::port_tag_ticked`] and [`Self::missing_ticked`] answer them,
    /// with the source worked out once rather than once a row.
    pub(in crate::app) fn review_ticks(&self, review: &CopyReview) -> (Vec<bool>, Vec<bool>) {
        let here = self.copy.ticks_for == self.copy_source();
        let lookups = review.lookups();
        (
            lookups
                .all_ids
                .iter()
                .map(|id| !here || !self.copy.left_out.contains(id))
                .collect(),
            lookups
                .chain_ids
                .iter()
                .map(|id| !here || !(self.copy.left_missing.contains(id) || self.copy.left_out.contains(id)))
                .collect(),
        )
    }

    #[cfg(test)]
    pub(in crate::app) fn port_tag_ticked(&self, rel: &str) -> bool {
        self.copy.ticks_for != self.copy_source() || !self.copy.left_out.contains(&key_identity(rel))
    }

    /// Whether a missing tag the source has is ticked to come along under
    /// an Include option. A tag unticked on All Tags starts unticked here
    /// too.
    #[cfg(test)]
    pub(in crate::app) fn missing_ticked(&self, rel: &str) -> bool {
        let id = key_identity(rel);
        self.copy.ticks_for != self.copy_source()
            || !(self.copy.left_missing.contains(&id) || self.copy.left_out.contains(&id))
    }

    /// Start keeping ticks for the source now in the window, dropping any
    /// kept for another.
    fn ticks_here(&mut self) {
        let source = self.copy_source();
        if self.copy.ticks_for != source {
            self.copy.left_out.clear();
            self.copy.left_missing.clear();
            self.copy.ticks_for = source;
        }
    }

    /// Tick or untick tags on All Tags.
    pub(in crate::app) fn tick_port_tags<'a>(&mut self, rels: impl IntoIterator<Item = &'a str>, ticked: bool) {
        self.ticks_here();
        for rel in rels {
            let id = key_identity(rel);
            if ticked {
                self.copy.left_out.remove(&id);
            } else {
                self.copy.left_out.insert(id);
            }
        }
    }

    /// Tick or untick a missing tag under an Include option. Ticking one
    /// that was unticked on All Tags ticks it there again, so it comes as
    /// one of the picked tags.
    pub(in crate::app) fn tick_missing(&mut self, rel: &str, ticked: bool) {
        self.ticks_here();
        let id = key_identity(rel);
        if ticked {
            self.copy.left_missing.remove(&id);
            self.copy.left_out.remove(&id);
        } else {
            self.copy.left_missing.insert(id);
        }
    }

    /// What the review and the port copy from: the picked tags, or for
    /// another game's, their converted copy once it is ready.
    pub(in crate::app) fn port_source(&self) -> Option<&Path> {
        if self.is_copy() {
            self.facts.as_ref().map(|facts| facts.path.as_path())
        } else {
            self.staged().and_then(|staged| staged.picked.as_deref())
        }
    }

    /// The destination Baboon suggests for a same-game source: under the
    /// folder the window was opened on, keeping the source's name; or, opened
    /// from the menu, the same path it has in its own kit.
    pub(in crate::app) fn copy_seed(&self, layout: &SourceLayout, is_folder: bool) -> String {
        let naming = TagNaming::of(Some(self.target_game));
        // A 1999 tag goes in its group's folder, whichever one was open.
        if naming == TagNaming::GroupFolder {
            return layout.picked_rel();
        }
        if !self.destination_base.is_empty() {
            return seeded_destination(&self.destination_base, &layout.picked, is_folder);
        }
        let rel = layout.picked_rel();
        if is_folder {
            rel
        } else {
            tag_path::without_extension(&rel).to_owned()
        }
    }
}

/// Every `tags` folder Baboon knows: the configured kits and the open ones.
pub(in crate::app) fn known_tags_roots(model: &Model) -> Vec<PathBuf> {
    // Every profile's own tags folder (which a CE or H2 kit may have moved).
    let mut roots: Vec<PathBuf> = model
        .prefs
        .custom_editing_kit_profiles
        .iter()
        .map(crate::app::kits::profile_tags_folder_checked)
        .collect();
    roots.extend(model.kits.iter().filter_map(|kit| {
        kit.source.as_ref()?.source.loose_root().map(Path::to_path_buf)
    }));
    roots
}

/// What a failed or cancelled port tells the user, from what its rollback
/// reported, and whether that rollback put every file back. "Nothing was
/// ported" is said only when it did; otherwise the files it could not
/// restore and where their copies were kept are shown as they came.
fn port_rollback_message(rollback: &str, cancelled_by_user: bool) -> (String, bool) {
    // `MergeTransaction::rollback` ends a complete restore with this line.
    const RESTORED: &str = crate::core::folder_merge::ROLLBACK_COMPLETE;
    if !rollback.ends_with(RESTORED) {
        return (rollback.to_owned(), false);
    }
    let message = if cancelled_by_user {
        "Port cancelled; nothing was ported".to_owned()
    } else {
        rollback.replace(RESTORED, "Nothing was ported.")
    };
    (message, true)
}

impl Baboon {
    /// Check what a same-game source's tags meet in the kit, on a worker.
    pub(in crate::app) fn check_copy_import(&mut self) {
        let Some(dialog) = self.dialogs.get::<TagImportDialog>() else {
            return;
        };
        if !dialog.copy_check_wanted() {
            return;
        }
        let Some(facts) = dialog.facts.as_ref() else {
            return;
        };
        let Some(picked) = dialog.port_source().map(Path::to_path_buf) else {
            return;
        };
        let is_folder = facts.is_folder;
        let key = dialog.copy_key();
        let destination = key.1.clone();
        let include_missing = key.2;
        let place = key.3;
        let left_out: HashSet<String> = key.4.iter().cloned().collect();
        let left_missing: HashSet<String> = key.5.iter().cloned().collect();
        let kit_root = dialog.target_tags_root.clone();
        let roots = known_tags_roots(&self.model);
        let unconverted = dialog.unconverted_source().map(|root| {
            super::port_convert::SourceCandidates::new(
                root,
                dialog.source_game,
                dialog.target_game,
            )
        });
        // The window's own kit, which needn't be the one focused.
        let names = self
            .model
            .names_of(dialog.kit)
            .cloned()
            .unwrap_or_else(|| TagNameIndex::load_from_definitions(&locate_definitions_root()));
        let game = Some(dialog.target_game);
        let source_scan = Arc::clone(&dialog.copy.source_scan);
        let stop = Arc::new(AtomicBool::new(false));
        let job_stop = Arc::clone(&stop);
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            // Replacing the last check's stop stops it.
            dialog.copy.check_stop = Some(StopOnDrop::new(stop));
            // The same tags to the same place, with a tick or an option
            // changed: the last review stays on show until this one is in,
            // so the window doesn't empty with every click.
            let same_tags = dialog
                .copy
                .checked_for
                .as_ref()
                .is_some_and(|last| (&last.0, &last.1) == (&key.0, &key.1));
            dialog.copy.checking = true;
            dialog.copy.checking_key = Some(key.clone());
            dialog.copy.checked_for = Some(key.clone());
            if !same_tags {
                dialog.copy.review = None;
            }
            dialog.copy.summary = None;
            dialog.error = None;
        }
        let failed_key = key.clone();
        self.spawn_job(
            move || WorkerMessage::CopyImportChecked {
                result: check_copy_import_job(
                    &CopyCheckRequest {
                        picked: &picked,
                        is_folder,
                        destination: &destination,
                        kit_root: &kit_root,
                        known_roots: &roots,
                        names: &names,
                        game,
                        include_missing,
                        place,
                        unconverted: unconverted.as_ref(),
                        left_out: &left_out,
                        left_missing: &left_missing,
                    },
                    &job_stop,
                    &source_scan,
                ),
                key,
            },
            move |error| WorkerMessage::CopyImportChecked {
                key: failed_key,
                result: Err(format!("Checking the tags failed: {error}")),
            },
        );
    }

    pub(in crate::app) fn handle_copy_import_checked(
        &mut self,
        key: &CopyKey,
        result: Result<CopyCheck, String>,
    ) {
        let unsaved_keys: HashSet<String> = self
            .dialogs
            .get::<TagImportDialog>()
            .and_then(|dialog| self.model.kit_index(dialog.kit))
            .map(|index| self.unsaved_tag_identities(index))
            .unwrap_or_default();
        let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() else {
            return;
        };
        // The check that was running has answered, whether or not its answer
        // is still wanted.
        if dialog.copy.checking_key.as_ref() == Some(key) {
            dialog.copy.checking = false;
            dialog.copy.checking_key = None;
        }
        // A check for a source or destination the user has since changed is
        // dropped: the window starts the one they want.
        if dialog.copy.checked_for.as_ref() != Some(key) {
            return;
        }
        dialog.copy.checking = false;
        match result {
            Ok(CopyCheck { items, references, included, chain, all }) => {
                let unsaved = items
                    .iter()
                    .map(|item| match &item.clash {
                        Clash::Differs { existing, .. } => {
                            unsaved_keys.contains(&key_identity(&file_entry_key(existing)))
                        }
                        _ => false,
                    })
                    .collect();
                dialog.copy.review = Some(CopyReview {
                    choices: vec![None; items.len()],
                    unsaved,
                    items,
                    apply_to_rest: false,
                    references,
                    included,
                    chain,
                    all,
                    lookups: Default::default(),
                });
            }
            Err(error) => {
                // The review on show was for the ticks and options before
                // this check. Kept, it would read as current and Port would
                // port the old plan.
                dialog.copy.review = None;
                dialog.error = Some(error);
            }
        }
    }

    /// Copy the reviewed tags in, on a worker.
    /// The kit's open tags with unsaved edits, by key identity.
    fn unsaved_tag_identities(&self, kit: usize) -> HashSet<String> {
        self.model.kits[kit]
            .parsed_tags
            .iter()
            .filter(|(_, document)| document.dirty.is_set())
            .map(|(key, _)| key_identity(key))
            .collect()
    }

    pub(in crate::app) fn begin_copy_import(&mut self) {
        if self.refuse_read_only_tag_import() {
            return;
        }
        let Some(dialog) = self.dialogs.get::<TagImportDialog>() else {
            return;
        };
        if dialog.copy.applying || !dialog.copy_review_is_current() {
            return;
        }
        let Some(kit) = self.model.kit_index(dialog.kit) else {
            return;
        };
        let review = dialog.copy.review.as_ref().expect("checked current above");
        // The window is not modal: a tag the review saw clean may have been
        // edited since. Replacing it would close its document and drop those
        // edits with no warning (its row did not say "unsaved"), so the port
        // waits for a fresh check instead.
        let unsaved_now = self.unsaved_tag_identities(kit);
        let edited_since = review.items.iter().enumerate().find_map(|(index, item)| {
            let Clash::Differs { existing, .. } = &item.clash else { return None };
            (review.choices.get(index) == Some(&Some(Choice::Replace))
                && !review.unsaved.get(index).copied().unwrap_or(false)
                && unsaved_now.contains(&key_identity(&file_entry_key(existing))))
            .then(|| item.target_rel.clone())
        });
        if let Some(target) = edited_since {
            if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
                dialog.error = Some(format!(
                    "{target} has unsaved changes made since the check. Check again to see what replacing it would lose."
                ));
            }
            return;
        }
        let root = dialog.target_tags_root.clone();
        let planned = match kit_import::plan(&review.items, &review.choices, TagNaming::of(Some(dialog.target_game)), &root) {
            Ok(planned) => planned,
            Err(error) => {
                if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
                    dialog.error = Some(error);
                }
                return;
            }
        };
        // What the review saw at each replaced path, to refuse if it changed.
        let reviewed: Vec<_> = review
            .items
            .iter()
            .map(|item| &item.clash)
            .filter_map(|clash| match clash {
                Clash::Differs { existing, existing_info, .. } => {
                    Some((existing.clone(), existing_info.clone()))
                }
                _ => None,
            })
            .collect();
        let groups: HashMap<PathBuf, u32> = review
            .items
            .iter()
            .map(|item| (item.source.clone(), item.group_tag))
            .collect();
        let game = self.model.kits[kit].source.as_ref().and_then(|source| source.game);
        let tags = self.model.kits[kit].source.as_ref().map(|source| source.tags.clone());
        let names = self.model.kits[kit].names.clone();
        let recovery = self.loose_recovery_context(kit);
        // A conversion ports what was converted, so the source must be as it
        // was then: a tag saved in it since would be ported from before.
        let converted_from = ConvertedFrom::of(dialog);
        let cancel = Arc::new(MergeControl::default());
        let job_cancel = cancel.clone();
        let progress_tx = self.tx.clone();
        // A new file operation: once it writes, the last import can no
        // longer be undone. Until then its Undo is set aside, to hand back if
        // this port writes nothing.
        let previous = self.import.undo.take();
        self.forget_import_undo();
        self.import.undo_held = previous;
        #[cfg(test)]
        let hold = self.dialogs.get_mut::<TagImportDialog>().and_then(|dialog| dialog.copy.hold.take());
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.copy.applying = true;
            dialog.copy.cancel = Some(cancel);
            dialog.error = None;
        }
        // The whole window locks while the tags are written, as for a folder
        // move: an edit, save or reload meanwhile would race the port.
        self.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind: crate::app::shell::LockKind::Port,
            label: PORT_LOCK_TITLE.to_owned(),
            phase: "Getting ready".to_owned(),
            progress: Some(0.0),
        });
        self.model.info("Porting tags");
        self.spawn_job(
            move || {
                #[cfg(test)]
                if let Some(hold) = hold {
                    hold.wait();
                }
                if let Some(changed) = converted_from.as_ref().and_then(ConvertedFrom::changed) {
                    return WorkerMessage::CopyImportFinished(Err(changed));
                }
                let mut result = apply_copy_import(
                    CopyTarget { root: &root, game, names: &names, recovery: &recovery },
                    planned,
                    &reviewed,
                    &groups,
                    &|| job_cancel.cancelled(),
                    &|phase, progress| {
                        let _ = progress_tx.send(WorkerMessage::FolderRefactorProgress(
                            FolderRefactorProgress {
                                kind: crate::app::shell::LockKind::Port,
                                label: PORT_LOCK_TITLE.to_owned(),
                                phase,
                                progress: Some(progress),
                            },
                        ));
                    },
                );
                if let (Ok(done), Some(tags)) = (&mut result, &tags) {
                    done.written = written_changes(tags, &done.landed, ChangeCause::Import);
                }
                WorkerMessage::CopyImportFinished(result)
            },
            |error| WorkerMessage::CopyImportFinished(Err(format!("The port crashed: {error}"))),
        );
    }

    pub(in crate::app) fn handle_copy_import_finished(
        &mut self,
        result: Result<CopyImportDone, String>,
        ctx: &egui::Context,
    ) {
        let held = self.import.undo_held.take();
        // Unlocked first: the kit refreshes below, which a lock refuses.
        if self
            .tag_ops
            .folder_refactor
            .as_ref()
            .is_some_and(|lock| lock.label == PORT_LOCK_TITLE)
        {
            self.tag_ops.folder_refactor = None;
        }
        let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() else {
            return;
        };
        dialog.copy.applying = false;
        dialog.copy.cancel = None;
        let mut done = match result {
            Ok(done) => done,
            Err(error) => {
                self.model.error(error.clone());
                dialog.error = Some(error);
                // Nothing of this port stayed, so the last one can still be
                // undone; another operation starting meanwhile dropped it.
                if let Some(held) = held
                    && self.import.undo.is_none()
                {
                    dialog.copy.can_undo = held.kit == dialog.kit;
                    self.import.undo = Some(held);
                }
                return;
            }
        };
        let journal = done.undo.take();
        // Still missing after the import: the review counted them.
        done.missing = dialog
            .copy
            .review
            .as_ref()
            .map_or(0, |review| review.references.missing.len());
        // Another game's tags are converted; the kit's own game's copied.
        let mut summary = done.summary(if dialog.is_copy() { "copied" } else { "converted" });
        // A conversion's tags that couldn't come.
        let include = dialog.copy.include_missing;
        match dialog.staged().map_or(0, |staged| staged.cant_port_rows(include).len()) {
            0 => {}
            left_out => {
                let _ = write!(summary, " \u{b7} {left_out} couldn't be ported");
            }
        }
        dialog.copy.landed = done
            .landed
            .iter()
            .cloned()
            .zip(done.landed_groups.iter().copied())
            .collect();
        dialog.copy.missing_after = done.missing;
        dialog.copy.fixed = None;
        self.model.info(format!("Ported tags: {summary}"));
        dialog.copy.summary = Some(summary.clone());
        // The review described the kit before the import; checking again for
        // the same source and destination would only show every tag as there.
        dialog.copy.review = None;
        let kit = dialog.kit;
        // A port that wrote nothing leaves the last one undoable, as a failed
        // one does, unless another operation dropped it meanwhile.
        let held = held.filter(|_| journal.is_none() && self.import.undo.is_none());
        dialog.copy.can_undo = journal.is_some() || held.as_ref().is_some_and(|held| held.kit == kit);
        let root = dialog.target_tags_root.clone();
        // Where the tags went: the destination folder, or for one tag the
        // folder it is in.
        let destination = dialog.copy_destination();
        let landing = if dialog.facts.as_ref().is_some_and(|facts| facts.is_folder) {
            destination
        } else {
            tag_path::parent(&destination).unwrap_or("").to_owned()
        };
        self.import.undo = journal
            .map(|journal| ImportUndo {
                kit,
                journal,
                recovery_batch: done.recovery_batch.take(),
                summary,
            })
            .or(held);
        self.import_landed(kit, std::mem::take(&mut done.written), ctx);
        self.reveal_imported(kit, &root, &landing, &done.landed, ctx);
        // A replaced tag open with unsaved edits closes, as its row said:
        // those edits were for the tag that is now in the recovery folder.
        // One without edits is read again, as any changed file is.
        if let Some(index) = self.model.kit_index(kit) {
            let replaced: HashSet<String> = done
                .replaced
                .iter()
                .map(|rel| key_identity(&file_entry_key(&root.join(tag_path::to_relative(rel)))))
                .collect();
            let closing: Vec<String> = self.model.kits[index]
                .parsed_tags
                .iter()
                .filter(|(key, document)| {
                    document.dirty.is_set() && replaced.contains(&key_identity(key))
                })
                .map(|(key, _)| key.clone())
                .collect();
            // In the kit ported into, which needn't be the focused one. Left
            // open, a later Save would write the old edits over the port.
            for key in closing {
                self.close_tab_in(index, &key);
            }
        }
    }
}

impl Baboon {
    /// After an import: open a folder tab at `landing` (a tag path in the
    /// kit at `root`), or bring forward the one already there, with what the
    /// import put there selected: its tags, and its folders that hold the
    /// rest. They are selected once the refreshed index lists them.
    pub(in crate::app) fn reveal_imported(
        &mut self,
        kit: KitId,
        root: &Path,
        landing: &str,
        landed: &[PathBuf],
        ctx: &egui::Context,
    ) {
        use crate::core::tag_key::path_identity;
        if landed.is_empty() || self.model.kits[self.model.active].id != kit {
            return;
        }
        let landing_path = root.join(tag_path::to_relative(landing));
        let wanted: HashSet<String> = landed
            .iter()
            .filter_map(|path| {
                let below = path.strip_prefix(&landing_path).ok()?;
                let first = below.components().next()?;
                let key = if below.components().count() == 1 {
                    file_entry_key(path)
                } else {
                    let folder = landing_path.join(first);
                    crate::app::browser::folder_pane_key(folder.strip_prefix(root).ok()?)
                };
                Some(key_identity(&key))
            })
            .collect();
        if wanted.is_empty() {
            return;
        }
        let label = if landing.is_empty() {
            "tags".to_owned()
        } else {
            tag_path::name(landing).to_owned()
        };
        let rel_path = tag_path::to_relative(landing);
        self.handle_browser_action(
            crate::app::browser::BrowserAction::OpenFolderBrowser {
                rel_path: rel_path.clone(),
                label,
                open_in_new_tab: false,
            },
            ctx.clone(),
        );
        if let Some(pane) = self.views[kit]
            .browser
            .folder_browsers
            .values_mut()
            .find(|pane| path_identity(&pane.rel_path) == path_identity(&rel_path))
        {
            // Only Flat view selects more than one row, so only it is handed
            // the ported tags. Left on a Tree view tab, they'd wait there and
            // replace the selection whenever it next went to Flat.
            if pane.mode == crate::app::browser::BrowserMode::Flat {
                pane.selection.clear();
                // The row clicked before the port is not part of what lands.
                pane.selected_tag = None;
                pane.select_when_listed = Some(wanted);
            }
        }
    }
}

/// What Fix Dependencies of Ported Tags did: a summary, or why it stopped
/// (saying what it had fixed by then); the log of every reference it changed
/// and what whoever shows one of the tags is told, kept either way since a
/// stopped run's fixes stay written; and the port's Undo, handed back with
/// the fixes in it.
pub(in crate::app) struct PortedFix {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) result: Result<String, String>,
    pub(in crate::app) log: Vec<String>,
    pub(in crate::app) written: Vec<ChangedTag>,
    pub(in crate::app) undo: Option<ImportUndo>,
}

impl Baboon {
    /// Port Tags' destination button: a folder of this kit becomes the
    /// destination.
    pub(in crate::app) fn choose_port_destination(&mut self) {
        let Some(dialog) = self.dialogs.get::<TagImportDialog>() else {
            return;
        };
        let root = dialog.target_tags_root.clone();
        let current = root.join(tag_path::to_relative(&dialog.copy_destination()));
        let start = if current.is_dir() { current } else { root };
        let Some(picked) = rfd::FileDialog::new()
            .set_title("Choose where the tags go")
            .set_directory(start)
            .pick_folder()
        else {
            return;
        };
        self.set_port_destination(&picked);
    }

    pub(in crate::app) fn set_port_destination(&mut self, picked: &Path) {
        let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() else {
            return;
        };
        if let Some(rel) = rel_within(picked, &dialog.target_tags_root) {
            dialog.destination_rel = rel;
            dialog.destination_touched = true;
            dialog.error = None;
            return;
        }
        // Port Tags brings tags into the kit it was opened in; to port into
        // another, it is opened there.
        dialog.error = Some(
            "That folder isn't in this kit. Choose a folder in its tags folder, or open \
             Port Tags in the kit you want the tags in."
                .to_owned(),
        );
    }

    /// Fix Dependencies of Ported Tags: point the ported tags' missing
    /// references at the one tag of the same name and type elsewhere in the
    /// kit, as Fix Tag Dependencies does for one tag. On a worker; the
    /// port's Undo takes it back too.
    pub(in crate::app) fn fix_ported_dependencies(&mut self) {
        let Some(dialog) = self.dialogs.get::<TagImportDialog>() else {
            return;
        };
        if dialog.copy.fixing || dialog.copy.landed.is_empty() {
            return;
        }
        let kit = dialog.kit;
        let landed = dialog.copy.landed.clone();
        let root = dialog.target_tags_root.clone();
        let Some(index) = self.model.kit_index(kit) else {
            return;
        };
        if self.refuse_read_only_edit(index) || self.refuse_fixing_name_references(index) {
            return;
        }
        // The window's own kit, which needn't be the focused one.
        let entries = match self.model.dependency_database_entries_in(index) {
            Ok(entries) => entries,
            Err(error) => {
                if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
                    dialog.error = Some(format!("Can't fix the dependencies yet: {error}"));
                }
                return;
            }
        };
        let names = self.model.kits[index].names.clone();
        let game = self.model.kits[index].source.as_ref().and_then(|source| source.game);
        let tags = self.model.kits[index].source.as_ref().map(|source| source.tags.clone());
        let undo = self.import.undo.take_if(|undo| undo.kit == kit);
        self.import.undo_lost = false;
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.copy.fixing = true;
            dialog.error = None;
        }
        self.model.info("Fixing the ported tags' dependencies");
        self.spawn_job(
            move || {
                // Built here, not on the UI thread: it walks every tag of
                // the kit, a stall on each click of a large one.
                let candidates =
                    crate::app::references::build_dependency_candidate_index(&entries, &names);
                drop(entries);
                let (mut done, rewritten) = fix_ported_dependencies_job(
                    kit, &landed, &root, &names, &candidates, game, undo,
                );
                if let Some(tags) = &tags {
                    done.written = written_changes(tags, &rewritten, ChangeCause::Import);
                }
                WorkerMessage::PortedDependenciesFixed(done)
            },
            move |error| {
                WorkerMessage::PortedDependenciesFixed(PortedFix {
                    kit,
                    result: Err(format!("Fixing the dependencies crashed: {error}")),
                    log: Vec::new(),
                    written: Vec::new(),
                    undo: None,
                })
            },
        );
    }

    pub(in crate::app) fn handle_ported_dependencies_fixed(
        &mut self,
        done: PortedFix,
        ctx: &egui::Context,
    ) {
        if let Some(undo) = done.undo
            && !self.import.undo_lost
            && self.import.undo.is_none()
        {
            self.import.undo = Some(undo);
        }
        let can_undo = self.import.undo.is_some();
        let lines = done.log;
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.copy.fixing = false;
            dialog.copy.can_undo = can_undo;
            match done.result {
                Ok(summary) => {
                    self.model.info(summary.clone());
                    dialog.copy.fixed = Some(summary);
                }
                Err(error) => {
                    self.model.error(error.clone());
                    dialog.error = Some(error);
                }
            }
        }
        if !lines.is_empty() {
            self.push_terminal_lines_in(done.kit, lines);
        }
        self.import_landed(done.kit, done.written, ctx);
    }
}

/// Fix each ported tag's references that don't resolve, where the kit has
/// exactly one tag of that name and type, keeping each rewritten tag's
/// original in the port's journal so its Undo still takes everything back.
/// The files it rewrote come back beside what it did.
fn fix_ported_dependencies_job(
    kit: KitId,
    landed: &[(PathBuf, u32)],
    root: &Path,
    names: &TagNameIndex,
    candidates: &HashMap<(u32, String), Vec<String>>,
    game: Option<GameId>,
    mut undo: Option<ImportUndo>,
) -> (PortedFix, Vec<PathBuf>) {
    // Changed since the port: undoing could no longer put it all back, so
    // this goes ahead without it.
    if undo.as_ref().is_some_and(|undo| undo.journal.changed_since().is_some()) {
        undo = None;
    }
    let definitions_root = locate_definitions_root();
    let schema = game
        .map(|game| crate::core::bundled::dependency_schema_path(&definitions_root, game.as_str()))
        .filter(|path| path.is_file());
    let (mut fixed, mut tags, mut unresolved, mut ambiguous) = (0, 0, 0, 0);
    let mut lines = Vec::new();
    let mut rewritten = Vec::new();
    let result = (|| -> Result<(), String> {
        for (path, group) in landed {
            if !path.is_file() {
                continue;
            }
            let mut tag = crate::core::source::read_tag_at_path(
                path,
                game,
                Some(&definitions_root),
                *group,
            )
            .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
            let report =
                crate::app::references::fix_tag_dependencies_in_tag(&mut tag, root, names, candidates);
            unresolved += report.unresolved;
            ambiguous += report.ambiguous;
            if report.fixed == 0 {
                continue;
            }
            lines.push(format!("{}:", path.display()));
            lines.extend(report.lines);
            if tag.classic_engine().is_none()
                && let Some(schema) = schema.as_deref()
            {
                tag.rebuild_dependency_list(schema).map_err(|e| {
                    format!("Could not rebuild dependencies for {}: {e}", path.display())
                })?;
            }
            if let Some(undo) = undo.as_mut() {
                undo.journal.will_modify(path)?;
            }
            crate::core::fs_atomic::save_tag(&tag, path)
                .map_err(|e| format!("Could not save {}: {e}", path.display()))?;
            rewritten.push(path.clone());
            fixed += report.fixed;
            tags += 1;
        }
        Ok(())
    })();
    if let Some(undo) = undo.as_mut() {
        undo.journal.settle();
    }
    let plural = |count: usize, one: &str, many: &str| {
        format!("{count} {}", if count == 1 { one } else { many })
    };
    // The tags fixed before a failure stay fixed (and journalled), so the
    // error says how far it got rather than reading as if nothing changed.
    let result = result.map_err(|error| stopped_fix_message(fixed, tags, &error));
    let result = result.map(|()| {
        let mut summary = if fixed == 0 {
            "No references could be fixed".to_owned()
        } else {
            format!(
                "Fixed {} in {}",
                plural(fixed, "reference", "references"),
                plural(tags, "tag", "tags")
            )
        };
        if unresolved > 0 {
            let _ = write!(summary, " \u{b7} {} with no tag of that name here",
                plural(unresolved, "reference", "references"));
        }
        if ambiguous > 0 {
            let _ = write!(summary, " \u{b7} {} with several to choose from",
                plural(ambiguous, "reference", "references"));
        }
        summary
    });
    (PortedFix { kit, result, log: lines, written: Vec::new(), undo }, rewritten)
}

/// The error of a Fix Dependencies run that stopped after fixing `fixed`
/// references in `tags` tags.
fn stopped_fix_message(fixed: usize, tags: usize, error: &str) -> String {
    if tags == 0 {
        return error.to_owned();
    }
    let plural = |count: usize, one: &str, many: &str| {
        format!("{count} {}", if count == 1 { one } else { many })
    };
    format!(
        "Fixed {} in {}, then stopped: {error}",
        plural(fixed, "reference", "references"),
        plural(tags, "tag", "tags")
    )
}

/// What a Port Tags check looks at: the picked file or folder, where in the
/// kit it goes, the kit and the roots a source can sit under, and the
/// review's choices so far. [`check_copy_import_job`] explains each.
struct CopyCheckRequest<'a> {
    picked: &'a Path,
    is_folder: bool,
    destination: &'a str,
    kit_root: &'a Path,
    known_roots: &'a [PathBuf],
    names: &'a TagNameIndex,
    game: Option<GameId>,
    include_missing: bool,
    place: IncludePlace,
    unconverted: Option<&'a super::port_convert::SourceCandidates>,
    left_out: &'a HashSet<String>,
    left_missing: &'a HashSet<String>,
}

/// Find the source's tags and what each meets in the kit, and the tags
/// they reference that the source has: ported too with `include_missing`,
/// where `place` says.
/// `unconverted` is a conversion's source kit, whose referenced tags count
/// as the source's before Include These has converted them. `left_out` are
/// the picked tags unticked on All Tags, and `left_missing` the missing ones
/// unticked under an Include option (identity keys of source paths): neither
/// is ported, and a ticked tag's references to them count as missing.
fn check_copy_import_job(
    request: &CopyCheckRequest<'_>,
    stop: &AtomicBool,
    source_scan: &std::sync::Mutex<Option<SourceScan>>,
) -> Result<CopyCheck, String> {
    let &CopyCheckRequest {
        picked,
        is_folder,
        destination,
        kit_root,
        known_roots,
        names,
        game,
        include_missing,
        place,
        unconverted,
        left_out,
        left_missing,
    } = request;
    let stopped = || stop.load(std::sync::atomic::Ordering::Relaxed);
    let naming = TagNaming::of(game);
    let layout = kit_import::source_layout(picked, known_roots);
    if path_within(&layout.picked, kit_root) || path_within(kit_root, &layout.picked) {
        return Err("These tags are already in this kit. Use Copy or Move to put them somewhere else in it.".into());
    }
    let files: Vec<PathBuf> = if is_folder {
        blam_tags::convert::walk_files(&layout.picked)
    } else {
        vec![layout.picked.clone()]
    };
    // Stopped before anything is read: a newer check took this one's place.
    if stopped() {
        return Err("Replaced by a newer check".into());
    }
    let scan_key = (
        layout.picked.clone(),
        layout.tags_root.clone(),
        kit_root.to_path_buf(),
        game,
        super::tags::files_stamp(&files),
    );
    let cached = source_scan.lock().ok().and_then(|scan| {
        scan.as_ref()
            .filter(|scan| scan.key == scan_key)
            .map(|scan| (scan.tags.clone(), scan.references.clone()))
    });
    let source = TagSource::LooseFolder {
        root: layout.tags_root.clone(),
        game,
        definitions_root: locate_definitions_root(),
    };
    let (scanned_tags, mut references) = match cached {
        Some(scanned) => scanned,
        None => {
            let mut scanned_tags = Vec::new();
            let mut references: HashMap<PathBuf, Vec<(u32, String)>> = HashMap::new();
            for file in files {
                // A newer check took this one's place: its answer would be dropped.
                if stopped() {
                    return Err("Replaced by a newer check".into());
                }
                // Files that aren't tags (a readme, the package's data files) are
                // left where they are.
                let Ok(Some(entry)) = loose_file_entry(&layout.tags_root, &file, names) else {
                    continue;
                };
                // A tag whose references can't be read is still copied; it just
                // has nothing to say about what is missing.
                let found = read_entry_dependencies(&source, &entry).unwrap_or_default();
                references.insert(
                    file.clone(),
                    found.into_iter().map(|found| (found.group_tag, found.rel_path)).collect(),
                );
                scanned_tags.push((file, entry.group_tag));
            }
            if let Ok(mut scan) = source_scan.lock() {
                *scan = Some(SourceScan {
                    key: scan_key,
                    tags: scanned_tags.clone(),
                    references: references.clone(),
                });
            }
            (scanned_tags, references)
        }
    };
    let mut tags = Vec::new();
    for (file, group_tag) in scanned_tags {
        let rel = file
            .strip_prefix(&layout.tags_root)
            .map(tag_path::relative_tag_path)
            .map_err(|_| format!("{} is outside its tags folder", file.display()))?;
        tags.push(SourceTag {
            source: file,
            rel,
            group_tag,
        });
    }
    if tags.is_empty() {
        return Err("There are no tags to port here".into());
    }
    let mut all: Vec<PickedTag> =
        tags.iter().map(|tag| PickedTag { rel: tag.rel.clone(), group_tag: tag.group_tag }).collect();
    all.sort_by_cached_key(|tag| crate::core::source::natural_key(&tag.rel));
    tags.retain(|tag| !left_out.contains(&key_identity(&tag.rel)));
    let from = if is_folder {
        layout.picked_rel()
    } else {
        naming.split(&layout.picked_rel()).0.to_owned()
    };
    if !is_folder && destination.is_empty() {
        return Err("Enter a destination path for the ported tag".into());
    }
    let mut items = kit_import::scan(tags, &from, destination, kit_root, &stopped)?;
    let exists = |root: &Path, path: &str| root.join(tag_path::to_relative(path)).is_file();
    // `path` carries the destination's extension; the unconverted source
    // may hold the tag under its own game's (`SourceCandidates`).
    let in_source = |path: &str| {
        exists(&layout.tags_root, path) || unconverted.is_some_and(|source| source.has(path, names))
    };
    let extension = |group| names.name_for(group).map(str::to_owned);
    let referenced = |items: &[Incoming], references: &HashMap<PathBuf, Vec<(u32, String)>>| {
        items
            .iter()
            .map(|item| references.get(&item.source).cloned().unwrap_or_default())
            .collect::<Vec<_>>()
    };
    // Kept as scanned: checking moves the tags under where they expect to
    // live, and Include These checks again from the start.
    let scanned = items.clone();
    let found = referenced(&items, &references);
    let mut check = kit_import::check_references(
        &mut items,
        naming,
        &found,
        extension,
        |path| exists(kit_root, path),
        in_source,
    );
    // The missing tags the source has, and the tags those reference, until
    // none is left: what Include These ports. It is worked out either way,
    // so the Missing References list shows the same tags under both options.
    let mut included = Vec::new();
    let mut chain = Vec::new();
    let mut direct: HashSet<String> = HashSet::new();
    for row in &check.missing {
        direct.insert(key_identity(&row.expected));
        chain.push(MissingRow {
            path: row.expected.clone(),
            in_source: row.in_source,
            direct: true,
            needed_by: row.needed_by.clone(),
        });
    }
    if check.expected_prefix.is_none() {
        let mut seen: HashSet<String> =
            scanned.iter().map(|item| key_identity(&item.rel)).collect();
        let mut needed: HashMap<String, Vec<String>> = HashMap::new();
        let mut queue: std::collections::VecDeque<String> = check
            .missing
            .iter()
            .filter(|row| row.in_source)
            .map(|row| row.expected.clone())
            .collect();
        let mut extra = Vec::new();
        while let Some(rel) = queue.pop_front() {
            // Worked out once per tag: it is asked of several sets below.
            let id = key_identity(&rel);
            if seen.contains(&id) {
                continue;
            }
            seen.insert(id.clone());
            // Unticked: listed, but neither brought nor followed further.
            if left_missing.contains(&id) || left_out.contains(&id) {
                if !direct.contains(&id) {
                    chain.push(MissingRow {
                        path: rel,
                        in_source: true,
                        direct: false,
                        needed_by: needed.remove(&id).unwrap_or_default(),
                    });
                }
                continue;
            }
            let file = layout.tags_root.join(tag_path::to_relative(&rel));
            let Ok(Some(entry)) = loose_file_entry(&layout.tags_root, &file, names) else {
                continue;
            };
            let found: Vec<(u32, String)> = read_entry_dependencies(&source, &entry)
                .unwrap_or_default()
                .into_iter()
                .map(|found| (found.group_tag, found.rel_path))
                .collect();
            for (group, path) in &found {
                let Some(ext) = extension(*group) else {
                    continue;
                };
                let wanted = naming.tag_path(path, &ext);
                if !seen.contains(&key_identity(&wanted))
                    && !exists(kit_root, &wanted)
                    && exists(&layout.tags_root, &wanted)
                {
                    let by = needed.entry(key_identity(&wanted)).or_default();
                    if !by.contains(&rel) {
                        by.push(rel.clone());
                    }
                    queue.push_back(wanted);
                }
            }
            references.insert(file.clone(), found);
            if !direct.contains(&id) {
                chain.push(MissingRow {
                    path: rel.clone(),
                    in_source: true,
                    direct: false,
                    needed_by: needed.remove(&id).unwrap_or_default(),
                });
            }
            extra.push(SourceTag {
                source: file,
                rel,
                group_tag: entry.group_tag,
            });
        }
        if !extra.is_empty() {
            // Beside the ported tags: the folder they came from, and where
            // it lands.
            let beside = (place == IncludePlace::Alongside && naming == TagNaming::Extension).then(|| {
                if is_folder {
                    (from.clone(), destination.to_owned())
                } else {
                    (
                        tag_path::parent(&from).unwrap_or_default().to_owned(),
                        tag_path::parent(destination).unwrap_or_default().to_owned(),
                    )
                }
            });
            let taken: HashSet<String> =
                scanned.iter().map(|item| key_identity(&item.target_rel)).collect();
            let extra = place_included(extra, beside.as_ref(), &taken, names, kit_root)?;
            let mut with = scanned;
            with.extend(extra.iter().cloned());
            with.sort_by_cached_key(|item| crate::core::source::natural_key(&item.target_rel));
            let found = referenced(&with, &references);
            let with_check = kit_import::check_references(
                &mut with,
                naming,
                &found,
                extension,
                |path| exists(kit_root, path),
                |path| exists(&layout.tags_root, path),
            );
            // What the brought-along tags need that the source hasn't got,
            // and the unticked ones, already listed: those take every tag
            // that needs them, which the walk above may not have reached.
            // Each listed row by its identity, so a missing reference finds
            // its row without re-deriving every row's identity each time.
            let mut listed_at: HashMap<String, usize> = HashMap::new();
            for (index, listed) in chain.iter().enumerate() {
                listed_at.entry(key_identity(&listed.path)).or_insert(index);
            }
            for row in &with_check.missing {
                let id = key_identity(&row.expected);
                if direct.contains(&id) {
                    continue;
                }
                if let Some(listed) = listed_at.get(&id).and_then(|&index| chain.get_mut(index)) {
                    for by in &row.needed_by {
                        if !listed.needed_by.contains(by) {
                            listed.needed_by.push(by.clone());
                        }
                    }
                } else {
                    listed_at.insert(id, chain.len());
                    chain.push(MissingRow {
                        path: row.expected.clone(),
                        in_source: row.in_source,
                        direct: false,
                        needed_by: row.needed_by.clone(),
                    });
                }
            }
            if include_missing {
                included = extra
                    .iter()
                    .map(|item| IncludedTag { from: item.rel.clone(), to: item.target_rel.clone() })
                    .collect();
                items = with;
                check = with_check;
            }
        }
    }
    for item in &items {
        naming.check_file(&item.target_rel, item.group_tag)?;
    }
    // A set lifted out of its tree (its tags expect to live under a folder
    // it doesn't have) has no tree around it to bring references from: what
    // the walk above would find at those paths isn't the source's. So none
    // counts as in the source, and Include isn't offered for something it
    // can't bring.
    if check.expected_prefix.is_some() {
        for row in &mut chain {
            row.in_source = false;
        }
    }
    // The tags the source has first, as Include These lists what it ports
    // above what is still missing.
    chain.sort_by_cached_key(|row| (!row.in_source, crate::core::source::natural_key(&row.path)));
    Ok(CopyCheck {
        items,
        references: check,
        included,
        chain,
        all,
    })
}

/// Where the tags an Include option brings land: at their paths in the
/// source, or with `beside` (the folder the ported tags came from, and
/// where it lands), beside the ported tags. There, a tag from inside that
/// folder lands where the folder does, and any other goes under it keeping
/// its own folders, less the ones it shares with that folder (see
/// [`alongside_path`]). Where two would then meet, or meet a tag already landing there (`taken`, as
/// identity keys), each keeps its whole path. Tags the game looks for by
/// path, its globals, stay at matching paths.
fn place_included(
    extra: Vec<SourceTag>,
    beside: Option<&(String, String)>,
    taken: &HashSet<String>,
    names: &TagNameIndex,
    kit_root: &Path,
) -> Result<Vec<Incoming>, String> {
    let Some((from, to)) = beside else {
        return kit_import::scan(extra, "", "", kit_root, &|| false);
    };
    let fixed = |tag: &SourceTag| names.name_for(tag.group_tag).is_some_and(stays_at_its_path);
    let from_key = key_identity(from);
    let within = |tag: &SourceTag| !from_key.is_empty() && tag_path::is_within(&key_identity(&tag.rel), &from_key);
    let (stay, moving): (Vec<_>, Vec<_>) = extra.into_iter().partition(fixed);
    let (inside, outside): (Vec<_>, Vec<_>) = moving.into_iter().partition(within);
    let mut placed = kit_import::scan(stay, "", "", kit_root, &|| false)?;
    placed.extend(kit_import::scan(inside, from, to, kit_root, &|| false)?);
    let mut taken = taken.clone();
    taken.extend(placed.iter().map(|item| key_identity(&item.target_rel)));
    // Each outside tag, and where it lands with the folders it shares with
    // the picked folder dropped.
    let shortened: Vec<(SourceTag, String)> = outside
        .into_iter()
        .map(|tag| {
            let lands = tag_path::join(to, &alongside_path(&tag.rel, from));
            (tag, lands)
        })
        .collect();
    let mut meeting: HashMap<String, usize> = HashMap::new();
    for (_, lands) in &shortened {
        *meeting.entry(key_identity(lands)).or_default() += 1;
    }
    for (tag, lands) in shortened {
        let key = key_identity(&lands);
        let landed = if meeting[&key] > 1 || taken.contains(&key) {
            // Two would meet: each keeps its whole path. That path can be
            // taken too (an outside tag at the source root keeps no folders,
            // so its whole path is where it would have landed), and two
            // tags on one target would have the later replace the earlier.
            let rel = tag.rel.clone();
            let landed = kit_import::scan(vec![tag], "", to, kit_root, &|| false)?;
            if let Some(clash) = landed.iter().find(|item| taken.contains(&key_identity(&item.target_rel))) {
                return Err(format!(
                    "{rel} cannot be included alongside: {} is already taken by another tag being ported",
                    clash.target_rel
                ));
            }
            landed
        } else {
            // Ported as a single tag, from its own path to `lands`.
            let stem = tag_path::without_extension(&tag.rel).to_owned();
            let target = tag_path::without_extension(&lands).to_owned();
            kit_import::scan(vec![tag], &stem, &target, kit_root, &|| false)?
        };
        taken.extend(landed.iter().map(|item| key_identity(&item.target_rel)));
        placed.extend(landed);
    }
    placed.sort_by_cached_key(|item| crate::core::source::natural_key(&item.target_rel));
    Ok(placed)
}

/// Whether tags of group `name` are found by the game at a path of its own
/// making, so Include Alongside leaves them at matching paths: globals, and
/// the shader templates Halo 3 on names after a shader's options
/// (`shaders\shader_templates\_0_1_0_2_1_0_5_3_0_0`) with their compiled
/// pixel and vertex shaders, and the render method definitions those
/// template paths are made from.
fn stays_at_its_path(name: &str) -> bool {
    name.contains("globals")
        || matches!(
            name,
            "render_method_template" | "render_method_definition" | "pixel_shader" | "vertex_shader"
        )
}

/// Tag path `rel` beside folder `folder`, less the folders it shares with
/// it: the leading ones (`objects\characters\shared\fur.bitmap` beside
/// `objects\characters\brute` is `shared\fur.bitmap`), or, when even the
/// top folder differs, the ones after it (`effects\characters\brute\hit.effect`
/// is `effects\hit.effect`).
fn alongside_path(rel: &str, folder: &str) -> String {
    let (folders, name) = match rel.rsplit_once(tag_path::SEPARATOR) {
        Some((folders, name)) => (folders.split(tag_path::SEPARATOR).collect::<Vec<_>>(), name),
        None => (Vec::new(), rel),
    };
    let picked: Vec<&str> = folder.split(tag_path::SEPARATOR).filter(|part| !part.is_empty()).collect();
    let shared = |mine: &[&str], theirs: &[&str]| {
        mine.iter()
            .zip(theirs)
            .take_while(|(mine, theirs)| key_identity(mine) == key_identity(theirs))
            .count()
    };
    let kept: Vec<&str> = match shared(&folders, &picked) {
        0 if !folders.is_empty() && !picked.is_empty() => {
            let after = shared(&folders[1..], &picked[1..]);
            std::iter::once(folders[0]).chain(folders[1 + after..].iter().copied()).collect()
        }
        leading => folders[leading..].to_vec(),
    };
    kept.into_iter().chain(std::iter::once(name)).collect::<Vec<_>>().join(&tag_path::SEPARATOR.to_string())
}

/// The kit a port copies into: its tags folder, its game, the names of its
/// groups, and where the journal that can undo the copy is kept (or why there
/// is none).
#[derive(Clone, Copy)]
struct CopyTarget<'a> {
    root: &'a Path,
    game: Option<GameId>,
    names: &'a TagNameIndex,
    recovery: &'a Result<(PathBuf, RecoveryOrigin), String>,
}

/// Copy the planned tags in and fix the references between them for where
/// they landed, all in one journal: a failure or `cancelled` puts the kit
/// back as it was. The journal is kept afterwards, for Undo Import.
/// `progress` hears what it is doing and how far through it is, from 0 to 1.
fn apply_copy_import(
    target: CopyTarget<'_>,
    planned: kit_import::ImportPlan,
    reviewed: &[(PathBuf, disk::Fingerprint)],
    groups: &HashMap<PathBuf, u32>,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(String, f32),
) -> Result<CopyImportDone, String> {
    let CopyTarget { root, game, names, recovery } = target;
    let naming = TagNaming::of(game);
    for (path, info) in reviewed {
        if !disk::fingerprint(path).is_ok_and(|now| now.same_contents(info)) {
            return Err(format!(
                "{} changed after the review. Nothing was ported; check the tags again.",
                path.display()
            ));
        }
    }
    // References naming a tag of the set where it was are pointed at where it
    // landed. References to anything else are left as they are.
    let rewrites: HashMap<(u32, String), String> = planned
        .landed
        .iter()
        .filter_map(|(group, from, to)| {
            let from = naming.reference(from);
            let to = naming.reference(to);
            (key_identity(from) != key_identity(to))
                .then(|| ((*group, from.to_ascii_lowercase()), to.to_owned()))
        })
        .collect();
    // One path may stand for tags of several groups.
    let needles: BTreeSet<&str> =
        rewrites.keys().map(|(_, from)| from.as_str()).filter(|from| !from.is_empty()).collect();
    let needles: Vec<&str> = needles.into_iter().collect();
    let definitions_root = locate_definitions_root();
    let schema = game
        .map(|game| crate::core::bundled::dependency_schema_path(&definitions_root, game.as_str()))
        .filter(|path| path.is_file());

    let mut transaction = Transaction::for_kit(root)?;
    let mut recovery_tree: Option<PathBuf> = None;
    let mut references_fixed = 0;
    let total = planned.plan.files.len();
    // Copying is the first half of the bar when references are fixed after.
    let copy_share = if needles.is_empty() { 1.0 } else { 0.5 };
    let tags = |count: usize| if count == 1 { "tag" } else { "tags" };
    // Whole percents only, so a big port doesn't flood the window.
    let reported = std::cell::Cell::new(None::<(bool, u32)>);
    let report = |fixing: bool, done: usize| {
        let share = done as f32 / total.max(1) as f32;
        let fraction = if fixing { copy_share + (1.0 - copy_share) * share } else { copy_share * share };
        let step = (fixing, (fraction * 100.0) as u32);
        if reported.get() == Some(step) {
            return;
        }
        reported.set(Some(step));
        let phase = if fixing {
            format!("Fixing references: {done} of {total} {}", tags(total))
        } else {
            format!("Copying {done} of {total} {}", tags(total))
        };
        progress(phase, fraction);
    };
    // The copy checks for Cancel before each file, so counting the checks
    // counts the files.
    let copied = std::cell::Cell::new(0usize);
    let copy_cancelled = || {
        report(false, copied.get().min(total));
        copied.set(copied.get() + 1);
        cancelled()
    };
    let applied = (|| {
        transaction.apply_cancellable(
            &planned.plan,
            |path| {
                // One recovery batch for the whole import.
                if recovery_tree.is_none() {
                    let (base, origin) = recovery.as_ref().map_err(Clone::clone)?;
                    recovery::prepare_custom_location(
                        &crate::core::storage::data_path("deleted-tags"),
                        base,
                    )?;
                    let relative: Vec<PathBuf> =
                        planned.replaced.iter().map(|rel| tag_path::to_relative(rel)).collect();
                    recovery_tree = Some(recovery::prepare_batch_paths(
                        base,
                        origin,
                        &relative,
                        "replaced by Port Tags",
                        recovery::now_secs(),
                    )?);
                }
                let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
                let saved = recovery_tree.as_ref().expect("prepared above").join(relative);
                fs::create_dir_all(saved.parent().ok_or("Invalid recovery path")?)
                    .map_err(|e| format!("Could not create a recovery folder: {e}"))?;
                disk::copy_backup(path, &saved)
            },
            &copy_cancelled,
        )?;
        report(false, total);
        // The copies are read as the kit reads its own tags.
        let kit = TagSource::LooseFolder {
            root: root.to_path_buf(),
            game,
            definitions_root,
        };
        let copy_of = |file: &disk::PlannedFile| {
            let group = groups.get(&file.source).copied()?;
            let relative = file.target.strip_prefix(root).unwrap_or(&file.target);
            Some(TagEntry {
                key: file_entry_key(&file.target),
                display_path: tag_path::relative_tag_path(relative),
                group_tag: group,
                group_name: crate::core::source::indexed_group_name(names, group),
                location: TagEntryLocation::LooseFile(file.target.clone()),
            })
        };
        for file in &planned.plan.files {
            if naming == TagNaming::GroupFolder
                && file.source.file_name() != file.target.file_name()
                && let Some(copy) = copy_of(file)
            {
                transaction.will_modify(&file.target)?;
                crate::app::tag_ops::refactor::take_file_name(&kit, &copy, &file.source)?;
            }
        }
        if needles.is_empty() {
            return Ok(());
        }
        for (done, file) in planned.plan.files.iter().enumerate() {
            report(true, done);
            if cancelled() {
                return Err("Cancelled".to_owned());
            }
            let Some(copy) = copy_of(file) else {
                continue;
            };
            let Some(mut tag) = read_entry_if_it_names(&kit, &copy, &needles)
                .map_err(|e| format!("Could not read {}: {e:#}", file.target.display()))?
            else {
                continue;
            };
            let (changed, rebuild_error) =
                rewrite_references_and_dependencies(&mut tag, &rewrites, schema.as_deref())
                    .map_err(|e| format!("Could not rewrite {}: {e}", file.target.display()))?;
            if changed == 0 {
                continue;
            }
            if let Some(e) = rebuild_error {
                return Err(format!(
                    "Could not rebuild dependencies for {}: {e}",
                    file.target.display()
                ));
            }
            transaction.will_modify(&file.target)?;
            crate::core::fs_atomic::save_tag(&tag, &file.target)
                .map_err(|e| format!("Could not save {}: {e}", file.target.display()))?;
            references_fixed += changed;
        }
        Ok(())
    })();
    if let Err(error) = applied {
        let cancelled_by_user = cancelled();
        let message = transaction.rollback(if cancelled_by_user {
            "Port cancelled"
        } else {
            error.as_str()
        });
        let (message, restored) = port_rollback_message(&message, cancelled_by_user);
        // A rolled-back import replaced nothing for good, so there is nothing
        // to keep in the recovery folder. One that could not put everything
        // back keeps it: those copies are the way back.
        if restored && let Some(tree) = recovery_tree.as_ref().and_then(|tree| tree.parent()) {
            let _ = fs::remove_dir_all(tree);
        }
        return Err(message);
    }
    let (landed, landed_groups) = planned
        .plan
        .files
        .iter()
        .filter_map(|file| Some((file.target.clone(), *groups.get(&file.source)?)))
        .unzip();
    // Every clash skipped and the rest already here: nothing was written, so
    // there is nothing to undo, and the last port's Undo is handed back.
    let undo = if planned.plan.files.is_empty() && references_fixed == 0 {
        transaction.commit();
        None
    } else {
        Some(transaction.commit_undoable())
    };
    Ok(CopyImportDone {
        landed,
        landed_groups,
        copied: planned.plan.files.len(),
        replaced: planned.replaced,
        identical: planned.identical,
        skipped: planned.skipped,
        references_fixed,
        missing: 0,
        undo,
        recovery_batch: recovery_tree.as_ref().and_then(|tree| tree.parent()).map(Path::to_path_buf),
        written: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::*;

    const RENDER: &str = "objects\\props\\crate.render_model";
    const MODEL: &str = "objects\\props\\crate.model";

    /// A source kit holding a render model and a model that references it,
    /// plus a model referencing a render model only the destination has.
    fn source_kit() -> LooseKit {
        let kit = LooseKit::new("import-source", "halo3_mcc");
        let mode = group_tag("halo3_mcc", "render_model");
        kit.write_mcc("objects\\props\\crate", "render_model", |_| {});
        kit.write_mcc("objects\\props\\crate", "model", |tag| {
            set_reference(tag, "render model", mode, "objects\\props\\crate");
        });
        kit.write_mcc("objects\\props\\stocky", "model", |tag| {
            set_reference(tag, "render model", mode, "levels\\stock\\stock");
        });
        kit
    }

    /// A destination kit with the stock render model the source refers to.
    fn destination_kit() -> LooseKit {
        let kit = LooseKit::new("import-destination", "halo3_mcc");
        kit.write_mcc("levels\\stock\\stock", "render_model", |_| {});
        kit
    }

    fn render_reference(kit: &LooseKit, rel: &str) -> Option<String> {
        reference_of(&TagFile::read(kit.path(rel)).unwrap(), "render model")
    }

    fn dialog(app: &Baboon) -> &TagImportDialog {
        app.dialogs.get::<TagImportDialog>().expect("Import Tags is open")
    }

    fn dialog_mut(app: &mut Baboon) -> &mut TagImportDialog {
        app.dialogs.get_mut::<TagImportDialog>().expect("Import Tags is open")
    }

    /// Open Import Tags on `destination`, pick `picked`, and wait for the
    /// review. `to` overrides the suggested destination.
    fn review(
        app: &mut Baboon,
        source: &LooseKit,
        destination: &LooseKit,
        picked: &Path,
        to: Option<&str>,
    ) {
        // Installed once: installing again would drop its open documents.
        if app.model.source().is_none() {
            destination.install(app);
        }
        crate::app::kits::detect::configure_standard_kit(&mut app.model.prefs, source.game_id(), &source.root);
        app.open_port_tags_dialog(None);
        dialog_mut(app).source_input = picked.display().to_string();
        app.resolve_import_source(&ctx());
        pump_until(app, "the source to resolve", |app| !dialog(app).resolving);
        assert!(dialog(app).is_copy(), "{}", dialog(app).source_game_note);
        if let Some(to) = to {
            let dialog = dialog_mut(app);
            dialog.destination_rel = to.to_owned();
            dialog.destination_touched = true;
        }
        app.check_copy_import();
        pump_until(app, "the review", |app| {
            !dialog(app).copy.checking
        });
        assert_eq!(dialog(app).error, None);
        assert!(dialog(app).copy_review_is_current());
    }

    fn import(app: &mut Baboon) {
        app.begin_tag_import();
        pump_until(app, "the import", |app| !dialog(app).copy.applying);
    }

    fn choose_all(app: &mut Baboon, choice: Choice) {
        let review = dialog_mut(app).copy.review.as_mut().unwrap();
        for index in 0..review.items.len() {
            review.choose(index, choice);
        }
    }

    #[test]
    fn a_same_game_folder_lands_where_its_own_kit_has_it() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        assert_eq!(dialog(&app).destination_rel, "objects\\props");
        assert_eq!(dialog(&app).copy.review.as_ref().unwrap().new_tags(), 3);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert_eq!(
            dialog(&app).copy.summary.as_deref(),
            Some("3 copied"),
        );
        for rel in [RENDER, MODEL, "objects\\props\\stocky.model"] {
            assert_eq!(fs::read(destination.path(rel)).unwrap(), fs::read(source.path(rel)).unwrap());
        }
    }

    /// The whole app locks while the tags are written, as for a folder move,
    /// and unlocks once they've landed.
    #[test]
    fn a_port_locks_the_app_until_its_tags_land() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        app.begin_tag_import();
        assert!(
            app.tag_ops.folder_refactor.as_ref().is_some_and(|lock| lock.label == PORT_LOCK_TITLE),
            "locked while porting"
        );
        assert!(dialog(&app).copy.cancel.is_some(), "the lock has a Cancel");
        pump_until(&mut app, "the import", |app| !dialog(app).copy.applying);
        assert!(app.tag_ops.folder_refactor.is_none(), "unlocked once the tags landed");
        assert_eq!(dialog(&app).copy.summary.as_deref(), Some("3 copied"));
    }

    /// A check a newer one replaced stops instead of walking the source.
    #[test]
    fn a_check_a_newer_one_replaced_stops_before_reading_the_source() {
        let (source, destination) = (source_kit(), destination_kit());
        let layout = kit_import::source_layout(&source.path("objects\\props"), std::slice::from_ref(&source.root));
        let names = source.names();
        let checked = check_copy_import_job(
            &CopyCheckRequest {
                picked: &layout.picked,
                is_folder: true,
                destination: "objects\\props",
                kit_root: &destination.root,
                known_roots: std::slice::from_ref(&source.root),
                names: &names,
                game: Some(GameId::Halo3),
                include_missing: false,
                place: IncludePlace::Matching,
                unconverted: None,
                left_out: &HashSet::new(),
                left_missing: &HashSet::new(),
            },
            &AtomicBool::new(true),
            &std::sync::Mutex::new(None),
        );
        assert!(checked.is_err_and(|error| error.contains("newer check")));
    }

    /// Cancel on the lock stops the port, takes out what it copied, and
    /// unlocks.
    #[test]
    fn cancelling_from_the_lock_unlocks_with_nothing_ported() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        let hold = Arc::new(std::sync::Barrier::new(2));
        app.dialogs.get_mut::<TagImportDialog>().unwrap().copy.hold = Some(hold.clone());
        app.begin_tag_import();
        // Before the worker gets to its first tag.
        dialog(&app).copy.cancel.as_ref().unwrap().cancel();
        hold.wait();
        pump_until(&mut app, "the import", |app| !dialog(app).copy.applying);
        assert!(app.tag_ops.folder_refactor.is_none());
        assert!(dialog(&app).error.as_deref().is_some_and(|error| error.contains("cancelled")));
        assert!(dialog(&app).copy.summary.is_none(), "Port Tags comes back to try again");
        assert!(!destination.path("objects").exists());
    }

    /// A tick or an option starts a new check of the same files, which
    /// reuses the last one's reading of them rather than reading every tag
    /// again; a file that changed is read again.
    #[test]
    fn a_second_check_of_the_same_files_reuses_their_scan() {
        // An empty kit, so stocky's reference to `levels\\stock\\stock` is missing.
        let (source, destination) = (source_kit(), LooseKit::new("import-empty", "halo3_mcc"));
        let layout = kit_import::source_layout(&source.path("objects\\props"), std::slice::from_ref(&source.root));
        let names = source.names();
        let scan = std::sync::Mutex::new(None);
        let check = |left_out: &HashSet<String>| {
            check_copy_import_job(
                &CopyCheckRequest {
                    picked: &layout.picked,
                    is_folder: true,
                    destination: "objects\\props",
                    kit_root: &destination.root,
                    known_roots: std::slice::from_ref(&source.root),
                    names: &names,
                    game: Some(GameId::Halo3),
                    include_missing: false,
                    place: IncludePlace::Matching,
                    unconverted: None,
                    left_out,
                    left_missing: &HashSet::new(),
                },
                &AtomicBool::new(false),
                &scan,
            )
            .unwrap()
        };
        let first = check(&HashSet::new());
        assert!(!first.references.missing.is_empty(), "the scan found stocky's reference");
        let read = scan.lock().unwrap().as_ref().map(|scan| scan.key.clone()).expect("the scan is kept");
        // Forget what the scan found: a check that reused it finds nothing
        // referenced, so it reads as the scan rather than the files.
        if let Some(scan) = scan.lock().unwrap().as_mut() {
            scan.references.clear();
        }
        let ticked = HashSet::from([key_identity("objects\\props\\crate.model")]);
        let second = check(&ticked);
        assert_eq!(scan.lock().unwrap().as_ref().unwrap().key, read, "the same files, the same scan");
        assert!(second.items.len() < first.items.len(), "the tick still filters");
        assert!(second.references.missing.is_empty(), "the kept scan was used");
        // A changed file is read again.
        std::fs::write(source.path("objects\\props\\stocky.model"), b"changed").unwrap();
        check(&HashSet::new());
        assert_ne!(scan.lock().unwrap().as_ref().unwrap().key, read);
    }

    /// The port tells the lock how far it has got: copying first, then
    /// fixing the references between the tags, up to the whole.
    #[test]
    fn a_port_reports_its_progress_up_to_the_whole() {
        let (source, destination) = (source_kit(), destination_kit());
        let layout = kit_import::source_layout(&source.path("objects\\props"), std::slice::from_ref(&source.root));
        let names = source.names();
        let items = check_copy_import_job(
            &CopyCheckRequest {
                picked: &layout.picked,
                is_folder: true,
                destination: "mods\\props",
                kit_root: &destination.root,
                known_roots: std::slice::from_ref(&source.root),
                names: &names,
                game: Some(GameId::Halo3),
                include_missing: false,
                place: IncludePlace::Matching,
                unconverted: None,
                left_out: &HashSet::new(),
                left_missing: &HashSet::new(),
            },
            &AtomicBool::new(false),
            &std::sync::Mutex::new(None),
        )
        .unwrap()
        .items;
        let choices = vec![None; items.len()];
        let planned = kit_import::plan(&items, &choices, TagNaming::Extension, &destination.root).unwrap();
        let groups = items.iter().map(|item| (item.source.clone(), item.group_tag)).collect();
        let heard = std::cell::RefCell::new(Vec::new());
        apply_copy_import(
            CopyTarget {
                root: &destination.root,
                game: Some(GameId::Halo3),
                names: &names,
                recovery: &Err("no recovery needed".into()),
            },
            planned,
            &[],
            &groups,
            &|| false,
            &|phase, progress| heard.borrow_mut().push((phase, progress)),
        )
        .unwrap();
        let heard = heard.into_inner();
        assert!(heard.windows(2).all(|pair| pair[0].1 <= pair[1].1), "never goes back: {heard:?}");
        assert_eq!(heard.first().map(|(phase, _)| phase.as_str()), Some("Copying 0 of 3 tags"));
        assert!(heard.iter().any(|(phase, progress)| phase == "Copying 3 of 3 tags" && *progress == 0.5));
        assert!(heard.iter().any(|(phase, _)| phase.starts_with("Fixing references")), "{heard:?}");
    }

    #[test]
    fn landing_elsewhere_points_the_set_at_its_new_home_and_leaves_stock_references() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), Some("mods\\props"));
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert_eq!(
            render_reference(&destination, "mods\\props\\crate.model").as_deref(),
            Some("mods\\props\\crate")
        );
        assert_eq!(
            render_reference(&destination, "mods\\props\\stocky.model").as_deref(),
            Some("levels\\stock\\stock")
        );
        // The source is never touched.
        assert_eq!(render_reference(&source, MODEL).as_deref(), Some("objects\\props\\crate"));
    }

    #[test]
    fn a_clash_waits_for_an_answer_and_keep_both_takes_a_numbered_name() {
        let (source, destination) = (source_kit(), destination_kit());
        fs::create_dir_all(destination.path("objects\\props")).unwrap();
        fs::write(destination.path(RENDER), b"the kit's own crate").unwrap();
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        {
            let review = dialog(&app).copy.review.as_ref().unwrap();
            assert_eq!((review.clashes(), review.unanswered()), (1, 1));
        }
        // Nothing is chosen for the user, so Import does nothing yet.
        app.begin_tag_import();
        assert!(!dialog(&app).copy.applying);
        assert!(!destination.path(MODEL).exists());

        choose_all(&mut app, Choice::KeepBoth);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert_eq!(fs::read(destination.path(RENDER)).unwrap(), b"the kit's own crate");
        assert_eq!(
            fs::read(destination.path("objects\\props\\crate_2.render_model")).unwrap(),
            fs::read(source.path(RENDER)).unwrap()
        );
        assert_eq!(
            render_reference(&destination, MODEL).as_deref(),
            Some("objects\\props\\crate_2")
        );
    }

    #[test]
    fn replacing_keeps_the_old_tag_and_closes_its_unsaved_tab() {
        let (source, destination) = (source_kit(), destination_kit());
        destination.write_mcc("objects\\props\\crate", "model", |_| {});
        let old = fs::read(destination.path(MODEL)).unwrap();
        let mut app = app();
        destination.install(&mut app);
        let key = destination.open(&mut app, MODEL);
        app.model.kits[app.model.active]
            .parsed_tags
            .get_mut(&key)
            .unwrap()
            .test_touch();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        let flagged = {
            let review = dialog(&app).copy.review.as_ref().unwrap();
            review
                .items
                .iter()
                .zip(&review.unsaved)
                .filter(|(_, unsaved)| **unsaved)
                .map(|(item, _)| item.target_rel.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(flagged, vec![MODEL.to_owned()]);
        choose_all(&mut app, Choice::Replace);
        // Another kit is focused while the port runs: the tab still closes,
        // or a later Save would write the old edits over the ported tag.
        let ported_into = app.model.active;
        app.add_kit();
        assert_ne!(app.model.active, ported_into);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert!(dialog(&app).copy.summary.as_deref().unwrap().contains("1 replaced"));
        assert_eq!(fs::read(destination.path(MODEL)).unwrap(), fs::read(source.path(MODEL)).unwrap());
        let kit = &app.model.kits[ported_into];
        assert!(!kit.open_tabs.iter().any(|open| key_identity(open) == key_identity(&key)));
        assert!(!kit.parsed_tags.contains_key(&key), "and its edits are gone");
        let preserved = walkdir::WalkDir::new(crate::core::storage::data_path("deleted-tags"))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() == "crate.model")
            .any(|entry| fs::read(entry.path()).is_ok_and(|bytes| bytes == old));
        assert!(preserved, "the replaced tag is in the recovery folder");
    }

    /// A tag edited after the review saw it clean is not replaced: its row never
    /// warned about unsaved changes, and the port would have closed its document
    /// and dropped the edits. The port waits for a fresh check.
    #[test]
    fn a_tag_edited_after_the_check_is_not_replaced_without_a_fresh_one() {
        let (source, destination) = (source_kit(), destination_kit());
        destination.write_mcc("objects\\props\\crate", "model", |_| {});
        let old = fs::read(destination.path(MODEL)).unwrap();
        let mut app = app();
        destination.install(&mut app);
        let key = destination.open(&mut app, MODEL);
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        assert!(dialog(&app).copy.review.as_ref().unwrap().unsaved.iter().all(|unsaved| !unsaved));
        choose_all(&mut app, Choice::Replace);
        // Edited after the review saw it clean.
        app.model.kits[app.model.active].parsed_tags.get_mut(&key).unwrap().test_touch();
        import(&mut app);
        let error = dialog(&app).error.clone().unwrap_or_default();
        assert!(error.contains("unsaved changes made since the check"), "{error:?}");
        assert_eq!(fs::read(destination.path(MODEL)).unwrap(), old, "the edited tag was replaced");
        assert!(app.model.kits[app.model.active].parsed_tags[&key].dirty.is_set(), "and its edits were dropped");
    }

    /// A check whose key was reset while it ran (as staging a conversion
    /// does) still ends the checking, so the window can start the next one.
    #[test]
    fn a_check_whose_key_was_reset_while_running_does_not_leave_the_window_checking() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        dialog_mut(&mut app).copy.checked_for = None;
        app.check_copy_import();
        assert!(dialog(&app).copy.checking);
        dialog_mut(&mut app).copy.checked_for = None;
        pump_until(&mut app, "the dropped check", |app| !dialog(app).copy.checking);
        assert!(dialog(&app).copy_check_wanted(), "a fresh check is wanted again");
    }

    /// A failed recheck takes the old review off: it was for other ticks or
    /// options, and Port would otherwise port it.
    #[test]
    fn a_failed_recheck_leaves_no_review_to_port() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        let key = dialog(&app).copy_key();
        app.handle_copy_import_checked(&key, Err("the source could not be read".to_owned()));
        assert!(dialog(&app).copy.review.is_none());
        assert!(!dialog(&app).copy_review_is_current());
        assert_eq!(dialog(&app).error.as_deref(), Some("the source could not be read"));
    }

    #[test]
    fn a_cancelled_port_whose_rollback_failed_says_so_and_keeps_the_copies() {
        let (message, restored) = port_rollback_message(
            "Port cancelled; could not restore: a.model: denied. Rollback copies retained at J",
            true,
        );
        assert!(!restored);
        assert!(message.contains("could not restore") && message.contains("retained at J"), "{message}");
        let (message, restored) =
            port_rollback_message("Port cancelled; changes rolled back. Recovery copies were retained.", true);
        assert!(restored);
        assert_eq!(message, "Port cancelled; nothing was ported");
        let (message, restored) =
            port_rollback_message("Disk full; changes rolled back. Recovery copies were retained.", false);
        assert!(restored);
        assert_eq!(message, "Disk full; changes rolled back. Nothing was ported.");
    }

    #[test]
    fn tags_already_in_this_kit_are_refused() {
        let destination = destination_kit();
        let mut app = app();
        destination.install(&mut app);
        app.open_port_tags_dialog(None);
        dialog_mut(&mut app).source_input = destination.path("levels").display().to_string();
        app.resolve_import_source(&ctx());
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        dialog_mut(&mut app).source_game = destination.game_id();
        app.check_copy_import();
        pump_until(&mut app, "the review", |app| !dialog(app).copy.checking);
        assert!(dialog(&app).error.as_deref().unwrap().contains("already in this kit"));
    }

    #[test]
    fn cancelling_part_way_takes_out_what_was_copied() {
        let (source, destination) = (source_kit(), destination_kit());
        let layout = kit_import::source_layout(&source.path("objects\\props"), std::slice::from_ref(&source.root));
        let names = source.names();
        let items = check_copy_import_job(
            &CopyCheckRequest {
                picked: &layout.picked,
                is_folder: true,
                destination: "objects\\props",
                kit_root: &destination.root,
                known_roots: std::slice::from_ref(&source.root),
                names: &names,
                game: Some(GameId::Halo3),
                include_missing: false,
                place: IncludePlace::Matching,
                unconverted: None,
                left_out: &HashSet::new(),
                left_missing: &HashSet::new(),
            },
            &AtomicBool::new(false),
            &std::sync::Mutex::new(None),
        )
        .unwrap()
        .items;
        let choices = vec![None; items.len()];
        let planned = kit_import::plan(&items, &choices, TagNaming::Extension, &destination.root).unwrap();
        let groups = items.iter().map(|item| (item.source.clone(), item.group_tag)).collect();
        let calls = std::cell::Cell::new(0);
        let error = apply_copy_import(
            CopyTarget {
                root: &destination.root,
                game: Some(GameId::Halo3),
                names: &names,
                recovery: &Err("no recovery needed".into()),
            },
            planned,
            &[],
            &groups,
            // Let the first tag through, then cancel.
            &|| {
                calls.set(calls.get() + 1);
                calls.get() > 1
            },
            &|_, _| {},
        )
        .err()
        .unwrap();
        assert!(error.contains("cancelled"), "{error}");
        assert!(!destination.path("objects").exists(), "the copied tag and its folders are gone");
        assert!(destination.path("levels\\stock\\stock.render_model").exists());
    }

    #[test]
    fn references_neither_the_set_nor_the_kit_has_are_listed_and_counted() {
        let (source, destination) = (source_kit(), destination_kit());
        let mode = group_tag("halo3_mcc", "render_model");
        source.write_mcc("objects\\shared\\shared", "render_model", |_| {});
        source.write_mcc("objects\\props\\needy", "model", |tag| {
            set_reference(tag, "render model", mode, "objects\\shared\\shared");
        });
        source.write_mcc("objects\\props\\lost", "model", |tag| {
            set_reference(tag, "render model", mode, "objects\\nowhere\\nowhere");
        });
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        let missing = dialog(&app).copy.review.as_ref().unwrap().references.missing.clone();
        assert_eq!(
            missing,
            vec![
                kit_import::MissingReference {
                    expected: "objects\\nowhere\\nowhere.render_model".into(),
                    needed_by: vec!["objects\\props\\lost.model".into()],
                    in_source: false,
                },
                kit_import::MissingReference {
                    expected: "objects\\shared\\shared.render_model".into(),
                    needed_by: vec!["objects\\props\\needy.model".into()],
                    in_source: true,
                },
            ]
        );
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert!(
            dialog(&app).copy.summary.as_deref().unwrap().ends_with("2 missing reference(s)"),
            "{:?}",
            dialog(&app).copy.summary
        );
    }

    #[test]
    fn a_download_lifted_out_of_its_tree_still_takes_its_references_along() {
        let destination = destination_kit();
        // No tags folder around it: a folder of tags straight from a zip.
        let download = crate::core::test_kits::unique_temp_dir("import-download");
        let write = |rel: &str, group: &str, edit: &dyn Fn(&mut TagFile)| {
            let mut tag = TagFile::new(definition("halo3_mcc", group)).unwrap();
            edit(&mut tag);
            let path = download.join(tag_path::to_relative(&format!("{rel}.{group}")));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            tag.write(&path).unwrap();
        };
        let mode = group_tag("halo3_mcc", "render_model");
        write("crate\\crate", "render_model", &|_| {});
        write("crate\\crate", "model", &|tag| {
            set_reference(tag, "render model", mode, "objects\\props\\crate\\crate");
        });
        let mut app = app();
        destination.install(&mut app);
        app.open_port_tags_dialog(None);
        dialog_mut(&mut app).source_input = download.join("crate").display().to_string();
        app.resolve_import_source(&ctx());
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        {
            let dialog = dialog_mut(&mut app);
            dialog.source_game = dialog.target_game;
            dialog.destination_rel = "mods\\crate".to_owned();
            dialog.destination_touched = true;
        }
        app.check_copy_import();
        pump_until(&mut app, "the review", |app| !dialog(app).copy.checking);
        let references = dialog(&app).copy.review.as_ref().unwrap().references.clone();
        assert_eq!(references.expected_prefix.as_deref(), Some("objects\\props"));
        assert!(references.missing.is_empty(), "{:?}", references.missing);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert_eq!(
            render_reference(&destination, "mods\\crate\\crate.model").as_deref(),
            Some("mods\\crate\\crate")
        );
        let _ = fs::remove_dir_all(download);
    }

    /// Undo Port, which locks Baboon as the port did until it's done.
    fn undo(app: &mut Baboon) {
        app.undo_import();
        if app.import.undoing {
            assert!(
                app.tag_ops.folder_refactor.as_ref().is_some_and(|lock| lock.label == UNDO_PORT_LOCK_TITLE),
                "locked while undoing"
            );
        }
        pump_until(app, "the undo", |app| !app.import.undoing);
        assert!(app.tag_ops.folder_refactor.is_none(), "unlocked once undone");
    }

    #[test]
    fn afterwards_a_folder_tab_opens_at_the_destination_to_select_the_imports() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects"), Some("mods"));
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        let kit = app.model.active_kit_id();
        let pane = app.views[kit]
            .browser
            .folder_browsers
            .values()
            .find(|pane| pane.rel_path == Path::new("mods"))
            .expect("a folder tab at the destination");
        // The tags landed one folder down, so that folder is what's selected.
        let wanted = pane.select_when_listed.clone().unwrap();
        assert_eq!(
            wanted,
            [key_identity(&crate::app::browser::folder_pane_key(
                &Path::new("mods").join("props")
            ))]
            .into_iter()
            .collect()
        );
    }

    /// A run that stops part way says what it had already fixed, since
    /// those tags stay rewritten.
    #[test]
    fn a_fix_that_stops_part_way_says_what_it_fixed() {
        assert_eq!(stopped_fix_message(0, 0, "Could not read a"), "Could not read a");
        assert_eq!(
            stopped_fix_message(3, 2, "Could not read c"),
            "Fixed 3 references in 2 tags, then stopped: Could not read c"
        );
    }

    /// A port whose every clash is skipped, the rest already here, writes
    /// nothing: it offers no Undo of its own and the last port's stays.
    #[test]
    fn a_port_that_writes_nothing_keeps_the_last_ports_undo() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        import(&mut app);
        assert_eq!(dialog(&app).copy.summary.as_deref(), Some("3 copied"));
        let first = app.import.undo.as_ref().map(|undo| undo.summary.clone());
        assert!(first.is_some(), "the first port can be undone");

        // The source's crate model changes, so it clashes; the other two are
        // identical to what the first port wrote.
        let mode = group_tag("halo3_mcc", "render_model");
        source.write_mcc("objects\\props\\crate", "model", |tag| {
            set_reference(tag, "render model", mode, "levels\\stock\\stock");
        });
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        dialog_mut(&mut app).copy.review.as_mut().unwrap().apply_policy(ConflictPolicy::SkipAll);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert_eq!(app.import.undo.as_ref().map(|undo| undo.summary.clone()), first);
        assert!(dialog(&app).copy.can_undo, "the first port's Undo is still offered");
    }

    #[test]
    fn the_conflicts_dropdown_answers_every_conflict_or_leaves_each_to_ask() {
        let (source, destination) = (source_kit(), destination_kit());
        destination.write_mcc("objects\\props\\crate", "model", |_| {});
        destination.write_mcc("objects\\props\\crate", "render_model", |_| {});
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects"), None);
        let review = dialog_mut(&mut app).copy.review.as_mut().unwrap();
        assert_eq!(review.clashes(), 2);
        review.apply_policy(ConflictPolicy::KeepBoth);
        assert_eq!(review.unanswered(), 0);
        assert!(review.next_unanswered().is_none());
        review.apply_policy(ConflictPolicy::DecideForEach);
        assert_eq!(review.unanswered(), 2, "Decide for Each asks about each afresh");
        let first = review.next_unanswered().unwrap();
        review.apply_to_rest = true;
        review.choose(first, Choice::Skip);
        assert_eq!(review.unanswered(), 0, "applied to all remaining");
        review.apply_policy(ConflictPolicy::ReplaceAll);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert_eq!(
            render_reference(&destination, MODEL).as_deref(),
            Some("objects\\props\\crate"),
            "the kit's crate was replaced by the source's"
        );
    }

    /// A source whose `a\one.model` references `b\two.render_model`,
    /// outside the folder that will be picked.
    fn source_with_a_reference_outside() -> LooseKit {
        let kit = LooseKit::new("port-source", "halo3_mcc");
        let mode = group_tag("halo3_mcc", "render_model");
        kit.write_mcc("a\\one", "model", |tag| {
            set_reference(tag, "render model", mode, "b\\two");
        });
        kit
    }

    #[test]
    fn the_missing_list_follows_the_chain_the_same_under_both_options() {
        // a\one.light needs b\two.lens_flare, which needs c\three.bitmap,
        // in the source; a\two.light's b\four.lens_flare needs d\gone.bitmap,
        // which is nowhere.
        let source = LooseKit::new("port-chain", "halo3_mcc");
        let lens = group_tag("halo3_mcc", "lens_flare");
        let bitmap = group_tag("halo3_mcc", "bitmap");
        source.write_mcc("a\\one", "light", |tag| {
            set_reference(tag, "Lens Flare", lens, "b\\two");
        });
        source.write_mcc("a\\two", "light", |tag| {
            set_reference(tag, "Lens Flare", lens, "b\\four");
        });
        source.write_mcc("b\\two", "lens_flare", |tag| {
            set_reference(tag, "bitmap", bitmap, "c\\three");
        });
        source.write_mcc("b\\four", "lens_flare", |tag| {
            set_reference(tag, "bitmap", bitmap, "d\\gone");
        });
        source.write_mcc("c\\three", "bitmap", |_| {});
        let mut app = app();
        let destination = destination_kit();
        review(&mut app, &source, &destination, &source.path("a"), Some("a"));
        let rows = |app: &Baboon| {
            dialog(app)
                .copy
                .review
                .as_ref()
                .unwrap()
                .chain
                .iter()
                .map(|row| (row.path.clone(), row.in_source, row.direct))
                .collect::<Vec<_>>()
        };
        let expected = vec![
            ("b\\four.lens_flare".to_owned(), true, true),
            ("b\\two.lens_flare".to_owned(), true, true),
            ("c\\three.bitmap".to_owned(), true, false),
            ("d\\gone.bitmap".to_owned(), false, false),
        ];
        assert_eq!(rows(&app), expected, "Fix Later lists the whole chain");
        {
            let review = dialog(&app).copy.review.as_ref().unwrap();
            assert!(review.included.is_empty());
            assert_eq!(review.items.len(), 2);
            assert_eq!(review.references.missing.len(), 2, "only the lights' own references are missing");
        }
        dialog_mut(&mut app).copy.include_missing = true;
        app.check_copy_import();
        pump_until(&mut app, "the second review", |app| !dialog(app).copy.checking);
        assert_eq!(rows(&app), expected, "Include These lists the same rows");
        let review = dialog(&app).copy.review.as_ref().unwrap();
        let landed: Vec<_> = review.included.iter().map(|tag| tag.to.as_str()).collect();
        assert_eq!(landed, ["b\\four.lens_flare", "b\\two.lens_flare", "c\\three.bitmap"]);
        let still: Vec<_> = review.references.missing.iter().map(|row| row.expected.as_str()).collect();
        assert_eq!(still, ["d\\gone.bitmap"]);
        assert_eq!(review.chain[2].needed_by, ["b\\two.lens_flare"]);
        assert_eq!(review.chain[3].needed_by, ["b\\four.lens_flare"]);
    }

    /// A missing tag further down the chain, unticked under Include, is
    /// listed once, needed by every tag that references it.
    #[test]
    fn an_unticked_tag_down_the_chain_is_listed_once() {
        // a\one and a\two need b\two and b\four, which both need c\three.
        let source = LooseKit::new("port-chain-untick", "halo3_mcc");
        let lens = group_tag("halo3_mcc", "lens_flare");
        let bitmap = group_tag("halo3_mcc", "bitmap");
        source.write_mcc("a\\one", "light", |tag| {
            set_reference(tag, "Lens Flare", lens, "b\\two");
        });
        source.write_mcc("a\\two", "light", |tag| {
            set_reference(tag, "Lens Flare", lens, "b\\four");
        });
        for flare in ["b\\two", "b\\four"] {
            source.write_mcc(flare, "lens_flare", |tag| {
                set_reference(tag, "bitmap", bitmap, "c\\three");
            });
        }
        source.write_mcc("c\\three", "bitmap", |_| {});
        let shared = "c\\three.bitmap";
        let mut app = app();
        let destination = destination_kit();
        review(&mut app, &source, &destination, &source.path("a"), Some("a"));
        dialog_mut(&mut app).copy.include_missing = true;
        recheck(&mut app);
        dialog_mut(&mut app).tick_missing(shared, false);
        recheck(&mut app);
        let review = dialog(&app).copy.review.as_ref().unwrap();
        let paths: Vec<_> = review.chain.iter().map(|row| row.path.as_str()).collect();
        let rows: Vec<_> = review.chain.iter().filter(|row| row.path == shared).collect();
        assert_eq!(rows.len(), 1, "listed once: {paths:?}");
        assert!(rows[0].in_source);
        let mut by = rows[0].needed_by.clone();
        by.sort();
        assert_eq!(by, ["b\\four.lens_flare", "b\\two.lens_flare"]);
        assert_eq!(review.chain.len(), 3, "{paths:?}");
        let landed: Vec<_> = review.included.iter().map(|tag| tag.to.as_str()).collect();
        assert_eq!(landed, ["b\\four.lens_flare", "b\\two.lens_flare"]);
    }

    /// Check again after a tick, as the window does.
    fn recheck(app: &mut Baboon) {
        assert!(dialog(app).copy_check_wanted(), "a tick checks again");
        app.check_copy_import();
        assert!(dialog(app).copy.review.is_some(), "the last review stays on show meanwhile");
        pump_until(app, "the review", |app| !dialog(app).copy.checking);
        assert_eq!(dialog(app).error, None);
    }

    /// A tag unticked on All Tags isn't ported, and still listed there. A
    /// ticked tag that references it makes it a missing reference the
    /// source has.
    #[test]
    fn an_unticked_tag_is_left_out_and_shows_as_missing_where_it_is_needed() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        dialog_mut(&mut app).tick_port_tags([RENDER], false);
        assert!(!dialog(&app).port_tag_ticked(RENDER));
        recheck(&mut app);
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert_eq!(review.all.len(), 3, "All Tags still lists it");
        assert_eq!(review.items.len(), 2);
        let row = review.chain.iter().find(|row| row.path == RENDER).expect("listed as missing");
        assert!(row.in_source);
        assert_eq!(row.needed_by, [MODEL]);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert!(destination.path(MODEL).exists());
        assert!(!destination.path(RENDER).exists(), "the unticked tag stays behind");
    }

    /// Under an Include option, a tag unticked on All Tags starts unticked
    /// on Missing References too, so it isn't brought back by the back
    /// door. Ticking it there ticks it on All Tags again.
    #[test]
    fn a_tag_unticked_on_all_tags_stays_out_under_include_until_ticked_again() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        dialog_mut(&mut app).tick_port_tags([RENDER], false);
        dialog_mut(&mut app).copy.include_missing = true;
        recheck(&mut app);
        assert!(!dialog(&app).missing_ticked(RENDER));
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert!(review.included.is_empty(), "not included: {:?}", review.included);
        assert!(review.chain.iter().any(|row| row.path == RENDER));

        dialog_mut(&mut app).tick_missing(RENDER, true);
        assert!(dialog(&app).port_tag_ticked(RENDER), "back on All Tags");
        recheck(&mut app);
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert_eq!(review.items.len(), 3);
        assert!(!review.chain.iter().any(|row| row.path == RENDER), "no longer missing");
    }

    /// Under an Include option, a missing tag the source has can be
    /// unticked: it stays missing, and isn't brought.
    #[test]
    fn an_unticked_missing_tag_stays_missing_under_include() {
        let (source, destination) = (source_kit(), destination_kit());
        let mode = group_tag("halo3_mcc", "render_model");
        source.write_mcc("objects\\shared\\shared", "render_model", |_| {});
        source.write_mcc("objects\\props\\needy", "model", |tag| {
            set_reference(tag, "render model", mode, "objects\\shared\\shared");
        });
        let shared = "objects\\shared\\shared.render_model";
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        dialog_mut(&mut app).copy.include_missing = true;
        recheck(&mut app);
        assert_eq!(dialog(&app).copy.review.as_ref().unwrap().included.len(), 1);

        dialog_mut(&mut app).tick_missing(shared, false);
        recheck(&mut app);
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert!(review.included.is_empty());
        let still: Vec<_> = review.references.missing.iter().map(|row| row.expected.as_str()).collect();
        assert_eq!(still, [shared]);
        import(&mut app);
        assert!(!destination.path(shared).exists());
    }

    /// Unticking every tag leaves nothing to port, and Port says to tick
    /// some; another source starts with every tag ticked again.
    #[test]
    fn unticking_every_tag_leaves_nothing_to_port() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        let all: Vec<String> =
            dialog(&app).copy.review.as_ref().unwrap().all.iter().map(|tag| tag.rel.clone()).collect();
        dialog_mut(&mut app).tick_port_tags(all.iter().map(String::as_str), false);
        recheck(&mut app);
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert!(review.items.is_empty());
        assert_eq!(review.all.len(), 3, "All Tags still lists them to tick again");
        assert_eq!(
            crate::app::import::port_window::port_blocked(dialog(&app), true).as_deref(),
            Some("Tick the tags to port first"),
            "Port says why it is disabled"
        );

        // Another source resolved in the same window starts afresh: the
        // ticks were kept for the first one, so its tags are all ticked.
        dialog_mut(&mut app).source_input = source.path("objects").display().to_string();
        app.resolve_import_source(&ctx());
        pump_until(&mut app, "the second source to resolve", |app| !dialog(app).resolving);
        assert!(all.iter().all(|rel| dialog(&app).port_tag_ticked(rel)), "no tick carries over");
        app.check_copy_import();
        pump_until(&mut app, "the second review", |app| !dialog(app).copy.checking);
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert_eq!(review.items.len(), review.all.len(), "every tag of the new source is ported");
        assert_eq!(review.items.len(), 3);
    }

    #[test]
    fn include_these_brings_the_referenced_tags_the_source_has() {
        let source = source_with_a_reference_outside();
        let mode = group_tag("halo3_mcc", "render_model");
        source.write_mcc("b\\two", "render_model", |_| {});
        source.write_mcc("c\\three", "render_model", |_| {});
        // b\two's own reference comes along too.
        source.write_mcc("b\\two", "model", |tag| {
            set_reference(tag, "render model", mode, "c\\three");
        });
        let mut app = app();
        let destination = destination_kit();
        review(&mut app, &source, &destination, &source.path("a"), Some("a"));
        {
            let review = dialog(&app).copy.review.as_ref().unwrap();
            assert_eq!(review.references.missing.len(), 1);
            assert!(review.references.missing[0].in_source);
            assert!(review.included.is_empty());
        }
        dialog_mut(&mut app).copy.include_missing = true;
        assert!(dialog(&app).copy_check_wanted(), "changing the dropdown checks again");
        app.check_copy_import();
        pump_until(&mut app, "the second review", |app| !dialog(app).copy.checking);
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert_eq!(
            review.included,
            [IncludedTag { from: "b\\two.render_model".to_owned(), to: "b\\two.render_model".to_owned() }]
        );
        assert!(review.references.missing.is_empty(), "{:?}", review.references.missing);
        assert_eq!(review.items.len(), 2);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert!(destination.path("a\\one.model").exists());
        assert!(destination.path("b\\two.render_model").exists(), "at its own path");
        assert!(!destination.path("b\\two.model").exists(), "only what's referenced");
        assert_eq!(render_reference(&destination, "a\\one.model").as_deref(), Some("b\\two"));
    }

    #[test]
    fn include_alongside_lands_the_referenced_tags_beside_the_ported_ones() {
        let source = source_with_a_reference_outside();
        source.write_mcc("b\\two", "render_model", |_| {});
        let mut app = app();
        let destination = destination_kit();
        review(&mut app, &source, &destination, &source.path("a"), Some("ported\\a"));
        {
            let dialog = dialog_mut(&mut app);
            dialog.copy.include_missing = true;
            dialog.copy.include_place = IncludePlace::Alongside;
        }
        assert!(dialog(&app).copy_check_wanted(), "choosing where checks again");
        app.check_copy_import();
        pump_until(&mut app, "the second review", |app| !dialog(app).copy.checking);
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert_eq!(
            review.included,
            [IncludedTag {
                from: "b\\two.render_model".to_owned(),
                to: "ported\\a\\b\\two.render_model".to_owned(),
            }]
        );
        assert!(review.references.missing.is_empty(), "{:?}", review.references.missing);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert!(destination.path("ported\\a\\b\\two.render_model").exists(), "beside the port");
        assert!(!destination.path("b\\two.render_model").exists(), "not at its matching path");
        assert_eq!(
            render_reference(&destination, "ported\\a\\one.model").as_deref(),
            Some("ported\\a\\b\\two"),
            "the ported model points at it where it landed"
        );
    }

    #[test]
    fn an_included_tag_whose_whole_path_is_taken_too_is_refused_rather_than_overwriting() {
        let source = LooseKit::new("port-alongside-root", "halo3_mcc");
        let names = source.names();
        let group = names.group_tag_for("effect").unwrap();
        let tag = |rel: &str| SourceTag { source: source.path(rel), rel: rel.to_owned(), group_tag: group };
        // Inside the picked folder it lands as mods\brute\hit.effect; the one
        // at the source root keeps no folders, so both of its places are that.
        let extra = vec![tag(r"objects\brute\hit.effect"), tag(r"hit.effect")];
        let beside = (r"objects\brute".to_owned(), r"mods\brute".to_owned());
        let Err(error) = place_included(extra, Some(&beside), &HashSet::new(), &names, &destination_kit().root) else {
            panic!("two tags placed on one target");
        };
        assert!(error.contains(r"mods\brute\hit.effect"), "{error}");
    }

    #[test]
    fn alongside_keeps_neighbours_together_and_globals_at_matching_paths() {
        let source = LooseKit::new("port-alongside", "halo3_mcc");
        let names = source.names();
        let group = |name: &str| names.group_tag_for(name).unwrap();
        let tag = |rel: &str, extension: &str| SourceTag {
            source: source.path(&format!("{rel}.{extension}")),
            rel: format!("{rel}.{extension}"),
            group_tag: group(extension),
        };
        let extra = vec![
            tag("objects\\crate\\crate", "render_model"),
            tag("effects\\dust\\puff", "effect"),
            tag("globals\\globals", "globals"),
            // Shares `objects` with the picked tag's folder, so drops it.
            tag("objects\\shared\\wood", "bitmap"),
            // Both would land as `mods\crate\trim\edge`, so keep their paths.
            tag("objects\\trim\\edge", "bitmap"),
            tag("trim\\edge", "bitmap"),
            // The folders after `effects` match the picked folder's, so go.
            tag("effects\\crate\\hit", "effect"),
            tag("effects\\crate\\splinters\\chip", "effect"),
            // Would land on a ported tag, so keeps its path.
            tag("objects\\big", "bitmap"),
            // Found by the game at its own path.
            tag("shaders\\shader_templates\\_0_1_0_2_1_0_5_3_0_0", "render_method_template"),
            tag("shaders\\shader_templates\\_0_1_0_2_1_0_5_3_0_0", "pixel_shader"),
        ];
        // A single tag, objects\crate\crate.model, ported as mods\crate\big.
        let beside = ("objects\\crate".to_owned(), "mods\\crate".to_owned());
        let taken = HashSet::from([key_identity("mods\\crate\\big.bitmap")]);
        let placed = place_included(extra, Some(&beside), &taken, &names, &destination_kit().root).unwrap();
        let mut landed: Vec<_> = placed.iter().map(|item| (item.rel.as_str(), item.target_rel.as_str())).collect();
        landed.sort_unstable();
        assert_eq!(
            landed,
            [
                ("effects\\crate\\hit.effect", "mods\\crate\\effects\\hit.effect"),
                ("effects\\crate\\splinters\\chip.effect", "mods\\crate\\effects\\splinters\\chip.effect"),
                ("effects\\dust\\puff.effect", "mods\\crate\\effects\\dust\\puff.effect"),
                ("globals\\globals.globals", "globals\\globals.globals"),
                ("objects\\big.bitmap", "mods\\crate\\objects\\big.bitmap"),
                ("objects\\crate\\crate.render_model", "mods\\crate\\crate.render_model"),
                ("objects\\shared\\wood.bitmap", "mods\\crate\\shared\\wood.bitmap"),
                ("objects\\trim\\edge.bitmap", "mods\\crate\\objects\\trim\\edge.bitmap"),
                (
                    "shaders\\shader_templates\\_0_1_0_2_1_0_5_3_0_0.pixel_shader",
                    "shaders\\shader_templates\\_0_1_0_2_1_0_5_3_0_0.pixel_shader",
                ),
                (
                    "shaders\\shader_templates\\_0_1_0_2_1_0_5_3_0_0.render_method_template",
                    "shaders\\shader_templates\\_0_1_0_2_1_0_5_3_0_0.render_method_template",
                ),
                ("trim\\edge.bitmap", "mods\\crate\\trim\\edge.bitmap"),
            ]
        );
    }

    #[test]
    fn fixing_the_ported_tags_dependencies_finds_the_kits_own_and_undo_takes_it_back() {
        let source = source_with_a_reference_outside();
        let destination = destination_kit();
        destination.write_mcc("levels\\other\\two", "render_model", |_| {});
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("a"), Some("a"));
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert_eq!(dialog(&app).copy.missing_after, 1);
        assert_eq!(dialog(&app).copy.landed.len(), 1);
        pump_until(&mut app, "the kit's index", |app| {
            app.model.dependency_database_entries().is_ok()
        });
        app.fix_ported_dependencies();
        pump_until(&mut app, "the fix", |app| !dialog(app).copy.fixing);
        assert_eq!(dialog(&app).error, None);
        assert_eq!(
            dialog(&app).copy.fixed.as_deref(),
            Some("Fixed 1 reference in 1 tag")
        );
        assert_eq!(
            render_reference(&destination, "a\\one.model").as_deref(),
            Some("levels\\other\\two")
        );
        assert!(app.import.undo.is_some(), "the port's Undo is handed back");
        assert!(dialog(&app).copy.can_undo);
        undo(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert!(!destination.path("a\\one.model").exists(), "undo takes the port and the fix back");
        assert!(destination.path("levels\\other\\two.render_model").exists());
    }

    #[test]
    fn the_destination_picker_takes_folders_in_this_kit_only() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects"), None);
        let elsewhere = std::env::temp_dir().join("baboon-port-nowhere");
        app.set_port_destination(&elsewhere);
        assert!(
            dialog(&app).error.as_deref().is_some_and(|error| error.contains("isn't in this kit")),
            "{:?}",
            dialog(&app).error
        );
        app.set_port_destination(&destination.path("levels"));
        assert_eq!(dialog(&app).error, None);
        assert_eq!(dialog(&app).destination_rel, "levels");
        assert!(dialog(&app).destination_touched);
    }

    #[test]
    fn undo_is_refused_once_an_imported_tag_has_changed_or_another_operation_starts() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        import(&mut app);
        assert!(dialog(&app).copy.can_undo);

        fs::write(destination.path(MODEL), b"edited since").unwrap();
        undo(&mut app);
        let error = dialog(&app).error.clone().unwrap();
        assert!(error.starts_with("Can't undo the port:"), "{error}");
        assert!(error.contains("has changed since"), "{error}");
        assert_eq!(fs::read(destination.path(MODEL)).unwrap(), b"edited since");
        assert!(destination.path(RENDER).exists());
        assert!(app.import.undo.is_some(), "still offered, to try again");

        app.forget_import_undo();
        assert!(app.import.undo.is_none());
        assert!(!dialog(&app).copy.can_undo);
    }

    /// A port that writes nothing (refused because the kit changed after
    /// its review) leaves the last port's Undo offered.
    #[test]
    fn a_port_refused_before_it_writes_keeps_the_last_ones_undo() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        import(&mut app);
        assert!(app.import.undo.is_some());

        // Port the folder again over a crate that has changed, which clashes.
        fs::write(destination.path(RENDER), b"changed in the kit").unwrap();
        review(&mut app, &source, &destination, &source.path("objects\\props"), None);
        assert_eq!(dialog(&app).copy.review.as_ref().unwrap().clashes(), 1);
        choose_all(&mut app, Choice::Replace);
        fs::write(destination.path(RENDER), b"edited after the review").unwrap();
        import(&mut app);
        let error = dialog(&app).error.clone().unwrap_or_default();
        assert!(error.contains("changed after the review"), "{error}");
        assert!(app.import.undo.is_some(), "the first port's Undo is handed back");
        assert!(dialog(&app).copy.can_undo);
    }
}
