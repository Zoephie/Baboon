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
    ///
    /// All of it here and now: [`Self::gather_campaign_project`], then
    /// [`ProjectCapture::finish`], then the project takes the result.
    /// Autosave runs the middle step on a worker instead when it has
    /// anything to serialize.
    pub(in crate::app) fn capture_campaign_project_past_failures(
        &mut self,
        kit: usize,
        now: f64,
        failures: &mut Vec<String>,
    ) -> Result<Option<CampaignProjectSnapshot>, String> {
        let Some(capture) = self.gather_campaign_project(kit, now) else {
            return Ok(None);
        };
        Ok(Some(self.finish_campaign_capture_here(kit, capture, failures)))
    }

    /// Finish a gathered capture on this thread and let the project take
    /// it: its overlays become the project's, and the documents serialized
    /// count as captured at the stamps they had.
    pub(in crate::app) fn finish_campaign_capture_here(
        &mut self,
        kit: usize,
        capture: ProjectCapture,
        failures: &mut Vec<String>,
    ) -> CampaignProjectSnapshot {
        let mut now_captured = capture.now_captured.clone();
        let finished = capture.finish();
        failures.extend(finished.failures);
        for encoded in &finished.encoded {
            if encoded.record {
                now_captured.insert(encoded.key.clone(), encoded.stamp);
            }
        }
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            project.overlays.clone_from(&finished.snapshot.overlays);
            project.captured_revisions = now_captured;
        }
        finished.snapshot
    }

    /// Everything a capture of this kit's project reads from the session,
    /// on the UI thread: the overlays carried over, the documents whose
    /// bytes still have to be made (shared, not serialized here), each open
    /// document's journal as its steps stand, the tabs and folders. `None`
    /// when the kit is not a Campaign Evolved container source.
    pub(in crate::app) fn gather_campaign_project(&mut self, kit: usize, now: f64) -> Option<ProjectCapture> {
        // This kit's source, not the active one: autosave runs for every kit.
        let source = self.model.kits[kit].source.as_ref()?;
        let TagSource::IoStoreContainerSet { root, .. } = &source.source else {
            return None;
        };
        let source_path = root.clone();
        let game = source
            .game
            .unwrap_or(GameId::CampaignEvolved);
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
        let mut pending = Vec::new();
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
                                let (tag, stamp) = document.share();
                                pending.push(PendingOverlay {
                                    key: key.clone(),
                                    display_path: entry.display_path.clone(),
                                    identity,
                                    group_tag: entry.group_tag,
                                    logical_path,
                                    kind,
                                    package,
                                    copied_from: copied_from_of(entry),
                                    tag,
                                    stamp,
                                    record: false,
                                });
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
            let (tag, stamp) = document.share();
            pending.push(PendingOverlay {
                key: key.clone(),
                display_path: entry.display_path.clone(),
                identity,
                group_tag: entry.group_tag,
                logical_path,
                kind,
                package,
                copied_from: copied_from_of(entry),
                tag,
                stamp,
                record: true,
            });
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
        // history the user may want on the other side of a restart. The steps
        // are taken as they stand (shared); their bytes are made in `finish`.
        let mut journals = Vec::new();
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
            journals.push(JournalCapture {
                identity,
                undo: undo.to_vec(),
                redo: redo.to_vec(),
                revision: document.journal.revision(),
            });
        }
        // Trails the file has and no open document does: a tag the user has not
        // clicked since the restart still has its history, and leaving it out of
        // the snapshot is what made the next autosave delete it.
        let awaiting = self.model.kits[kit]
            .project
            .active
            .as_ref()
            .map(|project| project.awaiting_restore_history.clone())
            .unwrap_or_default();
        Some(ProjectCapture {
            game,
            source_path,
            selected_identity,
            tabs,
            overlays,
            pending,
            journals,
            awaiting,
            folders: self.model.kits[kit].pending_container_folders.clone(),
            now_captured,
        })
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

/// A document whose overlay bytes a capture still has to make, shared as it
/// stood when the capture was gathered.
pub(in crate::app) struct PendingOverlay {
    key: String,
    display_path: String,
    identity: String,
    group_tag: u32,
    logical_path: String,
    kind: CampaignProjectTagKind,
    package: Option<String>,
    copied_from: Option<String>,
    tag: Arc<blam_tags::TagFile>,
    stamp: crate::core::document::ContentStamp,
    /// Whether the document counts as captured at `stamp` once its bytes are
    /// made: a dirty document does; a clean authored copy, rewritten to the
    /// bytes it now matches, does not.
    record: bool,
}

/// One open document's journal as a capture found it.
pub(in crate::app) struct JournalCapture {
    identity: String,
    undo: Vec<crate::app::Snapshot>,
    redo: Vec<crate::app::Snapshot>,
    revision: u64,
}

/// A project capture gathered on the UI thread
/// ([`Baboon::gather_campaign_project`]), with the serializing and hashing
/// still to do ([`Self::finish`]), which runs on whichever thread holds it.
pub(in crate::app) struct ProjectCapture {
    game: GameId,
    source_path: PathBuf,
    selected_identity: Option<String>,
    tabs: Vec<CampaignProjectTab>,
    /// The project's overlays as they carry over: a shipped tag undone back
    /// to the original has lost its own.
    pub(in crate::app) overlays: HashMap<String, CampaignProjectOverlay>,
    pending: Vec<PendingOverlay>,
    journals: Vec<JournalCapture>,
    awaiting: BTreeMap<String, TagHistory>,
    folders: std::collections::BTreeSet<String>,
    /// The dirty documents carried over unchanged, at the stamps their
    /// overlays were made from.
    pub(in crate::app) now_captured: HashMap<String, crate::core::document::ContentStamp>,
}

/// A document [`ProjectCapture::finish`] made overlay bytes for.
pub(in crate::app) struct EncodedOverlay {
    pub(in crate::app) key: String,
    pub(in crate::app) identity: String,
    pub(in crate::app) stamp: crate::core::document::ContentStamp,
    pub(in crate::app) record: bool,
}

/// What [`ProjectCapture::finish`] made: the snapshot to write, the
/// documents it serialized, and why any would not serialize.
pub(in crate::app) struct FinishedCapture {
    pub(in crate::app) snapshot: CampaignProjectSnapshot,
    pub(in crate::app) encoded: Vec<EncodedOverlay>,
    pub(in crate::app) failures: Vec<String>,
}

impl ProjectCapture {
    /// Whether [`Self::finish`] has anything to serialize: a document's
    /// overlay, or a history step whose bytes are not made yet. Without, it
    /// is cheap enough for the UI thread.
    pub(in crate::app) fn needs_encoding(&self) -> bool {
        !self.pending.is_empty()
            || self
                .journals
                .iter()
                .any(|journal| journal.undo.iter().chain(&journal.redo).any(|step| !step.has_bytes()))
    }

    /// Serialize and hash what the capture gathered, and put the snapshot
    /// together: each pending document's overlay bytes and digest, each
    /// history step's bytes (made once per step and kept with it), the
    /// history trimmed to what may be written. The same result on any
    /// thread.
    pub(in crate::app) fn finish(self) -> FinishedCapture {
        let mut overlays = self.overlays;
        let mut encoded = Vec::new();
        let mut failures = Vec::new();
        for pending in self.pending {
            let bytes = match pending.tag.write_to_bytes() {
                Ok(bytes) => bytes,
                Err(error) => {
                    failures.push(format!("Could not serialize {}: {error}", pending.display_path));
                    continue;
                }
            };
            overlays.insert(
                pending.identity.clone(),
                CampaignProjectOverlay {
                    identity: pending.identity.clone(),
                    group_tag: pending.group_tag,
                    logical_path: pending.logical_path,
                    kind: pending.kind,
                    package: pending.package,
                    digest: overlay_digest(&bytes),
                    bytes: Arc::new(bytes),
                    copied_from: pending.copied_from,
                },
            );
            encoded.push(EncodedOverlay {
                key: pending.key,
                identity: pending.identity,
                stamp: pending.stamp,
                record: pending.record,
            });
        }
        let mut history: BTreeMap<String, TagHistory> = BTreeMap::new();
        for journal in self.journals {
            // A tag step's bytes are made the first time a capture asks and
            // kept with the step, so each step is serialized once, not every
            // tick; shared with the journal rather than copied. A step whose
            // tag cannot be serialized stays in memory only.
            let step = |snapshot: &crate::app::Snapshot| {
                snapshot.bytes().map(|bytes| HistoryStep {
                    id: snapshot.id,
                    label: snapshot.label.clone(),
                    bytes,
                })
            };
            history.insert(
                journal.identity,
                TagHistory {
                    undo: journal.undo.iter().filter_map(step).collect(),
                    redo: journal.redo.iter().filter_map(step).collect(),
                    revision: journal.revision,
                },
            );
        }
        for (identity, entry) in self.awaiting {
            history.entry(identity).or_insert(entry);
        }
        trim_history_for_disk(&mut history, HISTORY_STEP_LIMIT, HISTORY_BYTE_BUDGET);
        FinishedCapture {
            snapshot: CampaignProjectSnapshot {
                game: self.game,
                source_path: self.source_path,
                selected_identity: self.selected_identity,
                tabs: self.tabs,
                overlays,
                history,
                folders: self.folders,
            },
            encoded,
            failures,
        }
    }
}
