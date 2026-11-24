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
use crate::core::folder_merge::{self as disk, Choice, Transaction};
use crate::core::kit_import::{self, Clash, Incoming, ReferenceCheck, SourceLayout, SourceTag};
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
    pub(in crate::app) checked_for: Option<(String, String)>,
    pub(in crate::app) checking: bool,
    pub(in crate::app) applying: bool,
    /// Set by Cancel while copying: the worker stops and rolls back.
    pub(in crate::app) cancel: Option<Arc<AtomicBool>>,
    /// What the finished import did, in one line.
    pub(in crate::app) summary: Option<String>,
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
}

impl CopyReview {
    pub(in crate::app) fn clashes(&self) -> usize {
        self.items.iter().filter(|item| item.clash.needs_choice()).count()
    }

    pub(in crate::app) fn unanswered(&self) -> usize {
        self.items
            .iter()
            .zip(&self.choices)
            .filter(|(item, choice)| item.clash.needs_choice() && choice.is_none())
            .count()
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
        if !self.items[index].clash.needs_choice() {
            return;
        }
        if choice == Choice::Replace && !self.items[index].clash.replace_allowed() {
            return;
        }
        self.choices[index] = Some(choice);
        if !self.apply_to_rest {
            return;
        }
        for later in index + 1..self.items.len() {
            let clash = &self.items[later].clash;
            if !clash.needs_choice() || self.choices[later].is_some() {
                continue;
            }
            self.choices[later] = Some(if choice == Choice::Replace && !clash.replace_allowed() {
                Choice::Skip
            } else {
                choice
            });
        }
    }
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
}

impl CopyImportDone {
    /// "142 imported · 3 replaced (in recovery folder) · 2 already here".
    pub(in crate::app) fn summary(&self) -> String {
        let mut parts = vec![format!("{} imported", self.copied - self.replaced.len())];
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

    fn copy_key(&self) -> (String, String) {
        (self.resolved_input.clone(), self.copy_destination())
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
        key: (String, String),
        result: Result<(Vec<Incoming>, ReferenceCheck), String>,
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
            Ok((items, references)) => {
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
        let planned = match kit_import::plan(&review.items, &review.choices, &root) {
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
            .filter_map(|item| match &item.clash {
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
        let recovery = self.loose_recovery_context(kit);
        let cancel = Arc::new(AtomicBool::new(false));
        let job_cancel = cancel.clone();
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
                    planned,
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
        // Still missing after the import: the review counted them.
        done.missing = dialog
            .copy
            .review
            .as_ref()
            .map_or(0, |review| review.references.missing.len());
        let summary = done.summary();
        self.model.status = format!("Imported tags: {summary}");
        dialog.copy.summary = Some(summary);
        // The review described the kit before the import; checking again for
        // the same source and destination would only show every tag as there.
        dialog.copy.review = None;
        let kit = dialog.kit;
        let root = dialog.target_tags_root.clone();
        self.refresh_after_import(kit, ctx);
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

/// Find the source's tags and what each meets in the kit.
fn check_copy_import_job(
    picked: &Path,
    is_folder: bool,
    destination: &str,
    kit_root: &Path,
    known_roots: &[PathBuf],
    names: &TagNameIndex,
    game: Option<GameId>,
) -> Result<(Vec<Incoming>, ReferenceCheck), String> {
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
    let references: Vec<_> = items
        .iter()
        .map(|item| references.remove(&item.source).unwrap_or_default())
        .collect();
    let exists = |root: &Path, path: &str| root.join(tag_path::to_relative(path)).is_file();
    let mut check = kit_import::check_references(
        &mut items,
        &references,
        |group| names.name_for(group).map(str::to_owned),
        |path| exists(kit_root, path),
        |path| exists(&layout.tags_root, path),
    );
    check.whole_tree = is_folder
        && !destination.is_empty()
        && kit_import::looks_like_whole_tree(&layout.picked, kit_root);
    Ok((items, check))
}

/// Copy the planned tags in and fix the references between them for where
/// they landed, all in one journal: a failure or `cancelled` puts the kit
/// back as it was.
fn apply_copy_import(
    root: &Path,
    planned: kit_import::ImportPlan,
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
                    let relative: Vec<PathBuf> = planned
                        .replaced
                        .iter()
                        .map(|rel| tag_path::to_relative(rel))
                        .collect();
                    recovery_tree = Some(recovery::prepare_batch_paths(
                        base,
                        origin,
                        &relative,
                        "replace during tag import",
                        recovery::now_secs(),
                    )?);
                }
                let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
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
            let bytes = fs::read(&file.target)
                .map_err(|e| format!("Could not read {}: {e}", file.target.display()))?;
            if !bytes_contain_any_ascii_case_insensitive(&bytes, &needles) {
                continue;
            }
            let group = groups.get(&file.source).copied().unwrap_or_default();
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
    transaction.commit();
    Ok(CopyImportDone {
        copied: planned.plan.files.len(),
        replaced: planned.replaced,
        identical: planned.identical,
        skipped: planned.skipped,
        references_fixed,
        missing: 0,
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
            Some("3 imported"),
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
        )
        .unwrap()
        .0;
        let choices = vec![None; items.len()];
        let planned = kit_import::plan(&items, &choices, &destination.root).unwrap();
        let groups = items.iter().map(|item| (item.source.clone(), item.group_tag)).collect();
        let calls = std::cell::Cell::new(0);
        let error = apply_copy_import(
            &destination.root,
            planned,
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
}
