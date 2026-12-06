//! Overlays and the stash: authored packages, pending history, legacy rekeys
//! and adopting stashed new tags.

use super::*;

impl Baboon {
    /// The canonical package path of a container entry Baboon authored, or
    /// `None` for one the game ships.
    ///
    /// Answered from the duplicate ledger, which is the only persistent record
    /// that a copy was made and is already what gates deletion. Resolved by the
    /// container's `.utoc` path and the payload's own path, so a copy stays
    /// recognisable across remounts that reorder the container list.
    pub(in crate::app) fn authored_package_for_entry(
        &self,
        kit: usize,
        entry: &TagEntry,
    ) -> Option<String> {
        let TagEntryLocation::Container {
            container,
            rel_path,
        } = &entry.location
        else {
            return None;
        };
        let source = self.model.kits.get(kit)?.source.as_ref()?;
        let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
            return None;
        };
        let utoc = &containers.get(*container)?.utoc_path;
        self.tag_ops.created_tags
            .find(utoc, rel_path)
            .map(|record| record.package_path.clone())
    }

    /// Give a freshly restored document the undo history the project kept for
    /// it, if any is still waiting.
    ///
    /// Called wherever a document appears during a restore — the synchronous
    /// path for a stashed edit, and the worker result for a tab that had to be
    /// read back off disk. Taking the history rather than copying it means a
    /// document reopened later in the same session does not get a second, stale
    /// copy of it.
    pub(in crate::app) fn apply_pending_history(&mut self, kit: usize, key: &str) {
        let Some(history) = self.model.kits[kit].restore.pending_history.remove(key) else {
            return;
        };
        // A live journal is what capture reads from now on, so the adopted copy is
        // retired. Keeping it would carry rows this session goes on to discard.
        if let Some(identity) = self.model.kits[kit].restore.pending_history_identity.remove(key)
            && let Some(project) = self.model.kits[kit].project.active.as_mut()
        {
            project.awaiting_restore_history.remove(&identity);
        }
        let Some(document) = self.model.kits[kit].parsed_tags.get_mut(key) else {
            return;
        };
        let steps = |steps: Vec<HistoryStep>| {
            steps
                .into_iter()
                .map(|step| crate::app::Snapshot::restored(step.id, step.bytes, step.label))
                .collect::<Vec<_>>()
        };
        document
            .journal
            .restore(steps(history.undo), steps(history.redo));
        document.note_history_replaced();
    }

    /// Stash a tag Baboon just wrote into a container as new content.
    ///
    /// A duplicate is registered as a *clean* document — the copy really is on
    /// disk, so flagging it dirty would claim an unsaved change that does not
    /// exist — and only dirty documents are captured. Without this the copy is
    /// invisible to Export Mod until it is edited, and a mod exported under a
    /// different name would silently leave it behind.
    pub(in crate::app) fn stash_authored_tag(
        &mut self,
        kit: usize,
        entry: &TagEntry,
        package: String,
        bytes: Vec<u8>,
        now: f64,
    ) {
        let Some((identity, logical_path, kind, package)) =
            campaign_entry_project_parts_with(entry, Some(package))
        else {
            return;
        };
        self.ensure_campaign_project(kit, now);
        let Some(project) = self.model.kits[kit].project.active.as_mut() else {
            return;
        };
        project.overlays.insert(
            identity.clone(),
            CampaignProjectOverlay {
                identity,
                group_tag: entry.group_tag,
                logical_path,
                kind,
                package,
                digest: overlay_digest(&bytes),
                bytes: Arc::new(bytes),
                copied_from: copied_from_of(entry),
            },
        );
    }

    pub(super) fn ensure_campaign_project(&mut self, kit: usize, now: f64) {
        // A held project open is deciding what becomes of the recovery file;
        // adopting it now would settle the question behind the user's back.
        if !self.model.current_source_is_campaign_project_capable(kit)
            || self.model.kits[kit].project.active.is_some()
            || self.model.kits[kit].project.held_open.is_some()
        {
            return;
        }
        let root = self.model.kits[kit]
            .source
            .as_ref()
            .map(|source| source.source.root_path().to_path_buf());
        adopt_legacy_recovery_file(root.as_deref());
        let path = campaign_recovery_path(root.as_deref());
        // Adopt the recovery file already sitting at this path rather than
        // starting empty. It holds this very source's stashed edits, and it is
        // keyed by a hash of the source root, so a file being there at all
        // means it belongs to this install.
        //
        // Starting fresh made the file write-only: the first autosave, within
        // a second of the source mounting, overwrote everything stashed in
        // earlier sessions. Only a session restore or File > Open Baboon
        // Project ever read one back.
        let mut recovery_writable = true;
        let restored = match load_campaign_project_upgrading(&path) {
            // A snapshot recorded for a different source would mean a hash
            // collision; ignore it rather than serve one install's edits to
            // another.
            Ok((snapshot, upgraded))
                if root
                    .as_deref()
                    .is_none_or(|root| recovery_source_matches(&snapshot.source_path, root)) =>
            {
                Some((snapshot, upgraded))
            }
            // Everything else is a file we could not adopt, and it holds this
            // source's stashed edits. Starting fresh used to be the same as
            // deleting them: the first autosave replaced the file wholesale.
            outcome => {
                let reason = match outcome {
                    Ok(_) => "it records a different source".to_owned(),
                    Err(error) => error,
                };
                match set_recovery_file_aside(&path, now) {
                    SetAside::Nothing => None,
                    SetAside::Moved(kept) => {
                        self.model.error(format!(
                            "Could not read this workspace's stashed edits ({reason}). They are kept at {}, and nothing will overwrite that file.",
                            kept.display()
                        ));
                        None
                    }
                    SetAside::Blocked => {
                        recovery_writable = false;
                        self.model.error(format!(
                            "Could not read the stashed edits at {}, and could not move that file aside: autosave is off for this workspace until it is repaired or deleted.",
                            path.display()
                        ));
                        None
                    }
                }
            }
        };
        self.model.kits[kit].project.active = Some(match &restored {
            // The file still holds an older version's rows: the first save
            // rewrites all of it rather than reconciling against it.
            Some((snapshot, true)) => ActiveCampaignProject {
                saved_digests: None,
                last_saved_fingerprint: Vec::new(),
                ..ActiveCampaignProject::adopted(path, snapshot, now)
            },
            Some((snapshot, false)) => ActiveCampaignProject::adopted(path, snapshot, now),
            None => ActiveCampaignProject::fresh(path, now),
        });
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            project.recovery_writable = recovery_writable;
        }
        self.rekey_legacy_overlays(kit);
        let restored = restored.map(|(snapshot, _)| snapshot);
        // Folders the user made last session. Nothing else brings them back:
        // they are not in any pak, so the mount cannot re-derive them.
        if let Some(folders) = restored.as_ref().map(|snapshot| snapshot.folders.clone()) {
            self.adopt_project_container_folders(kit, folders);
        }
        if let Some(count) = restored
            .as_ref()
            .map(|snapshot| snapshot.overlays.len())
            .filter(|count| *count > 0)
        {
            self.model.info(format!(
                "Restored {count} stashed modification(s) from this workspace's last session"
            ));
        }
        // The undo trails the same file carried. `adopted()` recorded their rows
        // as on-disk, so anything capture cannot see would be deleted; staging is
        // what gets them back into the documents that do open.
        self.stage_awaiting_restore_history(kit);
    }

    /// File every overlay and adopted undo trail that an older build stored
    /// under a legacy identity (see `legacy_campaign_identity`) under its
    /// tag's current identity instead.
    ///
    /// Only the identity lookup knows the legacy form. Everything that goes by
    /// key (opening the tag, Delete Stashed Edits, the close prompt's count)
    /// builds the current identity and missed such an overlay, and the next
    /// capture then stashed a second one beside it that resolved to the same
    /// tag. Moved once, at adoption, those lookups can stay exact. The file
    /// still holds the old rows, so its next write replaces every row.
    pub(super) fn rekey_legacy_overlays(&mut self, kit: usize) {
        let Some(project) = self.model.kits[kit].project.active.as_ref() else {
            return;
        };
        let identities: Vec<String> = project
            .overlays
            .keys()
            .chain(project.awaiting_restore_history.keys())
            .cloned()
            .collect();
        let mut moves = Vec::new();
        for identity in identities {
            let Some(entry) = self.model.campaign_entry_for_identity(kit, &identity) else {
                continue;
            };
            let authored = self.authored_package_for_entry(kit, &entry);
            let Some((current, logical_path, ..)) = campaign_entry_project_parts_with(&entry, authored)
            else {
                continue;
            };
            if current != identity {
                moves.push((identity, current, logical_path));
            }
        }
        if moves.is_empty() {
            return;
        }
        let Some(project) = self.model.kits[kit].project.active.as_mut() else {
            return;
        };
        for (legacy, current, logical_path) in moves {
            // One already filed under the current identity was written by a
            // newer build, after the legacy one, so it is the one kept.
            if let Some(mut overlay) = project.overlays.remove(&legacy)
                && !project.overlays.contains_key(&current)
            {
                overlay.identity.clone_from(&current);
                overlay.logical_path = logical_path;
                project.overlays.insert(current.clone(), overlay);
            }
            if let Some(history) = project.awaiting_restore_history.remove(&legacy) {
                project.awaiting_restore_history.entry(current).or_insert(history);
            }
        }
        project.saved_digests = None;
    }

    /// Put adopted undo trails where `apply_pending_history` can reach them.
    ///
    /// A trail is keyed in the file by project identity and applied by document
    /// key, and that key only exists once the source has listed the entry -- while
    /// the recovery file is adopted the moment the source mounts. An identity that
    /// cannot be resolved yet stays in `awaiting_restore_history`, which is also
    /// what holds its rows through a capture; this is retried from the autosave
    /// tick, so it lands as soon as the index does.
    pub(super) fn stage_awaiting_restore_history(&mut self, kit: usize) {
        let awaiting: Vec<(String, TagHistory)> = self
            .model
            .kits[kit]
            .project
            .active
            .as_ref()
            .map(|project| {
                project
                    .awaiting_restore_history
                    .iter()
                    .map(|(identity, history)| (identity.clone(), history.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if awaiting.is_empty() {
            return;
        }
        for (identity, history) in awaiting {
            let Some(entry) = self.model.campaign_entry_for_identity(kit, &identity) else {
                continue;
            };
            self.model.kits[kit]
                .restore
                .pending_history
                .insert(entry.key.clone(), history);
            self.model.kits[kit]
                .restore
                .pending_history_identity
                .insert(entry.key, identity);
        }
    }

    /// Put stashed new tags back into the browser.
    ///
    /// Runs until each queued overlay is either placed or already there. An
    /// overlay is left queued while the source is still loading -- the names and
    /// the template container are read from it -- and dropped once it resolves,
    /// so a tag adopted by `File > Open Baboon Project`, which registers them
    /// itself, is not registered twice.
    ///
    /// Scoped to the focused kit: registration writes through the active source.
    /// A background kit's queue waits until that kit is focused, which is before
    /// anything can be exported from it.
    pub(super) fn adopt_pending_new_overlays(&mut self, kit: usize) {
        if kit != self.model.active
            || self.model.kits[kit]
                .project.active
                .as_ref()
                .is_none_or(|project| project.pending_new_overlays.is_empty())
        {
            return;
        }
        let queued = self.model.kits[kit]
            .project.active
            .as_ref()
            .map(|project| project.pending_new_overlays.clone())
            .unwrap_or_default();
        let mut adopted = 0usize;
        let mut still_pending = Vec::new();
        let mut failed = Vec::new();
        for overlay in queued {
            if self
                .model.campaign_entry_for_identity(kit, &overlay.identity)
                .is_some()
            {
                continue;
            }
            // Only "not yet" stays queued. A failure used to stay queued too,
            // and this runs every frame: one overlay that could never be placed
            // redid the entry scans and the tag parse every frame, for good.
            // Its bytes stay stashed in the project either way.
            let (entry, tag) = match self.model.new_overlay_entry(kit, &overlay) {
                OverlayAdoption::Ready(entry, tag) => (entry, tag),
                OverlayAdoption::NotYet => {
                    still_pending.push(overlay);
                    continue;
                }
                OverlayAdoption::Failed(reason) => {
                    failed.push(format!("{}: {reason}", overlay.logical_path));
                    continue;
                }
            };
            let key = entry.key.clone();
            self.stash_in_memory_tag(entry, *tag);
            // The document was parsed from the overlay's own bytes, so the
            // project already holds its serialization -- recording that spares
            // the next autosave from writing every adopted tag out again.
            if let Some(revision) = self.model.kits[kit]
                .parsed_tags
                .get(&key)
                .map(|document| document.content_stamp())
                && let Some(project) = self.model.kits[kit].project.active.as_mut() {
                    project.captured_revisions.insert(key, revision);
                }
            adopted += 1;
        }
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            project.pending_new_overlays = still_pending;
        }
        // One line for both, so a failure does not hide what was restored.
        let restored =
            format!("Restored {adopted} stashed new tag(s) from this workspace's last session");
        let lost = |could: &str| {
            format!(
                "{could} not restore {} stashed new tag(s) (still saved in the project): {}",
                failed.len(),
                failed.join("; ")
            )
        };
        match (adopted > 0, failed.is_empty()) {
            (true, true) => self.model.info(restored),
            (true, false) => self.model.error(format!("{restored}; {}", lost("could"))),
            (false, false) => self.model.error(lost("Could")),
            (false, true) => {}
        }
    }
}
