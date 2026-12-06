//! Capturing a kit's project, refreshing its modified tags, and forgetting or
//! clearing stashed overlays.

use super::*;

impl Baboon {
    /// This kit's project as it stands, or why one tag of it would not
    /// serialize. Saving, checkpoints and export take it whole or not at all;
    /// autosave goes on without the failing tag (see
    /// [`Self::capture_campaign_project_past_failures`]).
    pub(in crate::app) fn capture_campaign_project(
        &mut self,
        kit: usize,
        now: f64,
    ) -> Result<Option<CampaignProjectSnapshot>, String> {
        let mut failures = Vec::new();
        let snapshot = self.capture_campaign_project_past_failures(kit, now, &mut failures)?;
        if !failures.is_empty() {
            return Err(failures.join("; "));
        }
        Ok(snapshot)
    }

    /// [`Self::capture_campaign_project`], going on past a document that
    /// will not serialize: its overlay keeps the bytes it last captured, and
    /// why it failed goes into `failures`. One bad tag used to stop every
    /// other tag's edits reaching the recovery file, and each retry
    /// serialized again every document it reached before the bad one.
    pub(in crate::app) fn capture_campaign_project_past_failures(
        &mut self,
        kit: usize,
        now: f64,
        failures: &mut Vec<String>,
    ) -> Result<Option<CampaignProjectSnapshot>, String> {
        // This kit's source, not the active one: autosave runs for every kit.
        let Some(source) = self.model.kits[kit].source.as_ref() else {
            return Ok(None);
        };
        let TagSource::IoStoreContainerSet { root, .. } = &source.source else {
            return Ok(None);
        };
        let source_path = root.clone();
        let game = source
            .game
            .unwrap_or(GameId::CampaignEvolved)
            .as_str()
            .to_owned();
        self.ensure_campaign_project(kit, now);
        // The source may have listed entries since the file was adopted, which is
        // what makes an adopted trail applyable to a document.
        self.stage_awaiting_restore_history(kit);
        let mut overlays = self.model.kits[kit]
            .project.active
            .as_ref()
            .map(|project| project.overlays.clone())
            .unwrap_or_default();

        // What each dirty document's bytes were captured from last time, so a
        // document nobody has touched since is carried over instead of being
        // serialized again. Autosave runs twice a second whether or not
        // anything was edited, and a stashed 105 MiB animation graph costs
        // ~100 ms to write out.
        let captured = self.model.kits[kit]
            .project.active
            .as_ref()
            .map(|project| project.captured_revisions.clone())
            .unwrap_or_default();
        let mut now_captured: HashMap<String, crate::core::document::ContentStamp> = HashMap::new();
        for (key, document) in &self.model.kits[kit].parsed_tags {
            if !document.dirty.is_set() {
                // Captured dirty last time and clean now: undone back to how it
                // was loaded, or saved into its container. The overlay holds
                // the edit that is gone, and left there it would mark the tag
                // modified, go into Export Mod and come back on the next
                // launch. A tag the game ships drops it; a copy Baboon wrote
                // keeps one, since that is what puts it in Export Mod, but with
                // the bytes the document now matches.
                if captured.contains_key(key)
                    && let Some(entry) = self.model.entry_for_key_in(kit, key)
                    && matches!(entry.location, TagEntryLocation::Container { .. })
                {
                    let authored = self.authored_package_for_entry(kit, entry);
                    if let Some((identity, logical_path, kind, package)) =
                        campaign_entry_project_parts_with(entry, authored)
                    {
                        match kind {
                            CampaignProjectTagKind::Existing => {
                                overlays.remove(&identity);
                            }
                            CampaignProjectTagKind::New => {
                                let bytes = match document.tag().write_to_bytes() {
                                    Ok(bytes) => bytes,
                                    Err(error) => {
                                        failures.push(format!(
                                            "Could not serialize {}: {error}",
                                            entry.display_path
                                        ));
                                        continue;
                                    }
                                };
                                overlays.insert(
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
                        }
                    }
                }
                continue;
            }
            let Some(entry) = self.model.entry_for_key_in(kit, key) else {
                continue;
            };
            let authored = self.authored_package_for_entry(kit, entry);
            let Some((identity, logical_path, kind, package)) =
                campaign_entry_project_parts_with(entry, authored)
            else {
                continue;
            };
            let revision = document.content_stamp();
            if captured.get(key) == Some(&revision) && overlays.contains_key(&identity) {
                now_captured.insert(key.clone(), revision);
                continue;
            }
            // Not recorded as captured until it is, so the next capture tries
            // it again rather than carrying its stale overlay as current.
            let bytes = match document.tag().write_to_bytes() {
                Ok(bytes) => bytes,
                Err(error) => {
                    failures.push(format!("Could not serialize {}: {error}", entry.display_path));
                    continue;
                }
            };
            now_captured.insert(key.clone(), revision);
            overlays.insert(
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

        // Floating tabs are gone with the tab rack — the tiles tree is the
        // whole open set now, so nothing is recorded as floating.
        let mut tabs = Vec::new();
        for key in &self.model.kits[kit].open_tabs {
            let Some(entry) = self.model.entry_for_key_in(kit, key) else {
                continue;
            };
            let authored = self.authored_package_for_entry(kit, entry);
            let Some((identity, logical_path, kind, package)) =
                campaign_entry_project_parts_with(entry, authored)
            else {
                continue;
            };
            tabs.push(CampaignProjectTab {
                identity,
                label: entry.display_path.clone(),
                group_tag: entry.group_tag,
                logical_path,
                kind,
                package,
                floating: false,
            });
        }
        let selected_identity = self.model.kits[kit].selected_key.as_ref().and_then(|key| {
            self.model.entry_for_key_in(kit, key)
                .and_then(campaign_entry_project_parts)
                .map(|(identity, _, _, _)| identity)
        });
        // Every open document's undo trail, not just the edited ones: a tag
        // whose edits were undone back to the original is still a tag whose
        // history the user may want on the other side of a restart.
        let mut history: BTreeMap<String, TagHistory> = BTreeMap::new();
        for (key, document) in &self.model.kits[kit].parsed_tags {
            let (undo, redo) = document.journal.stacks();
            if undo.is_empty() && redo.is_empty() {
                continue;
            }
            let Some(entry) = self.model.entry_for_key_in(kit, key) else {
                continue;
            };
            let Some((identity, ..)) = campaign_entry_project_parts(entry) else {
                continue;
            };
            // A tag step's bytes are made the first time a capture asks and
            // kept with the step, so each step is serialized once, not every
            // tick; shared with the journal rather than copied — this runs
            // twice a second. A step whose tag cannot be serialized stays in
            // memory only.
            let step = |snapshot: &crate::app::Snapshot| {
                snapshot.bytes().map(|bytes| HistoryStep {
                    id: snapshot.id,
                    label: snapshot.label.clone(),
                    bytes,
                })
            };
            history.insert(
                identity,
                TagHistory {
                    undo: undo.iter().filter_map(step).collect(),
                    redo: redo.iter().filter_map(step).collect(),
                    revision: document.journal.revision(),
                },
            );
        }
        // Trails the file has and no open document does: a tag the user has not
        // clicked since the restart still has its history, and leaving it out of
        // the snapshot is what made the next autosave delete it.
        if let Some(project) = self.model.kits[kit].project.active.as_ref() {
            for (identity, entry) in &project.awaiting_restore_history {
                history
                    .entry(identity.clone())
                    .or_insert_with(|| entry.clone());
            }
        }
        trim_history_for_disk(&mut history, HISTORY_STEP_LIMIT, HISTORY_BYTE_BUDGET);
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            project.overlays.clone_from(&overlays);
            project.captured_revisions = now_captured;
        }
        Ok(Some(CampaignProjectSnapshot {
            game,
            source_path,
            selected_identity,
            tabs,
            overlays,
            history,
            folders: self.model.kits[kit].pending_container_folders.clone(),
        }))
    }

    /// Refresh this kit's set of modified tags if anything has changed since it
    /// was last built.
    ///
    /// The signature is the identity of everything that would land in the set:
    /// the dirty documents' keys and the stashed overlays' identities, and the
    /// kit's generation for the entries they resolve against. The first two are
    /// small — a handful of entries — so building and comparing it every frame
    /// is far cheaper than the entry lookups the rebuild performs.
    pub(in crate::app) fn refresh_modified_tags(&mut self, kit: usize) {
        // This runs every frame, so the signature is a hash over borrowed
        // keys rather than a sorted copy of every one of them.
        let signature = Some(modified_signature(
            self.model.kits[kit]
                .parsed_tags
                .iter()
                .filter(|(_, document)| document.dirty.is_set())
                .map(|(key, _)| key.as_str()),
            self.model.kits[kit]
                .project
                .active
                .as_ref()
                .into_iter()
                .flat_map(|project| project.overlays.keys().map(String::as_str)),
            // The set maps keys to entries, so a new entry set can resolve
            // keys the old one could not, with the keys themselves unchanged.
            // Every change to the entry set bumps the generation.
            self.model.kits[kit].generation,
        ));
        if signature == self.views[self.model.kits[kit].id].browser.modified_signature {
            return;
        }
        let mut modified = ModifiedTags::default();
        let dirty_keys: Vec<String> = self.model.kits[kit]
            .parsed_tags
            .iter()
            .filter(|(_, document)| document.dirty.is_set())
            .map(|(key, _)| key.clone())
            .collect();
        for key in dirty_keys {
            if let Some(entry) = self.model.entry_for_key_in(kit, &key) {
                modified.insert(entry);
            }
        }
        // Stashed tags need not be open, so they are resolved from the project
        // rather than from the open documents.
        let identities: Vec<String> = self.model.kits[kit]
            .project.active
            .as_ref()
            .map(|project| project.overlays.keys().cloned().collect())
            .unwrap_or_default();
        for identity in identities {
            if let Some(entry) = self.model.campaign_entry_for_identity(kit, &identity) {
                modified.insert(&entry);
            }
        }
        self.views[self.model.kits[kit].id].browser.modified_tags = std::sync::Arc::new(modified);
        self.views[self.model.kits[kit].id].browser.modified_signature = signature;
    }

    /// Forget one tag's stashed overlay, so the tag reads as its source has it
    /// again. Returns whether anything was stashed for it.
    ///
    /// Overlays are otherwise only ever inserted: without this, clearing a
    /// document's dirty flag left the edited bytes in the project and reopening
    /// the tag brought them straight back.
    pub(in crate::app) fn forget_campaign_overlay(&mut self, kit: usize, key: &str) -> bool {
        let Some(entry) = self.model.entry_for_key_in(kit, key).cloned() else {
            return false;
        };
        let Some((identity, ..)) = campaign_entry_project_parts(&entry) else {
            return false;
        };
        self.model.kits[kit]
            .project.active
            .as_mut()
            .is_some_and(|project| project.overlays.remove(&identity).is_some())
    }

    /// Throw away what this kit's project holds for one tag the user is
    /// discarding: its stashed overlay, and any undo trail adopted from the
    /// recovery file that has not reached a journal yet. Returns whether there
    /// was an overlay.
    ///
    /// The trail matters because the tag reloads as the game ships it: handed
    /// that document, `apply_pending_history` would put the discarded edits back
    /// one Undo away, and capture would carry them on into the file. A rename or
    /// a delete forgets only the overlay (`forget_campaign_overlay`); a rename
    /// moves the trail to the new key instead.
    pub(in crate::app) fn discard_campaign_stash_for(&mut self, kit: usize, key: &str) -> bool {
        let identity = self
            .model
            .entry_for_key_in(kit, key)
            .and_then(campaign_entry_project_parts)
            .map(|(identity, ..)| identity);
        let had_overlay = self.forget_campaign_overlay(kit, key);
        let restore = &mut self.model.kits[kit].restore;
        restore.pending_history.remove(key);
        let staged = restore.pending_history_identity.remove(key);
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            for identity in identity.iter().chain(staged.iter()) {
                project.awaiting_restore_history.remove(identity);
            }
        }
        had_overlay
    }

    /// Forget every stashed overlay in this kit's project, and every adopted undo
    /// trail not yet in a journal, returning how many tags were carrying an
    /// overlay. The trails go for the reason [`Self::discard_campaign_stash_for`]
    /// gives for one tag.
    pub(in crate::app) fn forget_all_campaign_overlays(&mut self, kit: usize) -> usize {
        let restore = &mut self.model.kits[kit].restore;
        restore.pending_history.clear();
        restore.pending_history_identity.clear();
        let Some(project) = self.model.kits[kit].project.active.as_mut() else {
            return 0;
        };
        project.awaiting_restore_history.clear();
        let count = project.overlays.len() + project.pending_new_overlays.len();
        project.overlays.clear();
        // New tags still waiting to be placed are stash too: left here, the
        // next tick placed them again into the workspace just cleared.
        project.pending_new_overlays.clear();
        count
    }

    /// Throw away everything this workspace has not written into the game:
    /// every stashed overlay and every unsaved document. The tags then reload
    /// exactly as the game ships them.
    pub(in crate::app) fn clear_campaign_stash(&mut self, kit: usize, ctx: &egui::Context) {
        self.focus_kit(kit);
        let stashed = self.forget_all_campaign_overlays(kit);
        // A new tag's document is its only copy, so dropping it below leaves
        // its browser row (and tab) pointing at nothing, which then fails to
        // load. Those rows go with their documents, before the tabs are
        // reopened.
        let new_tags: Vec<String> = self.model.kits[kit]
            .source
            .as_ref()
            .map(|source| {
                source
                    .entries
                    .iter()
                    .filter(|entry| matches!(entry.location, TagEntryLocation::NewContainer { .. }))
                    .map(|entry| entry.key.clone())
                    .collect()
            })
            .unwrap_or_default();
        for key in &new_tags {
            self.forget_new_container_entry(kit, key);
        }
        let open = self.model.kits[kit].open_tabs.clone();
        // Every parsed document goes, not just the dirty ones: a document
        // opened from the project reads clean while still holding the stashed
        // bytes, so keeping it would put the edits straight back.
        {
            let kit_state = &mut self.model.kits[kit];
            let view = &mut self.views[kit_state.id];
            kit_state.parsed_tags.clear();
            kit_state.loading_tags.clear();
            view.caches.bitmap_previews.clear();
            view.caches.model_previews.clear();
            view.find_filter_applied.clear();
            view.edit_buffers.clear();
        }
        let now = ctx.input(|input| input.time);
        if let Err(error) = self.checkpoint_campaign_project(kit, now) {
            self.model.error(format!("Could not update the Campaign Evolved project: {error}"));
            return;
        }
        for key in open {
            self.select_entry(key, &ctx.clone());
        }
        self.model.info(match stashed {
            0 => "Cleared this workspace's unsaved modifications".to_owned(),
            1 => "Cleared 1 stashed modification".to_owned(),
            n => format!("Cleared {n} stashed modifications"),
        });
    }

    /// Whether this kit's recovery file must not be written at all: it could be
    /// neither read nor moved aside when the project was adopted, so it holds
    /// stashed edits nobody has in memory and any write would delete them. Every
    /// path that writes the recovery file asks this -- the autosave tick and every
    /// checkpoint (tab close, kit switch, export, clear stash, project open) -- so
    /// none of them can be the one that forgets. Cleared only when the project is
    /// adopted again, on the next source load.
    pub(super) fn recovery_write_blocked(&self, kit: usize) -> bool {
        self.model.kits[kit]
            .project
            .active
            .as_ref()
            .is_some_and(|project| !project.recovery_writable)
    }

    /// Record the session file after a project save, saying so when it
    /// fails: a session that silently stops being recorded reopens an older
    /// set of workspaces after the next crash.
    pub(super) fn record_last_session(&mut self) {
        if let Some(session) = self.current_session_state()
            && let Err(error) = save_last_session(&session)
        {
            self.model.error(format!("The session could not be recorded: {error}"));
        }
    }
}
