//! Opening and saving project files, and loading a stashed overlay.

use super::*;

impl Baboon {
    pub(in crate::app) fn begin_open_campaign_project(&mut self, ctx: egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Open Baboon Project")
            .add_filter("Baboon project", &["baboon"])
            .pick_file()
        else {
            return;
        };
        self.begin_open_campaign_project_path(path, ctx);
    }

    /// Stage the `.baboon` a restored session had open as that workspace's save
    /// target, to be attached once the source finishes mounting.
    ///
    /// Deliberately *not* an import: the workspace autosaves to its recovery
    /// file, which is therefore at least as fresh as the project file and
    /// usually fresher. Reading the `.baboon` back in would replace this
    /// session's stashed edits with whatever state the file was last explicitly
    /// saved in.
    pub(in crate::app) fn queue_campaign_project_target(&mut self, kit: usize, path: PathBuf) {
        // Sessions written before the recovery file and the project file were
        // separate recorded the recovery path here. It is not a project the user
        // named, and offering it as a save target would be wrong.
        if is_campaign_recovery_file(&path) {
            return;
        }
        self.model.kits[kit].project.pending = Some(PendingCampaignProject {
            path,
            snapshot: None,
            source: None,
        });
    }

    /// Write this workspace's project to its associated `.baboon`, asking for a
    /// destination when it has none yet.
    pub(in crate::app) fn save_campaign_project_file(&mut self, kit: usize, now: f64) {
        let Some(path) = self.model.kits[kit]
            .project.active
            .as_ref()
            .and_then(|project| project.project_path.clone())
        else {
            self.save_campaign_project_file_as(kit, now);
            return;
        };
        self.write_campaign_project_file(kit, &path, now);
    }

    pub(in crate::app) fn save_campaign_project_file_as(&mut self, kit: usize, now: f64) {
        if !self.model.current_source_is_campaign_project_capable(kit) {
            self.model.warning("Baboon projects require a Campaign Evolved container source");
            return;
        }
        let current = self.model.kits[kit]
            .project.active
            .as_ref()
            .and_then(|project| project.project_path.clone());
        let mut dialog = rfd::FileDialog::new()
            .set_title("Save Baboon Project As")
            .add_filter("Baboon project", &["baboon"])
            .set_file_name(
                current
                    .as_deref()
                    .and_then(Path::file_name)
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "campaign-evolved.baboon".to_owned()),
            );
        // Next to the project it is replacing, else beside the game it edits.
        if let Some(folder) = current
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| {
                self.model.kits[kit]
                    .source
                    .as_ref()
                    .map(|source| source.source.root_path().to_path_buf())
            })
        {
            dialog = dialog.set_directory(folder);
        }
        let Some(path) = dialog.save_file() else {
            return;
        };
        self.write_campaign_project_file(kit, &with_baboon_extension(path), now);
    }

    pub(super) fn write_campaign_project_file(&mut self, kit: usize, path: &Path, now: f64) {
        let snapshot = match self.capture_campaign_project(kit, now) {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => {
                self.model.warning("Baboon projects require a Campaign Evolved container source");
                return;
            }
            Err(error) => {
                self.model.error(format!("Could not save the Baboon project: {error}"));
                return;
            }
        };
        // Nothing here knows what is in a file the user named, and it may be an
        // older project entirely, so it is replaced rather than merged into.
        if let Err(error) = save_campaign_project(path, &snapshot, None, project_scope_for(path)) {
            self.model.error(error);
            return;
        }
        let count = snapshot.overlays.len();
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            project.project_path = Some(path.to_path_buf());
        }
        // The recovery file stays the live copy, so it is brought level with what
        // was just written out.
        if let Err(error) = self.checkpoint_campaign_project(kit, now) {
            self.model.error(format!(
                "Saved {}, but the recovery file failed: {error}",
                path.display()
            ));
            return;
        }
        self.model.info(format!("Saved {count} modified tag(s) to {}", path.display()));
        // Recorded whatever the checkpoint did: one with nothing new to write
        // skips the session file, and a crash would then reopen the old
        // project, or none, in place of the one just named.
        self.record_last_session();
    }

    pub(in crate::app) fn begin_open_campaign_project_path(&mut self, path: PathBuf, ctx: egui::Context) {
        let snapshot = match load_campaign_project(&path) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        let source_path = if crate::core::source::find_paks_dir(&snapshot.source_path).is_some() {
            snapshot.source_path.clone()
        } else if let Some(found) = self
            .model
            .campaign_source_candidates()
            .into_iter()
            .find(|candidate| crate::core::source::find_paks_dir(candidate).is_some())
        {
            found
        } else {
            let Some(selected) = rfd::FileDialog::new()
                .set_title("Locate Campaign Evolved Install or Paks Folder")
                .pick_folder()
            else {
                self.model.warning("Campaign Evolved project source was not found");
                return;
            };
            selected
        };
        // Already mounted: a load of the same folder only focuses the kit that
        // holds it and starts nothing, so the project staged for that load
        // would never be applied, and would wait on the kit for whatever it
        // loads next. Applied here instead, on the kit that has the source.
        if let Some(index) = self.model.kits.iter().position(|kit| {
            kit.source.as_ref().is_some_and(|source| {
                source.source.is_container_set()
                    && campaign_source_is(source.source.root_path(), &source_path)
            })
        }) {
            self.focus_kit(index);
            self.stage_project_open(index, path, snapshot, source_path, &ctx);
            let now = ctx.input(|input| input.time);
            self.apply_pending_campaign_project(index, now, &ctx);
            return;
        }
        self.begin_load_folder_path(source_path.clone(), ctx.clone());
        // Staged after the load starts: the loader has routed to a kit and
        // left it active, so this lands on the kit the source will mount into.
        self.stage_project_open(self.model.active, path, snapshot, source_path, &ctx);
    }

    /// Stage a project for `kit`, to be opened there once `source` is mounted,
    /// and start parsing the stashed tags it opens with.
    fn stage_project_open(
        &mut self,
        kit: usize,
        path: PathBuf,
        snapshot: CampaignProjectSnapshot,
        source: PathBuf,
        ctx: &egui::Context,
    ) {
        let project = &mut self.model.kits[kit].project;
        project.stash.read(overlays_opened_with(&snapshot), ctx);
        project.pending = Some(PendingCampaignProject { path, snapshot: Some(snapshot), source: Some(source) });
    }

    /// Open the project staged for `kit`, whose source is mounted, or adopt
    /// its recovery file when none is. A project whose stashed tags are still
    /// being parsed is held until they are ([`HeldOpen::Reading`]).
    pub(in crate::app) fn apply_pending_campaign_project(
        &mut self,
        kit: usize,
        now: f64,
        ctx: &egui::Context,
    ) {
        let Some(pending) = self.model.kits[kit].project.pending.take() else {
            self.ensure_campaign_project(kit, now);
            self.read_new_overlays(kit, ctx);
            return;
        };
        if !self.model.current_source_is_campaign_project_capable(kit) {
            self.model.warning("Baboon projects require a Campaign Evolved container source");
            return;
        }
        // A restored session stages its project file as a save target only; the
        // recovery file this workspace has been autosaving to is the live copy,
        // and `ensure_campaign_project` has just picked it back up.
        let Some(snapshot) = pending.snapshot else {
            self.ensure_campaign_project(kit, now);
            self.read_new_overlays(kit, ctx);
            if let Some(project) = self.model.kits[kit].project.active.as_mut() {
                project.project_path = Some(pending.path);
            }
            return;
        };
        let project_path = pending.path;
        let root = self.model.kits[kit]
            .source
            .as_ref()
            .map(|source| source.source.root_path().to_path_buf());
        // Staged for one folder and left waiting on this kit, which has since
        // mounted another: applying it there would load the project's edits
        // onto the wrong install and share its recovery file.
        if let (Some(source), Some(root)) = (pending.source.as_deref(), root.as_deref())
            && !campaign_source_is(root, source)
        {
            self.model.info(format!(
                "{} was opened for {}, not {}; open it again to use it here",
                project_path.display(),
                source.display(),
                root.display()
            ));
            return;
        }
        let project = &mut self.model.kits[kit].project;
        if project.stash.is_reading_any(overlays_opened_with(&snapshot)) {
            let opening = format!("Opening {}...", project_path.display());
            project.held_open = Some(HeldOpen::Reading(PendingCampaignProject {
                path: project_path,
                snapshot: Some(snapshot),
                source: pending.source,
            }));
            self.model.info(opening);
            return;
        }
        adopt_legacy_recovery_file(root.as_deref());
        let recovery_path = campaign_recovery_path(root.as_deref());
        match recovery_before_open(&recovery_path, root.as_deref(), &snapshot, now) {
            RecoveryBeforeOpen::Clear => {
                self.open_campaign_project_snapshot(
                    kit,
                    OpenedProject { path: project_path, snapshot, recovery_writable: true, note: None },
                    now,
                    ctx,
                );
            }
            RecoveryBeforeOpen::SetAside(kept) => {
                let note = format!(
                    "The workspace's previous stash could not be read; it is kept at {}.",
                    kept.display()
                );
                self.open_campaign_project_snapshot(
                    kit,
                    OpenedProject { path: project_path, snapshot, recovery_writable: true, note: Some(note) },
                    now,
                    ctx,
                );
            }
            RecoveryBeforeOpen::Blocked => {
                let note = format!(
                    "The workspace's previous stash at {} could not be read or moved, so it is not written: autosave is off until it is repaired or deleted.",
                    recovery_path.display()
                );
                self.open_campaign_project_snapshot(
                    kit,
                    OpenedProject { path: project_path, snapshot, recovery_writable: false, note: Some(note) },
                    now,
                    ctx,
                );
            }
            RecoveryBeforeOpen::Ask(recovery) => {
                let lacking = stash_the_project_lacks(&recovery, &snapshot);
                let project = project_path.display().to_string();
                let state = &mut self.model.kits[kit].project;
                // The answer may be to add them, and it takes the user longer
                // than parsing them takes a worker.
                state.stash.read(overlays_opened_with(&recovery), ctx);
                state.held_open =
                    Some(HeldOpen::Asking(HeldProjectOpen { path: project_path, snapshot, recovery }));
                self.dialogs.open(OpenProjectConfirm {
                    kit: self.model.kits[kit].id,
                    project,
                    lacking,
                });
            }
        }
    }

    /// Answer a held project open (`HeldProjectOpen`).
    pub(in crate::app) fn resolve_project_open(
        &mut self,
        kit: usize,
        choice: ProjectOpenChoice,
        now: f64,
        ctx: &egui::Context,
    ) {
        let project = &mut self.model.kits[kit].project;
        let held = match project.held_open.take() {
            Some(HeldOpen::Asking(held)) => held,
            // Another project was opened since the question was asked.
            other => {
                project.held_open = other;
                return;
            }
        };
        let HeldProjectOpen { path, mut snapshot, recovery } = held;
        match choice {
            ProjectOpenChoice::Merge => {
                let added = merge_stash_into_project(&mut snapshot, recovery);
                let note = format!("Added {added} stashed modification(s) from this workspace.");
                self.open_campaign_project_snapshot(
                    kit,
                    OpenedProject { path, snapshot, recovery_writable: true, note: Some(note) },
                    now,
                    ctx,
                );
            }
            ProjectOpenChoice::SetAside => {
                let recovery_path = campaign_recovery_path(
                    self.model.kits[kit]
                        .source
                        .as_ref()
                        .map(|source| source.source.root_path()),
                );
                let (writable, note) = match move_recovery_file_aside(&recovery_path, now, "kept") {
                    SetAside::Nothing => (true, None),
                    SetAside::Moved(kept) => (
                        true,
                        Some(format!("This workspace's previous stash is kept at {}.", kept.display())),
                    ),
                    SetAside::Blocked => (
                        false,
                        Some(format!(
                            "This workspace's previous stash at {} could not be moved, so it is not written: autosave is off until it is moved or deleted.",
                            recovery_path.display()
                        )),
                    ),
                };
                self.open_campaign_project_snapshot(
                    kit,
                    OpenedProject { path, snapshot, recovery_writable: writable, note },
                    now,
                    ctx,
                );
            }
            ProjectOpenChoice::Cancel => {
                self.ensure_campaign_project(kit, now);
                self.read_new_overlays(kit, ctx);
                self.model.warning(format!(
                    "Did not open {}; this workspace's stashed modifications are kept",
                    path.display()
                ));
            }
        }
    }

    /// Open a project as this kit's project: register its new tags, restore its
    /// tabs and undo trails, and make it the project the recovery file follows.
    pub(super) fn open_campaign_project_snapshot(
        &mut self,
        kit: usize,
        opened: OpenedProject,
        now: f64,
        ctx: &egui::Context,
    ) {
        let OpenedProject { path: project_path, snapshot, recovery_writable, note } = opened;
        self.stop_stash_reads(kit);
        self.adopt_project_container_folders(kit, snapshot.folders.clone());

        let mut identity_to_key = HashMap::<String, String>::new();
        let mut restored_revisions = HashMap::<String, crate::core::document::ContentStamp>::new();
        let mut missing = 0usize;
        let mut registered_new = Vec::<String>::new();
        // New tags that cannot be placed at all, counted in `missing` here.
        let mut unplaceable = HashSet::<String>::new();

        // Recreate new project tags first, including ones that are currently
        // closed but must remain part of future exports.
        let new_overlays = snapshot
            .overlays
            .values()
            .filter(|overlay| overlay.kind == CampaignProjectTagKind::New)
            .cloned()
            .collect::<Vec<_>>();
        for overlay in new_overlays {
            // A copy Baboon wrote into a container is a real container entry
            // once that container is mounted, and its overlay is filed as new.
            // Registering it again would put a second, in-memory entry beside
            // it under the same identity, so it is mapped to the one that is
            // there, the same rule the relaunch path applies.
            if let Some(existing) = self.model.campaign_entry_for_identity(kit, &overlay.identity) {
                identity_to_key.insert(overlay.identity.clone(), existing.key);
                continue;
            }
            let (entry, tag) = match self.model.new_overlay_entry(kit, &overlay) {
                OverlayAdoption::Ready(entry, tag) => (entry, tag),
                OverlayAdoption::Failed(_) => {
                    missing += 1;
                    unplaceable.insert(overlay.identity.clone());
                    continue;
                }
                OverlayAdoption::NotYet => {
                    missing += 1;
                    continue;
                }
            };
            let key = entry.key.clone();
            self.register_in_memory_tag(entry, *tag);
            // Parsed from the overlay's own bytes, so the project already holds
            // its serialization: recorded, the checkpoint below does not write
            // every closed new tag out again to get the bytes it has.
            if let Some(document) = self.model.kits[kit].parsed_tags.get(&key) {
                restored_revisions.insert(key.clone(), document.content_stamp());
            }
            registered_new.push(key.clone());
            identity_to_key.insert(overlay.identity, key);
        }

        for tab in &snapshot.tabs {
            if identity_to_key.contains_key(&tab.identity) {
                continue;
            }
            // A new tag that could not be placed was counted above, and is
            // never in the source to be found here; counting it again
            // over-reported what was skipped.
            if snapshot
                .overlays
                .get(&tab.identity)
                .is_some_and(|overlay| overlay.kind == CampaignProjectTagKind::New)
            {
                continue;
            }
            let Some(entry) = self.model.campaign_entry_for_identity(kit, &tab.identity) else {
                missing += 1;
                continue;
            };
            identity_to_key.insert(tab.identity.clone(), entry.key);
        }

        // Staged by document key before any tag is opened, so it is already
        // waiting whichever way the document arrives — restored from a stashed
        // edit below, or read back off disk by a worker some frames later.
        self.model.kits[kit].restore.pending_history = snapshot
            .history
            .iter()
            .filter_map(|(identity, history)| {
                identity_to_key
                    .get(identity)
                    .map(|key| (key.clone(), history.clone()))
            })
            .collect();

        // Rebuild the kit's tag layout from the project, rather than the flat
        // tab list the rack used: the tiles tree owns which tags are open.
        let kit_id = self.model.kits[kit].id;
        self.views[kit_id].tag_trees.clear_all();
        self.model.kits[kit].open_tabs.clear();
        self.model.kits[kit].selected_key = None;
        for tab in &snapshot.tabs {
            let Some(key) = identity_to_key.get(&tab.identity).cloned() else {
                continue;
            };
            if registered_new.contains(&key) {
                // A new tag registered above from these same bytes: parsing
                // them again only replaced that document with its twin. Its
                // trail is applied with the other registered tags below.
            } else if let Some(overlay) = snapshot.overlays.get(&tab.identity) {
                if let Ok(tag) = self.model.kits[kit].project.stash.tag(overlay) {
                    let document = self.model.stashed_document_for_key(kit, &key, tag, overlay);
                    // The document was parsed from the overlay's own bytes, so
                    // the project already holds its serialization. Recording
                    // that spares the first autosave after a restore from
                    // writing every stashed tag out again. Only a dirty one is
                    // captured at all; a clean one recorded here would read as
                    // undone back to clean on the next capture.
                    if document.dirty.is_set() {
                        restored_revisions.insert(key.clone(), document.content_stamp());
                    }
                    self.model.kits[kit].parsed_tags.insert(key.clone(), document);
                    self.apply_pending_history(kit, &key);
                } else {
                    missing += 1;
                    continue;
                }
            } else {
                self.ensure_tag_loading(key.clone(), &ctx.clone());
            }
            self.kit_and_view(kit).open_tag_pane(&key);
        }
        // A closed new tag's document was registered above and is never
        // reached by the tab loop, nor read off disk later (its document is
        // already there when it is opened), so its trail is applied here or
        // never: the next capture would write the file without it.
        for key in &registered_new {
            if self.model.kits[kit].restore.pending_history.contains_key(key) {
                self.apply_pending_history(kit, key);
            }
        }
        self.model.kits[kit].selected_key = snapshot
            .selected_identity
            .as_ref()
            .and_then(|identity| identity_to_key.get(identity))
            .cloned()
            .or_else(|| self.model.kits[kit].open_tabs.last().cloned());
        // Tiles reveal the active tab themselves, so there is no scroll target
        // to remember; `open_tag_pane` already made each restored tag active.
        if let Some(key) = self.model.kits[kit].selected_key.clone() {
            self.kit_and_view(kit).open_tag_pane(&key);
        }
        let root = self.model.kits[kit]
            .source
            .as_ref()
            .map(|source| source.source.root_path().to_path_buf());
        let recovery_path = campaign_recovery_path(root.as_deref());
        let mut project =
            ActiveCampaignProject::imported(recovery_path, project_path, &snapshot, now);
        project.captured_revisions = restored_revisions;
        project.recovery_writable = recovery_writable;
        // Already counted in this restore's line: queued again, the next
        // frame's retry fails the same way and replaces that line with its
        // own. Their bytes stay stashed in the project either way.
        project
            .pending_new_overlays
            .retain(|overlay| !unplaceable.contains(&overlay.identity));
        // Trails were staged and applied above, before this project existed, so
        // `apply_pending_history` could not retire the ones a restored document
        // took: the project would go on carrying them as awaiting, re-stage them,
        // and capture them back into the file. Retire those now, and give the
        // ones still staged their identities so their later application does.
        let restore = &mut self.model.kits[kit].restore;
        for (identity, key) in &identity_to_key {
            if !snapshot.history.contains_key(identity) {
                continue;
            }
            if restore.pending_history.contains_key(key) {
                restore.pending_history_identity.insert(key.clone(), identity.clone());
            } else {
                project.awaiting_restore_history.remove(identity);
            }
        }
        let tabs = snapshot.tabs.len();
        let stashed = snapshot.overlays.len();
        self.model.kits[kit].project.active = Some(project);
        self.rekey_legacy_overlays(kit);
        // These overlays have only ever existed in the file the user opened. The
        // recovery file is what every later autosave writes and what the next
        // session picks up, so it is brought level with them now rather than at
        // the mercy of whether anything is edited afterwards.
        if let Err(error) = self.checkpoint_campaign_project(kit, now) {
            self.model.error(format!("Opened the project, but its recovery file failed: {error}"));
            return;
        }
        let restored = if missing == 0 {
            format!("Restored Campaign Evolved project ({tabs} tab(s), {stashed} modified tag(s))")
        } else {
            format!(
                "Restored Campaign Evolved project; skipped {missing} missing or incompatible item(s)"
            )
        };
        self.model.info(match note {
            Some(note) => format!("{restored}. {note}"),
            None => restored,
        });
    }

    /// Schedule a tab's stashed payload instead of parsing it during selection.
    pub(in crate::app) fn open_campaign_overlay_in_background(
        &mut self, kit: usize, key: &str, ctx: &egui::Context,
    ) -> bool {
        let state = &self.model.kits[kit];
        if state.parsed_tags.contains_key(key) {
            return true;
        }
        let Some(overlay) = self.campaign_overlay_for_key(kit, key).cloned() else { return false };
        let state = &mut self.model.kits[kit];
        if !state.project.stash.wait_for(key, &overlay, state.tag_load_epoch) {
            return self.load_campaign_overlay_for_key(kit, key);
        }
        state.disk.cancel_tag_load(key);
        state.loading_tags.insert(key.to_owned());
        if !state.project.stash.gathering_tabs() {
            state.project.stash.read(std::iter::once(&overlay), ctx);
        }
        true
    }

    fn campaign_overlay_for_key(&self, kit: usize, key: &str) -> Option<&CampaignProjectOverlay> {
        let entry = self.model.entry_for_key_in(kit, key)?;
        let (identity, _, _, _) = campaign_entry_project_parts(entry)?;
        self.model.kits[kit].project.active.as_ref()?.overlays.get(&identity)
    }

    /// Open the tag at `key` from the project, if the project has edits of it
    /// stashed. Returns whether it did. The document is there on return,
    /// except while a restore opens its tabs ([`Self::open_restored_tabs`]):
    /// then the tag is parsed on a worker, and its tab loads until it lands.
    pub(in crate::app) fn load_campaign_overlay_for_key(&mut self, kit: usize, key: &str) -> bool {
        if self.model.kits[kit].parsed_tags.contains_key(key) {
            return true;
        }
        let Some(entry) = self.model.entry_for_key_in(kit, key).cloned() else {
            return false;
        };
        let Some(overlay) = self.campaign_overlay_for_key(kit, key).cloned() else {
            return false;
        };
        let state = &mut self.model.kits[kit];
        if state.project.stash.gathering_tabs() && state.project.stash.wait_for(key, &overlay, state.tag_load_epoch) {
            state.loading_tags.insert(key.to_owned());
            return true;
        }
        match state.project.stash.tag(&overlay) {
            Ok(tag) => {
                // Same as a restore: the stashed bytes are this document's
                // serialization already, so autosave need not redo it.
                let document = self.model.stashed_document_for_key(kit, key, tag, &overlay);
                let revision = document.dirty.is_set().then(|| document.content_stamp());
                self.model.kits[kit].parsed_tags.insert(key.to_owned(), document);
                // Only a dirty document is captured; a clean one recorded here
                // would read as undone back to clean on the next capture.
                if let Some(revision) = revision
                    && let Some(project) = self.model.kits[kit].project.active.as_mut()
                {
                    project.captured_revisions.insert(key.to_owned(), revision);
                }
                // This is the other way a stashed document appears -- Export Mod
                // and the review window open it without a tab -- and the trail
                // staged for the key has to land here as much as on the session
                // restore path.
                self.apply_pending_history(kit, key);
                true
            }
            Err(error) => {
                self.model.error(format!("Could not restore {}: {error}", entry.display_path));
                false
            }
        }
    }
}

impl Model {
    /// [`stashed_document`] for the tag at `key`. What its container serves is
    /// read for a new tag only: a shipped one may be a hundred megabytes, and
    /// its stash is an edit whatever they are.
    fn stashed_document_for_key(&self, kit: usize, key: &str, tag: TagFile, overlay: &CampaignProjectOverlay) -> TagDocument {
        let payload = match overlay.kind {
            CampaignProjectTagKind::New => self.container_payload_for_key(kit, key),
            CampaignProjectTagKind::Existing => None,
        };
        let mut document = stashed_document(tag, overlay, payload.as_deref());
        // The tag it is an edit of, or a copy of, is still in its package.
        let state = &self.kits[kit];
        if let Some(source) = state.source.as_ref()
            && let Some(entry) = state.entry_for_key(key)
            && matches!(entry.location, TagEntryLocation::Container { .. })
        {
            let name = crate::core::source::store::tag_file_name(&source.source, entry);
            let saved = source.tags.store().saved_only();
            document.note_stored(saved.version(&name));
        }
        document
    }
}

/// The document a stashed overlay opens as.
///
/// Modified, as a stashed edit is, unless the overlay is a tag Baboon wrote
/// into a container and holds exactly what that container serves (`payload`).
/// Such a copy is stashed while clean only so Export Mod sees it, and its
/// bytes are on disk; opened as modified, it showed an unsaved change nobody
/// made, and Discard, the natural answer to that, deleted the stash that kept
/// it in the next export. An authored tag that was edited after it was
/// written differs from its payload and still opens as modified.
pub(super) fn stashed_document(
    tag: TagFile,
    overlay: &CampaignProjectOverlay,
    payload: Option<&[u8]>,
) -> TagDocument {
    let written = overlay.kind == CampaignProjectTagKind::New
        && payload.is_some_and(|payload| payload == overlay.bytes.as_slice());
    if written {
        TagDocument::clean(tag)
    } else {
        TagDocument::modified(tag)
    }
}
