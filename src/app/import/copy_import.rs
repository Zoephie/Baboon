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
use crate::core::kit_import::{
    self, Clash, Incoming, IncomingData, ReferenceCheck, SourceLayout, SourceTag,
};
use crate::core::recovery::{self, RecoveryOrigin};
use crate::core::tag_key::{file_entry_key, key_identity};

/// The copy half of [`TagImportDialog`]: used when the source is already the
/// kit's game.
#[derive(Default)]
pub(in crate::app) struct CopyImport {
    /// What each incoming tag meets in the kit, once checked.
    pub(in crate::app) review: Option<CopyReview>,
    /// The source and destination the last check was started for, so the
    /// window starts one only when either changes (and never retries one
    /// that failed until something does).
    pub(in crate::app) checked_for: Option<CopyKey>,
    pub(in crate::app) checking: bool,
    pub(in crate::app) applying: bool,
    /// Set by Cancel while copying: the worker stops and rolls back.
    pub(in crate::app) cancel: Option<Arc<AtomicBool>>,
    /// What the finished import did, in one line.
    pub(in crate::app) summary: Option<String>,
    /// The finished import can still be undone (see `undo_import`).
    pub(in crate::app) can_undo: bool,
    /// Undo Import was clicked this frame.
    pub(in crate::app) undo_requested: bool,
    /// Port Tags' Conflicts dropdown.
    pub(in crate::app) conflicts: ConflictPolicy,
    /// Port Tags' Missing References dropdown is on Include These: the
    /// referenced tags the source has come along, at their own paths.
    pub(in crate::app) include_missing: bool,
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

/// What a check was started for: the source, the destination, and whether
/// the referenced tags the source has were included.
pub(in crate::app) type CopyKey = (String, String, bool);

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
    /// A package's data files, for the kit's `data` folder; empty for
    /// anything but a package holding `tags` and `data`.
    pub(in crate::app) data: Vec<IncomingData>,
    /// One per data file, as `choices` is for the tags.
    pub(in crate::app) data_choices: Vec<Option<Choice>>,
    /// "Data files": on by default. Off, the data files are left out.
    pub(in crate::app) include_data: bool,
    /// The tags Include These brought along, as their paths in the kit.
    pub(in crate::app) included: Vec<String>,
    /// The Missing References list's rows.
    pub(in crate::app) chain: Vec<MissingRow>,
}

impl CopyReview {
    pub(in crate::app) fn clashes(&self) -> usize {
        self.items.iter().filter(|item| item.clash.needs_choice()).count()
    }

    pub(in crate::app) fn unanswered(&self) -> usize {
        let unanswered = |clash: &Clash, choice: &Option<Choice>| clash.needs_choice() && choice.is_none();
        let tags = self
            .items
            .iter()
            .zip(&self.choices)
            .filter(|(item, choice)| unanswered(&item.clash, choice))
            .count();
        let data = if self.include_data {
            self.data
                .iter()
                .zip(&self.data_choices)
                .filter(|(item, choice)| unanswered(&item.clash, choice))
                .count()
        } else {
            0
        };
        tags + data
    }

    /// The data files: how many are new, identical, and different.
    pub(in crate::app) fn data_counts(&self) -> (usize, usize, usize) {
        let count = |test: fn(&Clash) -> bool| self.data.iter().filter(|item| test(&item.clash)).count();
        (
            count(|clash| matches!(clash, Clash::None)),
            count(|clash| matches!(clash, Clash::Identical)),
            count(Clash::needs_choice),
        )
    }

    /// Whether the import would bring nothing: every tag, and every data
    /// file it brings, is already here.
    pub(in crate::app) fn nothing_new(&self) -> bool {
        let here = |clash: &Clash| matches!(clash, Clash::Identical);
        self.items.iter().all(|item| here(&item.clash))
            && (!self.include_data || self.data.iter().all(|item| here(&item.clash)))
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
        // The data files come after the tags.
        let data: Vec<&Clash> = self.data.iter().map(|item| &item.clash).collect();
        answer_rest(&data, &mut self.data_choices, 0, choice);
    }

    /// Answer every conflict, tags and data files, with `policy`'s answer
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
        fill(self.data.iter().map(|item| &item.clash).collect(), &mut self.data_choices);
    }

    /// The first conflict still to answer: a tag's index, or (`true`) a
    /// data file's.
    pub(in crate::app) fn next_unanswered(&self) -> Option<(bool, usize)> {
        let first = |clashes: Vec<&Clash>, choices: &[Option<Choice>]| {
            clashes
                .into_iter()
                .zip(choices)
                .position(|(clash, choice)| clash.needs_choice() && choice.is_none())
        };
        first(self.items.iter().map(|item| &item.clash).collect(), &self.choices)
            .map(|index| (false, index))
            .or_else(|| {
                self.include_data
                    .then(|| first(self.data.iter().map(|item| &item.clash).collect(), &self.data_choices))
                    .flatten()
                    .map(|index| (true, index))
            })
    }

    /// Conflicts with the kit's data files, when they're being brought.
    pub(in crate::app) fn data_clashes(&self) -> usize {
        if self.include_data { self.data_counts().2 } else { 0 }
    }

    /// [`Self::choose`] for data file `index`.
    pub(in crate::app) fn choose_data(&mut self, index: usize, choice: Choice) {
        let clashes: Vec<&Clash> = self.data.iter().map(|item| &item.clash).collect();
        if answer(&clashes, &mut self.data_choices, index, choice) && self.apply_to_rest {
            answer_rest(&clashes, &mut self.data_choices, index + 1, choice);
        }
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
/// the kit, what their references say, and a package's data files.
pub(in crate::app) struct CopyCheck {
    pub(in crate::app) items: Vec<Incoming>,
    pub(in crate::app) references: ReferenceCheck,
    pub(in crate::app) data: Vec<IncomingData>,
    /// The tags Include These brought along, as their paths in the kit.
    pub(in crate::app) included: Vec<String>,
    /// Every row of the Missing References list, the same under both of its
    /// options.
    pub(in crate::app) chain: Vec<MissingRow>,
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

/// The kit's `data` folder, beside its `tags` folder.
pub(in crate::app) fn kit_data_root(tags_root: &Path) -> PathBuf {
    tags_root.parent().unwrap_or(tags_root).join("data")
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
    /// Data files copied into the kit's `data` folder, and how many of them
    /// replaced one there.
    pub(in crate::app) data_copied: usize,
    pub(in crate::app) data_replaced: usize,
    /// The import's journal, kept so it can be undone in one step.
    pub(in crate::app) undo: Option<Undoable>,
    /// The recovery batch holding the replaced files, which undoing the
    /// import makes needless.
    pub(in crate::app) recovery_batch: Option<PathBuf>,
    /// Every tag file the import wrote, under its final name.
    pub(in crate::app) landed: Vec<PathBuf>,
    /// The group of each of `landed`.
    pub(in crate::app) landed_groups: Vec<u32>,
}

impl CopyImportDone {
    /// "142 ported · 3 replaced (in recovery folder) · 2 already here",
    /// with `verb` for "ported".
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
        if self.data_copied > 0 {
            parts.push(if self.data_replaced > 0 {
                format!("{} data file(s), {} replaced", self.data_copied, self.data_replaced)
            } else {
                format!("{} data file(s)", self.data_copied)
            });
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
        self.copy.review.is_some() && self.copy.checked_for == Some(self.copy_key())
    }

    /// Whether the window should start a check: a same-game source is
    /// resolved, and nothing has been checked for it and this destination.
    pub(in crate::app) fn copy_check_wanted(&self) -> bool {
        self.is_copy()
            && self.facts_are_current()
            && self.facts.as_ref().is_some_and(|facts| facts.tag_files > 0)
            && !self.copy.checking
            && !self.copy.applying
            && self.copy.checked_for.as_ref() != Some(&self.copy_key())
    }

    pub(in crate::app) fn copy_key(&self) -> CopyKey {
        (self.resolved_input.clone(), self.copy_destination(), self.copy.include_missing)
    }

    /// The destination Baboon suggests for a same-game source: under the
    /// folder the window was opened on, keeping the source's name; or, opened
    /// from the menu, the same path it has in its own kit.
    pub(in crate::app) fn copy_seed(&self, layout: &SourceLayout, is_folder: bool) -> String {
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
    let mut roots: Vec<PathBuf> = model
        .prefs
        .editing_kit_paths
        .values()
        .map(|root| import_tags_root(root))
        .collect();
    roots.extend(model.kits.iter().filter_map(|kit| {
        match kit.source.as_ref().map(|source| &source.source) {
            Some(TagSource::LooseFolder { root, .. }) => Some(root.clone()),
            _ => None,
        }
    }));
    roots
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
        let picked = facts.path.clone();
        let is_folder = facts.is_folder;
        let key = dialog.copy_key();
        let destination = key.1.clone();
        let include_missing = key.2;
        let kit_root = dialog.target_tags_root.clone();
        let roots = known_tags_roots(&self.model);
        let names = self
            .model
            .source()
            .map(|source| source.names.clone())
            .unwrap_or_else(|| TagNameIndex::load_from_definitions(&locate_definitions_root()));
        let game = GameId::from_id(&dialog.target_game);
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.copy.checking = true;
            dialog.copy.checked_for = Some(key.clone());
            dialog.copy.review = None;
            dialog.copy.summary = None;
            dialog.error = None;
        }
        let failed_key = key.clone();
        self.spawn_job(
            move || WorkerMessage::CopyImportChecked {
                result: check_copy_import_job(
                    &picked, is_folder, &destination, &kit_root, &roots, &names, game,
                    include_missing,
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
        key: CopyKey,
        result: Result<CopyCheck, String>,
    ) -> bool {
        let unsaved_keys: HashSet<String> = self
            .dialogs
            .get::<TagImportDialog>()
            .and_then(|dialog| self.model.kit_index(dialog.kit))
            .map(|index| {
                self.model.kits[index]
                    .parsed_tags
                    .iter()
                    .filter(|(_, document)| document.dirty.is_set())
                    .map(|(key, _)| key_identity(key))
                    .collect()
            })
            .unwrap_or_default();
        let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() else {
            return false;
        };
        // A check for a source or destination the user has since changed is
        // dropped: the window starts the one they want.
        if dialog.copy.checked_for.as_ref() != Some(&key) {
            return true;
        }
        dialog.copy.checking = false;
        match result {
            Ok(CopyCheck { items, references, data, included, chain }) => {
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
                    data_choices: vec![None; data.len()],
                    data,
                    include_data: true,
                    included,
                    chain,
                });
            }
            Err(error) => dialog.error = Some(error),
        }
        true
    }

    /// Copy the reviewed tags in, on a worker.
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
        let root = dialog.target_tags_root.clone();
        let data_root = kit_data_root(&root);
        let planned = kit_import::plan(&review.items, &review.choices, &root).and_then(|planned| {
            let data = if review.include_data {
                kit_import::plan_data(&review.data, &review.data_choices, &data_root)?
            } else {
                Default::default()
            };
            Ok((planned, data))
        });
        let (mut planned, data_planned) = match planned {
            Ok(planned) => planned,
            Err(error) => {
                if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
                    dialog.error = Some(error);
                }
                return;
            }
        };
        // What the review saw at each replaced path, to refuse if it changed.
        let data_clashes = review.data.iter().filter(|_| review.include_data).map(|item| &item.clash);
        let reviewed: Vec<_> = review
            .items
            .iter()
            .map(|item| &item.clash)
            .chain(data_clashes)
            .filter_map(|clash| match clash {
                Clash::Differs { existing, existing_info, .. } => {
                    Some((existing.clone(), existing_info.clone()))
                }
                _ => None,
            })
            .collect();
        let data_replaced = data_planned.replaced;
        planned.plan.files.extend(data_planned.files);
        let groups: HashMap<PathBuf, u32> = review
            .items
            .iter()
            .map(|item| (item.source.clone(), item.group_tag))
            .collect();
        let game = self.model.kits[kit].source.as_ref().and_then(|source| source.game);
        let recovery = self.loose_recovery_context(kit);
        let cancel = Arc::new(AtomicBool::new(false));
        let job_cancel = cancel.clone();
        // A new file operation: the last import can no longer be undone.
        self.forget_import_undo();
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.copy.applying = true;
            dialog.copy.cancel = Some(cancel);
            dialog.error = None;
        }
        self.model.status = "Importing tags".to_owned();
        self.spawn_job(
            move || {
                WorkerMessage::CopyImportFinished(apply_copy_import(
                    &root,
                    &data_root,
                    planned,
                    data_replaced,
                    &reviewed,
                    &groups,
                    game,
                    recovery,
                    &|| job_cancel.load(std::sync::atomic::Ordering::SeqCst),
                ))
            },
            |error| WorkerMessage::CopyImportFinished(Err(format!("The import crashed: {error}"))),
        );
    }

    pub(in crate::app) fn cancel_copy_import(&mut self) {
        if let Some(cancel) = self
            .dialogs
            .get::<TagImportDialog>()
            .and_then(|dialog| dialog.copy.cancel.as_ref())
        {
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    pub(in crate::app) fn handle_copy_import_finished(
        &mut self,
        result: Result<CopyImportDone, String>,
        ctx: &egui::Context,
    ) -> bool {
        let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() else {
            return false;
        };
        dialog.copy.applying = false;
        dialog.copy.cancel = None;
        let mut done = match result {
            Ok(done) => done,
            Err(error) => {
                self.model.status = error.clone();
                dialog.error = Some(error);
                return true;
            }
        };
        let journal = done.undo.take();
        // Still missing after the import: the review counted them.
        done.missing = dialog
            .copy
            .review
            .as_ref()
            .map_or(0, |review| review.references.missing.len());
        let summary = done.summary(if dialog.port { "ported" } else { "imported" });
        dialog.copy.landed = done
            .landed
            .iter()
            .cloned()
            .zip(done.landed_groups.iter().copied())
            .collect();
        dialog.copy.missing_after = done.missing;
        dialog.copy.fixed = None;
        self.model.status = format!(
            "{} tags: {summary}",
            if dialog.port { "Ported" } else { "Imported" }
        );
        dialog.copy.summary = Some(summary.clone());
        // The review described the kit before the import; checking again for
        // the same source and destination would only show every tag as there.
        dialog.copy.review = None;
        dialog.copy.can_undo = journal.is_some();
        let kit = dialog.kit;
        let root = dialog.target_tags_root.clone();
        // Where the tags went: the destination folder, or for one tag the
        // folder it is in.
        let destination = dialog.copy_destination();
        let landing = if dialog.facts.as_ref().is_some_and(|facts| facts.is_folder) {
            destination
        } else {
            tag_path::parent(&destination).unwrap_or("").to_owned()
        };
        self.import.undo = journal.map(|journal| ImportUndo {
            kit,
            journal,
            recovery_batch: done.recovery_batch.take(),
            summary,
        });
        self.refresh_after_import(kit, ctx);
        self.reveal_imported(kit, &root, &landing, &done.landed, ctx);
        // A replaced tag open with unsaved edits closes, as its row said:
        // those edits were for the tag that is now in the recovery folder.
        // One without edits reloads by itself, as any changed file does.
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
            if self.model.active == index {
                for key in closing {
                    self.close_tab(&key);
                }
            }
        }
        true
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
            pane.selection.clear();
            pane.select_when_listed = Some(wanted);
        }
    }
}

/// What Fix Dependencies of Ported Tags did: a summary and its log, or why
/// it stopped; and the port's Undo, handed back with the fixes in it.
pub(in crate::app) struct PortedFix {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) result: Result<(String, Vec<String>), String>,
    pub(in crate::app) undo: Option<ImportUndo>,
}

impl Baboon {
    /// Port Tags' destination button: a folder of this kit becomes the
    /// destination; one in another kit of this game moves the port there.
    pub(in crate::app) fn choose_port_destination(&mut self, ctx: &egui::Context) {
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
        self.set_port_destination(&picked, ctx);
    }

    pub(in crate::app) fn set_port_destination(&mut self, picked: &Path, ctx: &egui::Context) {
        let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() else {
            return;
        };
        let root = dialog.target_tags_root.to_string_lossy().into_owned();
        let picked_text = picked.to_string_lossy().into_owned();
        let (root_key, picked_key) = (key_identity(&root), key_identity(&picked_text));
        if picked_key == root_key || picked_key.starts_with(&format!("{root_key}\\")) {
            let rel = picked_text[root.len()..].trim_start_matches(['\\', '/']);
            dialog.destination_rel = tag_path::relative_tag_path(Path::new(rel));
            dialog.destination_touched = true;
            dialog.error = None;
            return;
        }
        let kit = dialog.kit;
        let source = dialog
            .facts
            .as_ref()
            .filter(|_| dialog.facts_are_current())
            .map(|facts| facts.path.clone());
        let Some(index) = self.model.kit_index(kit) else {
            return;
        };
        let kits = other_kits(&self.model, index);
        let refusal = match (kit_holding(&kits, picked), source) {
            (None, _) => Some(
                "That folder isn't in a kit of this game that Baboon knows. Choose a folder in \
                 this kit's tags folder, or in another kit you've opened or set up."
                    .to_owned(),
            ),
            (Some((other, _)), _) if other.refusal.is_some() => other.refusal.clone(),
            (Some(_), None) => Some("Choose the tags to port first, then where they go".to_owned()),
            (Some((other, rel)), Some(source)) => {
                let target = other.target.clone();
                self.copy_into_kit(kit, target, source, Some(rel), ctx);
                None
            }
        };
        if let Some(refusal) = refusal
            && let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>()
        {
            dialog.error = Some(refusal);
        }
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
        if self.refuse_read_only_edit(index) {
            return;
        }
        let entries = if self.model.active == index {
            self.model.dependency_database_entries()
        } else {
            Err("switch to the kit the tags were ported into".to_owned())
        };
        let entries = match entries {
            Ok(entries) => entries,
            Err(error) => {
                if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
                    dialog.error = Some(format!("Can't fix the dependencies yet: {error}"));
                }
                return;
            }
        };
        let names = self.model.names().clone();
        let candidates = crate::app::references::build_dependency_candidate_index(&entries, &names);
        let game = self.model.kits[index].source.as_ref().and_then(|source| source.game);
        let undo = self.import.undo.take_if(|undo| undo.kit == kit);
        self.import.undo_lost = false;
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.copy.fixing = true;
            dialog.error = None;
        }
        self.model.status = "Fixing the ported tags' dependencies".to_owned();
        self.spawn_job(
            move || {
                WorkerMessage::PortedDependenciesFixed(fix_ported_dependencies_job(
                    kit, &landed, &root, &names, &candidates, game, undo,
                ))
            },
            move |error| {
                WorkerMessage::PortedDependenciesFixed(PortedFix {
                    kit,
                    result: Err(format!("Fixing the dependencies crashed: {error}")),
                    undo: None,
                })
            },
        );
    }

    pub(in crate::app) fn handle_ported_dependencies_fixed(
        &mut self,
        done: PortedFix,
        ctx: &egui::Context,
    ) -> bool {
        if let Some(undo) = done.undo
            && !self.import.undo_lost
            && self.import.undo.is_none()
        {
            self.import.undo = Some(undo);
        }
        let can_undo = self.import.undo.is_some();
        let mut lines = Vec::new();
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.copy.fixing = false;
            dialog.copy.can_undo = can_undo;
            match done.result {
                Ok((summary, log)) => {
                    self.model.status = summary.clone();
                    dialog.copy.fixed = Some(summary);
                    lines = log;
                }
                Err(error) => {
                    self.model.status = error.clone();
                    dialog.error = Some(error);
                }
            }
        }
        if !lines.is_empty() {
            self.kit_tools
                .terminal
                .lines
                .extend(lines.into_iter().map(crate::app::kits::TerminalLineEntry::new));
            crate::app::kits::terminal::trim_terminal_lines(&mut self.kit_tools.terminal.lines);
            self.kit_tools.terminal.scroll_to_bottom = true;
        }
        self.refresh_after_import(done.kit, ctx);
        true
    }
}

/// Fix each ported tag's references that don't resolve, where the kit has
/// exactly one tag of that name and type, keeping each rewritten tag's
/// original in the port's journal so its Undo still takes everything back.
fn fix_ported_dependencies_job(
    kit: KitId,
    landed: &[(PathBuf, u32)],
    root: &Path,
    names: &TagNameIndex,
    candidates: &HashMap<(u32, String), Vec<String>>,
    game: Option<GameId>,
    mut undo: Option<ImportUndo>,
) -> PortedFix {
    // Changed since the port: undoing could no longer put it all back, so
    // this goes ahead without it.
    if undo.as_ref().is_some_and(|undo| undo.journal.changed_since().is_some()) {
        undo = None;
    }
    let definitions_root = locate_definitions_root();
    let schema = game
        .map(|game| definitions_root.join(game.as_str()).join("tag_dependency_list.json"))
        .filter(|path| path.is_file());
    let (mut fixed, mut tags, mut unresolved, mut ambiguous) = (0, 0, 0, 0);
    let mut lines = Vec::new();
    let result = (|| {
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
            tag.write_atomic(path)
                .map_err(|e| format!("Could not save {}: {e}", path.display()))?;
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
            summary.push_str(&format!(
                " \u{b7} {} with no tag of that name here",
                plural(unresolved, "reference", "references")
            ));
        }
        if ambiguous > 0 {
            summary.push_str(&format!(
                " \u{b7} {} with several to choose from",
                plural(ambiguous, "reference", "references")
            ));
        }
        (summary, lines)
    });
    PortedFix { kit, result, undo }
}

/// Find the source's tags and what each meets in the kit, and the tags
/// they reference that the source has: ported too with `include_missing`.
#[allow(clippy::too_many_arguments)]
fn check_copy_import_job(
    picked: &Path,
    is_folder: bool,
    destination: &str,
    kit_root: &Path,
    known_roots: &[PathBuf],
    names: &TagNameIndex,
    game: Option<GameId>,
    include_missing: bool,
) -> Result<CopyCheck, String> {
    let layout = kit_import::source_layout(picked, known_roots);
    let comparable = |path: &Path| key_identity(&path.to_string_lossy());
    let kit_key = comparable(kit_root);
    let picked_key = comparable(&layout.picked);
    if picked_key == kit_key
        || picked_key.starts_with(&format!("{kit_key}\\"))
        || kit_key.starts_with(&format!("{picked_key}\\"))
    {
        return Err("These tags are already in this kit. Use Copy or Move to put them somewhere else in it.".into());
    }
    let files: Vec<PathBuf> = if is_folder {
        blam_tags::convert::walk_files(&layout.picked)
    } else {
        vec![layout.picked.clone()]
    };
    let source = TagSource::LooseFolder {
        root: layout.tags_root.clone(),
        game,
        definitions_root: locate_definitions_root(),
    };
    let mut tags = Vec::new();
    let mut references: HashMap<PathBuf, Vec<(u32, String)>> = HashMap::new();
    for file in files {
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
        let rel = file
            .strip_prefix(&layout.tags_root)
            .map(tag_path::relative_tag_path)
            .map_err(|_| format!("{} is outside its tags folder", file.display()))?;
        tags.push(SourceTag {
            source: file,
            rel,
            group_tag: entry.group_tag,
        });
    }
    if tags.is_empty() {
        return Err("There are no tags to import here".into());
    }
    let from = if is_folder {
        layout.picked_rel()
    } else {
        tag_path::without_extension(&layout.picked_rel()).to_owned()
    };
    if !is_folder && destination.is_empty() {
        return Err("Enter a destination path for the imported tag".into());
    }
    let mut items = kit_import::scan(tags, &from, destination, kit_root, &|| false)?;
    let exists = |root: &Path, path: &str| root.join(tag_path::to_relative(path)).is_file();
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
        &found,
        extension,
        |path| exists(kit_root, path),
        |path| exists(&layout.tags_root, path),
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
            if !seen.insert(key_identity(&rel)) {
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
                let wanted = format!("{path}.{ext}");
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
            if !direct.contains(&key_identity(&rel)) {
                chain.push(MissingRow {
                    path: rel.clone(),
                    in_source: true,
                    direct: false,
                    needed_by: needed.remove(&key_identity(&rel)).unwrap_or_default(),
                });
            }
            extra.push(SourceTag {
                source: file,
                rel,
                group_tag: entry.group_tag,
            });
        }
        if !extra.is_empty() {
            let extra = kit_import::scan(extra, "", "", kit_root, &|| false)?;
            let mut with = scanned.clone();
            with.extend(extra.iter().cloned());
            with.sort_by_cached_key(|item| crate::core::source::natural_key(&item.target_rel));
            let found = referenced(&with, &references);
            let with_check = kit_import::check_references(
                &mut with,
                &found,
                extension,
                |path| exists(kit_root, path),
                |path| exists(&layout.tags_root, path),
            );
            // What the brought-along tags need that the source hasn't got.
            for row in &with_check.missing {
                if !direct.contains(&key_identity(&row.expected)) {
                    chain.push(MissingRow {
                        path: row.expected.clone(),
                        in_source: row.in_source,
                        direct: false,
                        needed_by: row.needed_by.clone(),
                    });
                }
            }
            if include_missing {
                included = extra.iter().map(|item| item.target_rel.clone()).collect();
                items = with;
                check = with_check;
            }
        }
    }
    // The tags the source has first, as Include These lists what it ports
    // above what is still missing.
    chain.sort_by_cached_key(|row| (!row.in_source, crate::core::source::natural_key(&row.path)));
    check.whole_tree = is_folder
        && !destination.is_empty()
        && kit_import::looks_like_whole_tree(&layout.picked, kit_root);
    // A package's data files follow its tags into the kit's `data` folder.
    let data = match &layout.data {
        Some(folder) => {
            let files = blam_tags::convert::walk_files(folder)
                .into_iter()
                .filter_map(|file| {
                    let rel = file.strip_prefix(folder).ok().map(tag_path::relative_tag_path)?;
                    Some((file, rel))
                })
                .collect();
            kit_import::scan_data(files, &from, destination, &kit_data_root(kit_root), &|| false)?
        }
        None => Vec::new(),
    };
    Ok(CopyCheck {
        items,
        references: check,
        data,
        included,
        chain,
    })
}

/// Copy the planned tags in, and any data files to `data_root`, and fix the
/// references between the tags for where they landed, all in one journal: a
/// failure or `cancelled` puts the kit back as it was. The journal is kept
/// afterwards, for Undo Import. `data_replaced` are the data files replaced,
/// under `data_root`.
#[allow(clippy::too_many_arguments)]
fn apply_copy_import(
    root: &Path,
    data_root: &Path,
    planned: kit_import::ImportPlan,
    data_replaced: Vec<String>,
    reviewed: &[(PathBuf, disk::Fingerprint)],
    groups: &HashMap<PathBuf, u32>,
    game: Option<GameId>,
    recovery: Result<(PathBuf, RecoveryOrigin), String>,
    cancelled: &dyn Fn() -> bool,
) -> Result<CopyImportDone, String> {
    for (path, info) in reviewed {
        if !disk::fingerprint(path).is_ok_and(|now| now.same_contents(info)) {
            return Err(format!(
                "{} changed after the review. Nothing was imported; check the tags again.",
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
            let from = tag_path::without_extension(from);
            let to = tag_path::without_extension(to);
            (key_identity(from) != key_identity(to))
                .then(|| ((*group, from.to_ascii_lowercase()), to.to_owned()))
        })
        .collect();
    let needles = rewrite_reference_needles(&rewrites);
    let definitions_root = locate_definitions_root();
    let schema = game
        .map(|game| definitions_root.join(game.as_str()).join("tag_dependency_list.json"))
        .filter(|path| path.is_file());

    let mut transaction = Transaction::for_kit(root)?;
    let mut recovery_tree: Option<PathBuf> = None;
    let mut references_fixed = 0;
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
                    // Replaced data files go in the same batch, under `data`.
                    let relative: Vec<PathBuf> = planned
                        .replaced
                        .iter()
                        .map(|rel| tag_path::to_relative(rel))
                        .chain(
                            data_replaced
                                .iter()
                                .map(|rel| Path::new("data").join(tag_path::to_relative(rel))),
                        )
                        .collect();
                    recovery_tree = Some(recovery::prepare_batch_paths(
                        base,
                        origin,
                        &relative,
                        "replace during tag import",
                        recovery::now_secs(),
                    )?);
                }
                let relative = match path.strip_prefix(root) {
                    Ok(relative) => relative.to_owned(),
                    Err(_) => Path::new("data")
                        .join(path.strip_prefix(data_root).map_err(|e| e.to_string())?),
                };
                let saved = recovery_tree.as_ref().expect("prepared above").join(relative);
                fs::create_dir_all(saved.parent().ok_or("Invalid recovery path")?)
                    .map_err(|e| format!("Could not create a recovery folder: {e}"))?;
                disk::copy_backup(path, &saved)
            },
            cancelled,
        )?;
        if needles.is_empty() {
            return Ok(());
        }
        for file in &planned.plan.files {
            if cancelled() {
                return Err("Cancelled".to_owned());
            }
            // Data files hold no tag references.
            let Some(group) = groups.get(&file.source).copied() else {
                continue;
            };
            let bytes = fs::read(&file.target)
                .map_err(|e| format!("Could not read {}: {e}", file.target.display()))?;
            if !bytes_contain_any_ascii_case_insensitive(&bytes, &needles) {
                continue;
            }
            let mut tag = crate::core::source::read_tag_at_path(
                &file.target,
                game,
                Some(&definitions_root),
                group,
            )
            .map_err(|e| format!("Could not read {}: {e}", file.target.display()))?;
            let changed = rewrite_references_in_tag(&mut tag, &rewrites);
            if changed == 0 {
                continue;
            }
            if tag.classic_engine().is_none()
                && let Some(schema) = schema.as_deref()
            {
                tag.rebuild_dependency_list(schema).map_err(|e| {
                    format!("Could not rebuild dependencies for {}: {e}", file.target.display())
                })?;
            }
            transaction.will_modify(&file.target)?;
            tag.write_atomic(&file.target)
                .map_err(|e| format!("Could not save {}: {e}", file.target.display()))?;
            references_fixed += changed;
        }
        Ok(())
    })();
    if let Err(error) = applied {
        let cancelled_by_user = cancelled();
        let message = transaction.rollback(if cancelled_by_user {
            "Import cancelled".to_owned()
        } else {
            error
        });
        // A cancelled import replaced nothing for good, so there is nothing
        // to keep in the recovery folder.
        if let Some(tree) = recovery_tree.as_ref().and_then(|tree| tree.parent()) {
            let _ = fs::remove_dir_all(tree);
        }
        return Err(if cancelled_by_user {
            "Import cancelled; nothing was imported".to_owned()
        } else {
            message.replace("Recovery copies were retained.", "Nothing was imported.")
        });
    }
    let data_copied = planned
        .plan
        .files
        .iter()
        .filter(|file| !groups.contains_key(&file.source))
        .count();
    let (landed, landed_groups) = planned
        .plan
        .files
        .iter()
        .filter_map(|file| Some((file.target.clone(), *groups.get(&file.source)?)))
        .unzip();
    Ok(CopyImportDone {
        landed,
        landed_groups,
        copied: planned.plan.files.len() - data_copied,
        replaced: planned.replaced,
        identical: planned.identical,
        skipped: planned.skipped,
        references_fixed,
        missing: 0,
        data_copied,
        data_replaced: data_replaced.len(),
        undo: Some(transaction.commit_undoable()),
        recovery_batch: recovery_tree.as_ref().and_then(|tree| tree.parent()).map(Path::to_path_buf),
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
        picked: PathBuf,
        to: Option<&str>,
    ) {
        // Installed once: installing again would drop its open documents.
        if app.model.source().is_none() {
            destination.install(app);
        }
        app.model
            .prefs
            .editing_kit_paths
            .insert(source.game.to_owned(), source.root.clone());
        app.open_tag_import_dialog(None);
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
        review(&mut app, &source, &destination, source.path("objects\\props"), None);
        assert_eq!(dialog(&app).destination_rel, "objects\\props");
        assert_eq!(dialog(&app).copy.review.as_ref().unwrap().new_tags(), 3);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert_eq!(
            dialog(&app).copy.summary.as_deref(),
            Some("3 ported"),
        );
        for rel in [RENDER, MODEL, "objects\\props\\stocky.model"] {
            assert_eq!(fs::read(destination.path(rel)).unwrap(), fs::read(source.path(rel)).unwrap());
        }
    }

    #[test]
    fn landing_elsewhere_points_the_set_at_its_new_home_and_leaves_stock_references() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, source.path("objects\\props"), Some("mods\\props"));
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
        review(&mut app, &source, &destination, source.path("objects\\props"), None);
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
            .dirty
            .touch();
        review(&mut app, &source, &destination, source.path("objects\\props"), None);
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
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert!(dialog(&app).copy.summary.as_deref().unwrap().contains("1 replaced"));
        assert_eq!(fs::read(destination.path(MODEL)).unwrap(), fs::read(source.path(MODEL)).unwrap());
        let kit = &app.model.kits[app.model.active];
        assert!(!kit.open_tabs.iter().any(|open| key_identity(open) == key_identity(&key)));
        let preserved = walkdir::WalkDir::new(crate::core::storage::data_path("deleted-tags"))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() == "crate.model")
            .any(|entry| fs::read(entry.path()).is_ok_and(|bytes| bytes == old));
        assert!(preserved, "the replaced tag is in the recovery folder");
    }

    #[test]
    fn tags_already_in_this_kit_are_refused() {
        let destination = destination_kit();
        let mut app = app();
        destination.install(&mut app);
        app.open_tag_import_dialog(None);
        dialog_mut(&mut app).source_input = destination.path("levels").display().to_string();
        app.resolve_import_source(&ctx());
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        dialog_mut(&mut app).source_game = destination.game.to_owned();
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
            &layout.picked,
            true,
            "objects\\props",
            &destination.root,
            std::slice::from_ref(&source.root),
            &names,
            Some(GameId::Halo3),
            false,
        )
        .unwrap()
        .items;
        let choices = vec![None; items.len()];
        let planned = kit_import::plan(&items, &choices, &destination.root).unwrap();
        let groups = items.iter().map(|item| (item.source.clone(), item.group_tag)).collect();
        let calls = std::cell::Cell::new(0);
        let error = apply_copy_import(
            &destination.root,
            &kit_data_root(&destination.root),
            planned,
            Vec::new(),
            &[],
            &groups,
            Some(GameId::Halo3),
            Err("no recovery needed".into()),
            // Let the first tag through, then cancel.
            &|| {
                calls.set(calls.get() + 1);
                calls.get() > 1
            },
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
        review(&mut app, &source, &destination, source.path("objects\\props"), None);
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
        app.open_tag_import_dialog(None);
        dialog_mut(&mut app).source_input = download.join("crate").display().to_string();
        app.resolve_import_source(&ctx());
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        {
            let dialog = dialog_mut(&mut app);
            dialog.source_game = dialog.target_game.clone();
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

    #[test]
    fn a_mod_packed_as_a_whole_tags_folder_is_offered_the_top_of_the_tags_folder() {
        let destination = destination_kit();
        destination.write_mcc("objects\\props\\old", "render_model", |_| {});
        // A mod's own folder holding objects and levels, as a tags folder
        // would.
        let download = crate::core::test_kits::unique_temp_dir("import-mod");
        for rel in ["mymod\\objects\\props\\new", "mymod\\levels\\stock\\extra"] {
            let tag = TagFile::new(definition("halo3_mcc", "render_model")).unwrap();
            let path = download.join(tag_path::to_relative(&format!("{rel}.render_model")));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            tag.write(&path).unwrap();
        }
        let mut app = app();
        destination.install(&mut app);
        app.open_tag_import_dialog(None);
        dialog_mut(&mut app).source_input = download.join("mymod").display().to_string();
        app.resolve_import_source(&ctx());
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        dialog_mut(&mut app).source_game = dialog(&app).target_game.clone();
        dialog_mut(&mut app).destination_rel = "mymod".to_owned();
        let check = |app: &mut Baboon| {
            app.check_copy_import();
            pump_until(app, "the review", |app| !dialog(app).copy.checking);
            let review = dialog(app).copy.review.as_ref().unwrap();
            (review.references.whole_tree, review.items[0].target_rel.clone())
        };
        assert_eq!(check(&mut app), (true, "mymod\\levels\\stock\\extra.render_model".to_owned()));
        // What "Import at the Top of the Tags Folder" sets.
        dialog_mut(&mut app).destination_rel = String::new();
        assert_eq!(check(&mut app), (false, "levels\\stock\\extra.render_model".to_owned()));
        let _ = fs::remove_dir_all(download);
    }

    /// A package beside `source`'s tags: its kit folder, with a `data`
    /// folder holding a model source for the crate and a texture.
    fn package_with_data(source: &LooseKit) -> PathBuf {
        let package = source.root.parent().unwrap().to_owned();
        for (rel, bytes) in [
            ("data\\objects\\props\\crate.blend", &b"the package's crate"[..]),
            ("data\\objects\\props\\crate.tif", b"the package's texture"),
        ] {
            let path = package.join(tag_path::to_relative(rel));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        package
    }

    fn undo(app: &mut Baboon) {
        app.undo_import();
        pump_until(app, "the undo", |app| !app.import.undoing);
    }

    #[test]
    fn a_packages_data_files_follow_its_tags_and_undo_takes_it_all_back() {
        let (source, destination) = (source_kit(), destination_kit());
        let package = package_with_data(&source);
        let data = destination.root.parent().unwrap().join("data");
        let blend = data.join("objects\\props\\crate.blend");
        fs::create_dir_all(blend.parent().unwrap()).unwrap();
        fs::write(&blend, b"the kit's crate").unwrap();
        let mut app = app();
        review(&mut app, &source, &destination, package, Some(""));
        {
            let review = dialog(&app).copy.review.as_ref().unwrap();
            assert_eq!(review.data.len(), 2);
            assert_eq!(review.data_counts(), (1, 0, 1));
            assert_eq!(review.unanswered(), 1, "the clashing data file waits for an answer");
        }
        let review = dialog_mut(&mut app).copy.review.as_mut().unwrap();
        let clash = review.data.iter().position(|item| item.clash.needs_choice()).unwrap();
        review.choose_data(clash, Choice::Replace);
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        let summary = dialog(&app).copy.summary.clone().unwrap();
        assert!(summary.contains("2 data file(s), 1 replaced"), "{summary}");
        assert_eq!(fs::read(&blend).unwrap(), b"the package's crate");
        assert_eq!(
            fs::read(data.join("objects\\props\\crate.tif")).unwrap(),
            b"the package's texture"
        );
        assert!(destination.path(MODEL).exists());
        assert!(dialog(&app).copy.can_undo);

        undo(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert_eq!(dialog(&app).copy.summary.as_deref(), Some("Port undone"));
        assert!(!dialog(&app).copy.can_undo);
        assert!(app.import.undo.is_none());
        assert_eq!(fs::read(&blend).unwrap(), b"the kit's crate", "the replaced file is back");
        assert!(!data.join("objects\\props\\crate.tif").exists());
        assert!(!destination.path(MODEL).exists());
        assert!(!destination.path(RENDER).exists());
        assert!(destination.path("levels\\stock\\stock.render_model").exists());
    }

    #[test]
    fn afterwards_a_folder_tab_opens_at_the_destination_to_select_the_imports() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, source.path("objects"), Some("mods"));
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

    #[test]
    fn a_same_game_source_turns_import_tags_into_port_tags() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        destination.install(&mut app);
        app.open_tag_import_dialog(None);
        assert!(!dialog(&app).port, "opened as Import Tags, for converting");
        review(&mut app, &source, &destination, source.path("objects"), None);
        assert!(dialog(&app).port, "this game's tags are ported");
        assert!(dialog(&app).is_copy());
    }

    #[test]
    fn the_conflicts_dropdown_answers_every_conflict_or_leaves_each_to_ask() {
        let (source, destination) = (source_kit(), destination_kit());
        destination.write_mcc("objects\\props\\crate", "model", |_| {});
        destination.write_mcc("objects\\props\\crate", "render_model", |_| {});
        let mut app = app();
        review(&mut app, &source, &destination, source.path("objects"), None);
        let review = dialog_mut(&mut app).copy.review.as_mut().unwrap();
        assert_eq!(review.clashes(), 2);
        review.apply_policy(ConflictPolicy::KeepBoth);
        assert_eq!(review.unanswered(), 0);
        assert!(review.next_unanswered().is_none());
        review.apply_policy(ConflictPolicy::DecideForEach);
        assert_eq!(review.unanswered(), 2, "Decide for Each asks about each afresh");
        let (data, first) = review.next_unanswered().unwrap();
        assert!(!data);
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
        review(&mut app, &source, &destination, source.path("a"), Some("a"));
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
        assert_eq!(
            review.included,
            vec![
                "b\\four.lens_flare".to_owned(),
                "b\\two.lens_flare".to_owned(),
                "c\\three.bitmap".to_owned(),
            ]
        );
        let still: Vec<_> = review.references.missing.iter().map(|row| row.expected.as_str()).collect();
        assert_eq!(still, ["d\\gone.bitmap"]);
        assert_eq!(review.chain[2].needed_by, ["b\\two.lens_flare"]);
        assert_eq!(review.chain[3].needed_by, ["b\\four.lens_flare"]);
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
        review(&mut app, &source, &destination, source.path("a"), Some("a"));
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
        assert_eq!(review.included, vec!["b\\two.render_model".to_owned()]);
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
    fn fixing_the_ported_tags_dependencies_finds_the_kits_own_and_undo_takes_it_back() {
        let source = source_with_a_reference_outside();
        let destination = destination_kit();
        destination.write_mcc("levels\\other\\two", "render_model", |_| {});
        let mut app = app();
        review(&mut app, &source, &destination, source.path("a"), Some("a"));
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
    fn port_tags_moves_to_another_kit_when_its_destination_is_there() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, source.path("objects"), None);
        let elsewhere = std::env::temp_dir().join("baboon-port-nowhere");
        app.set_port_destination(&elsewhere, &ctx());
        assert!(
            dialog(&app).error.as_deref().is_some_and(|error| error.contains("isn't in a kit")),
            "{:?}",
            dialog(&app).error
        );
        app.set_port_destination(&destination.path("levels"), &ctx());
        assert_eq!(dialog(&app).error, None);
        assert_eq!(dialog(&app).destination_rel, "levels");
        assert!(dialog(&app).destination_touched);
    }

    #[test]
    fn leaving_the_data_files_out_copies_only_the_tags() {
        let (source, destination) = (source_kit(), destination_kit());
        let package = package_with_data(&source);
        let mut app = app();
        review(&mut app, &source, &destination, package, Some(""));
        dialog_mut(&mut app).copy.review.as_mut().unwrap().include_data = false;
        import(&mut app);
        assert_eq!(dialog(&app).error, None);
        assert!(destination.path(MODEL).exists());
        assert!(!destination.root.parent().unwrap().join("data").exists());
    }

    #[test]
    fn undo_is_refused_once_an_imported_tag_has_changed_or_another_operation_starts() {
        let (source, destination) = (source_kit(), destination_kit());
        let mut app = app();
        review(&mut app, &source, &destination, source.path("objects\\props"), None);
        import(&mut app);
        assert!(dialog(&app).copy.can_undo);

        fs::write(destination.path(MODEL), b"edited since").unwrap();
        undo(&mut app);
        let error = dialog(&app).error.clone().unwrap();
        assert!(error.starts_with("Can't undo the import:"), "{error}");
        assert!(error.contains("has changed since"), "{error}");
        assert_eq!(fs::read(destination.path(MODEL)).unwrap(), b"edited since");
        assert!(destination.path(RENDER).exists());
        assert!(app.import.undo.is_some(), "still offered, to try again");

        app.forget_import_undo();
        assert!(app.import.undo.is_none());
        assert!(!dialog(&app).copy.can_undo);
    }
}
