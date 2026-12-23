//! Selecting and loading tags: opening a tag's document and the loads behind
//! it, taking in a tag that something else wrote ([`Baboon::reload_document`]),
//! and which tags the jobs of a page read ([`Baboon::page_tags`]).

use super::*;
use crate::app::editor::shader::grid_forms::{GridForms, GridInputs, has_shader_grid, load_grid_forms};
use crate::app::model_preview::load::job::drop_off_thread;
use crate::core::document::ContentStamp;
use crate::core::source::store;
use blam_sim::tag_files::TagKit;
use blam_tags::{
    ChangeCause, ChangedParts, OpenTag, OpenTags, TagChange, TagHandle, TagKey, TagReadList, TagStore, TagVersion,
};

/// One worker's answer, including the request so a tab closed and reopened
/// at the same key cannot receive either an earlier tag or an earlier error.
pub(in crate::app) struct OpenedTag {
    request: u64,
    result: Result<TagAndGrid, String>,
}

struct TagAndGrid {
    read: TagHandle,
    /// What the page's shader grid needs of other tags, and what that was read
    /// from: loaded with the tag, so the first frame has its grid. `None` for
    /// a tag whose page shows none.
    grid: Option<(GridForms, TagReadList)>,
}

/// What became of a tag something else wrote: see
/// [`Baboon::reload_document`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum RewrittenTag {
    /// Nothing had it open.
    NotOpen,
    /// Its clean document now holds the new file.
    Reloaded,
    /// Its document has unsaved edits and was kept; the banner offers the file.
    LeftAlone,
}

impl Baboon {
    /// Applies `WorkerMessage::TagLoaded`, discarding results for tabs closed
    /// (and documents released) while loading.
    pub(in crate::app) fn handle_tag_loaded(
        &mut self,
        kit: KitId,
        key: &str,
        result: Result<OpenedTag, String>,
    ) {
        // Shell dispatch has already checked the source epoch. Kit ID
        // routes the result even if the user switched workspaces.
        let Some(index) = self.model.resolve_kit(kit) else {
            return;
        };
        let state = &mut self.model.kits[index];
        let result = match result {
            Ok(OpenedTag { request, result }) => {
                if !state.loading_tags.contains(key)
                    || state.disk.loads.get(key).is_none_or(|(current, _)| *current != request)
                {
                    return;
                }
                result
            }
            Err(error) => Err(error),
        };
        state.loading_tags.remove(key);
        let disk_reload = self.model.kits[index].disk.reloads.remove(key);
        let (request, baseline) = self.model.kits[index].disk.loads.remove(key)
            .map_or((None, None), |(request, baseline)| (Some(request), baseline));
        if !self.model.kits[index].document_is_wanted(key) {
            self.finish_awaited_reload(index, key);
            return;
        }
        let state = &self.model.kits[index];
        let baseline_moved = baseline.is_some_and(|(content, stored)| {
            state.parsed_tags.get(key).is_none_or(|doc| {
                doc.content_stamp() != content
                    || (!doc.stored().same(&stored)
                        && !matches!((doc.stored(), &stored), (TagVersion::File(a), TagVersion::File(b)) if a == b))
            })
        });
        if baseline_moved || state.disk.saving.contains_key(key) {
            self.finish_awaited_reload(index, key);
            return;
        }
        let observed = result.as_ref().ok().map(|loaded| &loaded.read.version);
        if state.disk.changed_during_load(key, request, observed) {
            self.retry_tag_load(index, key, disk_reload);
            return;
        }
        match result {
            Ok(TagAndGrid { read, grid }) => {
                // An append can replace the TOC while a worker holds the old
                // archive. Try again through the current mount if so.
                if matches!(read.version, TagVersion::Packed(_))
                    && let Some((source, entry)) = state.source.as_ref().zip(state.entry_for_key(key))
                    && !read.version.same(&source.tags.store().backend().tag_version(
                        &store::tag_file_name(&source.source, entry),
                    ))
                {
                    self.retry_tag_load(index, key, disk_reload);
                    return;
                }
                // A user edit made while a refresh was reading wins over the
                // older disk snapshot returned by that read.
                // Reload from Disk is the user choosing the file over their
                // edits, so it is the one read that lands on them.
                if disk_reload != Some(DiskReload::DiscardEdits)
                    && self.model.kits[index].parsed_tags.get(key).is_some_and(|doc| !doc.matches_file())
                {
                    self.finish_awaited_reload(index, key);
                    return;
                }
                // A read again (after a rename, say) leaves the status alone:
                // it holds what the action that asked for it said. One read
                // because the file changed on disk is the exception: nothing
                // the user did asked for it, so it says what happened.
                let reloaded = self.model.kits[index].parsed_tags.contains_key(key);
                if let (Some(why), true) = (disk_reload, reloaded) {
                    let name = self
                        .model.entry_for_key_in(index, key)
                        .map(tag_file_name)
                        .unwrap_or_else(|| key.to_owned());
                    self.model.info(match why {
                        DiskReload::Unedited => format!("Reloaded {name}: changed on disk"),
                        DiskReload::DiscardEdits => format!("Reloaded {name} from disk; unsaved edits discarded"),
                        DiskReload::Mount => format!("Reloaded {name}: container changed"),
                    });
                } else if !reloaded {
                    self.model.info("Tag loaded");
                }
                // The read survived something (a monolithic build's mesh whose
                // buffers would not decode, say): the tag opens, but the user is
                // told why part of it is missing instead of finding it empty.
                if !read.read_warnings().is_empty() {
                    let name = self
                        .model.entry_for_key_in(index, key)
                        .map(|entry| entry.display_path.clone())
                        .unwrap_or_else(|| key.to_owned());
                    self.model.warning(tag_read_warning_status(&name, read.read_warnings()));
                }
                let cause = if disk_reload == Some(DiskReload::Mount) { ChangeCause::Mount } else { ChangeCause::Disk };
                self.put_document(index, key, read, cause);
                // The document is the file again: any banner about it goes.
                self.model.kits[index].disk.notices.remove(key);
                if let Some((forms, reads)) = grid {
                    let grids = &mut self.views[kit].caches.grids;
                    let number = grids.get(key).map_or(0, |shown| shown.number) + 1;
                    grids.insert(key.to_owned(), GridInputs { forms: Arc::new(forms), reads, number });
                }
                // A restored session stages this tag's undo history before the
                // read that produces the document, so it is waiting here.
                self.apply_pending_history(index, key);
            }
            Err(error) => {
                let name = self
                    .model.entry_for_key_in(index, key)
                    .map(|entry| entry.display_path.clone())
                    .unwrap_or_else(|| key.to_owned());
                let message = format!("Could not load {name}: {error}");
                let kit_id = self.model.kits[index].id;
                self.views[kit_id].terminal.push_line(message.clone());
                // A Material Editor waiting on this shader would ask for it
                // again every frame and start another read each time. It
                // shows the failure instead, until the user picks again.
                let kit_id = self.model.kits[index].id;
                for preview in self.views[kit_id].caches.model_previews.values_mut() {
                    for document in preview.object.material_live.documents.values_mut() {
                        if document.as_ref().is_ok_and(|held| *held == key) {
                            *document = Err(message.clone());
                        }
                    }
                }
                // A jump waiting for this tag to load will not get it; left
                // queued, it fired at the next successful load, perhaps much
                // later, on a field nobody asked for then.
                if self.search.pending_find_jump.as_ref().is_some_and(|(jump_kit, hit)| *jump_kit == kit_id && hit.tag_key == key) {
                    self.search.pending_find_jump = None;
                }
                if self.references.pending_ref_jump.as_ref().is_some_and(|jump| jump.kit == kit_id && jump.tag_key == key) {
                    self.references.pending_ref_jump = None;
                }
                self.model.error(message);
            }
        }
        self.finish_awaited_reload(index, key);
    }

    fn retry_tag_load(&mut self, index: usize, key: &str, reason: Option<DiskReload>) {
        let ctx = self.egui_ctx.clone();
        if self.load_tag_in(index, key.to_owned(), &ctx, true) {
            if let Some(reason) = reason {
                self.model.kits[index].disk.reloads.insert(key.to_owned(), reason);
            }
        } else {
            self.finish_awaited_reload(index, key);
        }
    }

    /// Applies `WorkerMessage::BitmapReimportFinished` and reloads an open bitmap document.
    pub(in crate::app) fn handle_bitmap_reimport_finished(
        &mut self,
        run_id: u64,
        kit: KitId,
        key: &str,
        result: Result<TagFile, String>,
    ) {
        // The run ends in whichever kit's terminal holds it, before the
        // routing check. A reimport the user stopped has already freed its
        // terminal, perhaps for a command still running now, which this must
        // not mark finished.
        self.finish_terminal_run(run_id);
        let Some(index) = self.model.resolve_kit(kit) else {
            return;
        };
        match result {
            Ok(tag) => {
                let outcome = match self.tag_in_its_file(index, key, tag) {
                    Some((read, file)) => {
                        // Whoever shows the bitmap hears of it now, open or
                        // not, and not once more from the folder watch.
                        self.files_written(index, &[file], ChangeCause::Import);
                        self.reload_document(index, key, None, read, ChangeCause::Import)
                    }
                    None => RewrittenTag::NotOpen,
                };
                let status = match outcome {
                    RewrittenTag::LeftAlone => Status::warning(
                        "Bitmap reimported; the open copy has unsaved changes, so it was left alone",
                    ),
                    RewrittenTag::Reloaded => Status::info("Bitmap reimported and reloaded"),
                    RewrittenTag::NotOpen => Status::info("Bitmap reimported"),
                };
                self.model.set_status(status);
            }
            Err(error) => self.model.error(format!("Bitmap reimport failed: {error}")),
        }
    }
}

/// The status line for a tag that opened with read warnings: the tag's name
/// and every warning, so a problem the engine survived is not silent.
fn tag_read_warning_status(name: &str, warnings: &[String]) -> String {
    format!("Loaded {name}, but {}", warnings.join("; "))
}

impl Baboon {
    pub(in crate::app) fn select_entry(&mut self, key: String, ctx: &egui::Context) {
        self.select_entry_in(self.model.active, key, ctx);
    }

    /// [`Self::select_entry`] in kit `kit_index`, which need not have focus.
    pub(in crate::app) fn select_entry_in(&mut self, kit_index: usize, key: String, ctx: &egui::Context) {
        self.kit_and_view(kit_index).open_tag_pane(&key);
        self.model.kits[kit_index].selected_key = Some(key.clone());
        // A tag the project has an overlay for opens from the project, not from
        // disk — otherwise reopening it would silently discard its edits.
        if !self.open_campaign_overlay_in_background(kit_index, &key, ctx) {
            let _ = self.load_tag_in(kit_index, key, ctx, false);
        }
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn ensure_tag_loading(&mut self, key: String, ctx: &egui::Context) {
        let _ = self.load_tag_in(self.model.active, key, ctx, false);
    }

    /// Reload without dropping the displayed document: pane height and scroll
    /// stay stable while the fresh bytes are read in the background.
    ///
    /// The entry is the kit's ([`Kit::entry_for_key`](crate::app::kits::Kit::entry_for_key)):
    /// the source's lists, then favorites, then an open tag whose file went.
    /// Returns whether a read started, so a caller that records why it asked
    /// (a changed-on-disk reload) records it only for a read that will land.
    pub(in crate::app) fn load_tag_in(&mut self, kit_index: usize, key: String, ctx: &egui::Context, reload: bool) -> bool {
        let Some(entry) = self.model.kits[kit_index].entry_for_key(&key).cloned() else {
            return false;
        };
        self.load_entry_in(kit_index, key, entry, ctx, reload)
    }

    /// [`Self::load_tag_in`] for an entry the caller already resolved: one
    /// whose only record was a notice the caller has just cleared (a deleted
    /// file put back after the index forgot it).
    pub(in crate::app) fn load_entry_in(
        &mut self,
        kit_index: usize,
        key: String,
        entry: TagEntry,
        ctx: &egui::Context,
        reload: bool,
    ) -> bool {
        if (!reload && self.model.kits[kit_index].parsed_tags.contains_key(&key))
            || self.model.kits[kit_index].loading_tags.contains(&key)
        {
            return false;
        }
        let Some(source) = self.model.kits[kit_index].source.as_ref() else {
            return false;
        };
        // A new tag reaching here has lost its document and its project overlay
        // (`select_entry` tries the overlay first), so there is nothing left to
        // read — `read_entry` would only fail on the worker thread. Retire the
        // entry here instead of leaving a row that fails forever.
        if matches!(entry.location, TagEntryLocation::NewContainer { .. }) {
            let kit = kit_index;
            self.forget_new_container_entry(kit, &key);
            self.model.info(format!("The unsaved new tag {} was discarded", entry.display_path));
            return false;
        }
        let source_kind = source.source.clone();
        let (tags, game) = (kit_reader(source), source.game);
        let kit = self.model.kits[kit_index].id;
        let epoch = self.model.kits[kit_index].tag_load_epoch;
        let state = &mut self.model.kits[kit_index];
        let baseline = state.parsed_tags.get(&key).map(|document| (document.content_stamp(), document.stored().clone()));
        let request = state.disk.next_load;
        state.disk.next_load = request.wrapping_add(1);
        state.disk.loads.insert(key.clone(), (request, baseline));
        state.loading_tags.insert(key.clone());
        self.model.info(format!("Loading {}", entry.display_path));
        let panic_key = key.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let result = read_opened(&source_kind, &tags, &entry, game, reload).map_err(|error| format!("{error:#}"));
                WorkerMessage::TagLoaded { kit, epoch, key, result: Ok(Box::new(OpenedTag { request, result })) }
            },
            move |error| WorkerMessage::TagLoaded {
                kit,
                epoch,
                key: panic_key,
                result: Ok(Box::new(OpenedTag { request, result: Err(error) })),
            },
        );
        true
    }

    /// Take `read`, a tag that something other than its document wrote (a
    /// tool, an import, a write on disk), into the document that is open for
    /// `key`, if one is, and tell whoever reads the tag.
    ///
    /// A document with unsaved edits holds work nobody else has: replacing it
    /// deleted them without a word, so it is left exactly as it was and the new
    /// file is offered the way every other outside change is -- the banner asks
    /// Reload from Disk or Keep My Edits. So is one that is no longer as it was
    /// at `made_from`, when the read was asked for (`None`: nobody noted it):
    /// if it was saved in the meantime, its file is newer than `read`, and the
    /// check of the open tags against their files settles it. Any other
    /// document is replaced and its banner goes.
    pub(in crate::app) fn reload_document(
        &mut self,
        kit_index: usize,
        key: &str,
        made_from: Option<ContentStamp>,
        read: TagHandle,
        cause: ChangeCause,
    ) -> RewrittenTag {
        let Some(kit) = self.model.kits.get_mut(kit_index) else {
            return RewrittenTag::NotOpen;
        };
        let Some(document) = kit.parsed_tags.get(key) else {
            return RewrittenTag::NotOpen;
        };
        if document.dirty.is_set() {
            if let TagVersion::File(now) = &read.version
                && !document.stored().same(&read.version)
            {
                kit.disk.notices.insert(key.to_owned(), DiskNotice::Changed(*now));
            }
            return RewrittenTag::LeftAlone;
        }
        if made_from.is_some_and(|made_from| document.content_stamp() != made_from) {
            kit.disk.check_due = true;
            return RewrittenTag::LeftAlone;
        }
        self.put_document(kit_index, key, read, cause);
        self.model.kits[kit_index].disk.forget(key);
        RewrittenTag::Reloaded
    }

    /// Make `read` the document at `key`. In place of one that was open, the
    /// new document's undo history starts here, so undo cannot bring back the
    /// version the file no longer holds, and whoever read the tag hears of the
    /// change. A document that holds the same content already keeps its history
    /// and only takes the file as it is now: a file that was touched, or
    /// written again as it was, is no change.
    fn put_document(&mut self, kit_index: usize, key: &str, read: TagHandle, cause: ChangeCause) {
        let kit = &mut self.model.kits[kit_index];
        if let Some(open) = kit.parsed_tags.get_mut(key)
            && open.version().same(&read.version)
        {
            open.note_stored(read.version);
            return;
        }
        let (tag, to) = (read.key.clone(), read.version.clone());
        // A tag that was not open is found by the pass that publishes changes.
        let Some(replaced) = kit.parsed_tags.insert(key.to_owned(), TagDocument::opened(read)) else {
            return;
        };
        let kit = kit.id;
        self.views[kit].caches.layout_checks.remove(&replaced.id);
        let from = replaced.version();
        // Its history can hold many versions of a large tag.
        let bytes = replaced.disk().map_or(0, |file| usize::try_from(file.size()).unwrap_or(0));
        drop_off_thread(replaced, bytes);
        let _ = self.documents.changes.register(&self.model.kits[kit_index], key);
        let change = TagChange { tag, from, to, parts: ChangedParts::Whole, cause, settled: true };
        self.queue_change(kit, change, Some(Arc::from(key)));
    }

    /// `tag`, which a tool just wrote to the loose file of the tag at `key`, as
    /// a reader of that file has it, and the file. `None` when the kit has no
    /// such file (any more).
    fn tag_in_its_file(&self, kit_index: usize, key: &str, tag: TagFile) -> Option<(TagHandle, PathBuf)> {
        let kit = self.model.kits.get(kit_index)?;
        let entry = kit.entry_for_key(key)?;
        let TagEntryLocation::LooseFile(file) = &entry.location else {
            return None;
        };
        let stamp = TagFileStamp::of_file(file).unwrap_or_else(|_| TagFileStamp::unknown());
        let key = store::tag_key(&kit.source.as_ref()?.tags, entry);
        Some((TagHandle { tag: Arc::new(tag), key, version: TagVersion::File(stamp) }, file.clone()))
    }

    /// The reader for one job of the page at `key`: its tag, what it draws or
    /// plays, its lists. With Show Unsaved Edits on, every open document is read
    /// in place of its file; off, only the page's own and those it holds (a
    /// Material Editor's shaders, a level's resources), as they are now: what
    /// was edited on the page shows on the page. `None` for a kit that is gone
    /// or has no source.
    ///
    /// Asked again for each job, which then sees one state of each document.
    /// `drafts` are states no document has yet (a value being typed or dragged);
    /// they lie over the documents, for this reader alone.
    pub(in crate::app) fn page_tags(&self, kit_index: usize, key: &str, drafts: &[(TagKey, OpenTag)]) -> Option<TagKit> {
        self.model.page_tags(kit_index, key, drafts)
    }

    /// The reader for a job on the kit's saved tags: exporters, searches,
    /// thumbnails. `None` for a kit that is gone or has no source.
    pub(in crate::app) fn saved_tags(&self, kit_index: usize) -> Option<TagKit> {
        let source = self.model.kits.get(kit_index)?.source.as_ref()?;
        Some(kit_reader(source).saved_only())
    }
}

/// `source`'s reader, with the kit folder its profile chose for a kit whose
/// folders lie apart; the tags folder tells the reader of any other.
pub(super) fn kit_reader(source: &LoadedSourceData) -> TagKit {
    let tags = source.tags.clone();
    match &source.chosen_kit_layout {
        Some(layout) => tags.with_kit_folder(Some(Arc::from(layout.root.as_path()))),
        None => tags,
    }
}

/// The tag at `entry` and what its page needs of other tags to be drawn.
/// `again`: the file may hold something else than when it was last read, so it
/// is asked itself. No UI state: runs on a worker.
fn read_opened(
    source: &TagSource,
    tags: &TagKit,
    entry: &TagEntry,
    game: Option<GameId>,
    again: bool,
) -> anyhow::Result<TagAndGrid> {
    if again && let TagEntryLocation::LooseFile(file) = &entry.location {
        store::instances().mark_changed(source, &[file.as_path()]);
    }
    let read = read_entry_handle(source, entry)?;
    let grid = has_shader_grid(entry.group_tag, game).then(|| {
        let job = tags.tags();
        let forms = load_grid_forms(&job, &read, entry.group_tag);
        (forms, job.finish())
    });
    Ok(TagAndGrid { read, grid })
}

impl Model {
    pub(in crate::app) fn loaded_tags_root(&self) -> Option<PathBuf> {
        self.loaded_tags_root_for(self.active)
    }

    /// A specific kit's loose tags root. Background work has to name its kit:
    /// the one it started in may no longer be the focused one when it lands.
    pub(in crate::app) fn loaded_tags_root_for(&self, kit: usize) -> Option<PathBuf> {
        self.kits.get(kit)?.source.as_ref()?.source.loose_root().map(Path::to_path_buf)
    }

    /// [`Baboon::page_tags`], for a page that is being drawn and has the
    /// model alone.
    pub(in crate::app) fn page_tags(&self, kit_index: usize, key: &str, drafts: &[(TagKey, OpenTag)]) -> Option<TagKit> {
        let kit = self.kits.get(kit_index)?;
        let source = kit.source.as_ref()?;
        let reader = kit_reader(source);
        let show_all = self.prefs.viewport.unsaved_edits;
        let store_id = reader.store().id();
        let shared_source = self.kits.iter().any(|other| {
            other.id != kit.id
                && other.source.as_ref().is_some_and(|source| source.tags.store().id() == store_id)
        });
        // The process registry uses one key per physical tag. A duplicate
        // workspace can have its own edit of that same tag.
        if show_all && drafts.is_empty() && !shared_source {
            return Some(reader);
        }
        let shown = OpenTags::default();
        for (open, document) in &kit.parsed_tags {
            let of_the_page = || open == key || kit.held_documents.get(open).is_some_and(|holders| holders.contains(key));
            if (show_all || of_the_page())
                && let Some(entry) = kit.entry_for_key(open)
            {
                let state = OpenTag { tag: document.share().0, version: document.version() };
                shown.set(store::tag_key(&source.tags, entry), state);
            }
        }
        for (tag, draft) in drafts {
            shown.set(tag.clone(), draft.clone());
        }
        let store = reader.store();
        let store = TagStore::new(Arc::clone(store.backend()), store.instances().clone(), shown);
        let folder = reader.kit_folder().map(Arc::from);
        Some(TagKit::new(store, Arc::from(reader.definitions_root()), reader.forms().clone()).with_kit_folder(folder))
    }

    /// The entry of the active kit's selected tag. Poke Current Tag's menu
    /// gate reads it on every platform, so it is never dead.
    pub(in crate::app) fn selected_entry(&self) -> Option<&TagEntry> {
        let key = self.kits[self.active].selected_key.as_ref()?;
        self.entry_for_key(key)
    }

    pub(in crate::app) fn entry_for_key(&self, key: &str) -> Option<&TagEntry> {
        self.entry_for_key_in(self.active, key)
    }

    /// Resolve a tag key against a specific kit. Anything that runs for a kit
    /// other than the focused one has to use this: a key only means something
    /// inside its own source, so resolving it against the active kit silently
    /// finds nothing and the caller skips the tag.
    pub(in crate::app) fn entry_for_key_in(&self, kit: usize, key: &str) -> Option<&TagEntry> {
        self.kits.get(kit)?.entry_for_key(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A read warning reaches the status line with the tag's name and its text.
    #[test]
    fn a_tag_read_warning_is_put_on_the_status_line_with_the_tags_name() {
        let status = tag_read_warning_status(
            "objects\\elite\\elite.render_model",
            &["its meshes are empty: unsupported mesh vertex type".to_owned()],
        );
        assert!(status.contains("objects\\elite\\elite.render_model"), "{status}");
        assert!(status.contains("unsupported mesh vertex type"), "{status}");
    }

    /// A tag that fails to load says so. The terminal line was copied from the
    /// folder-refactor handler and reported "Folder refactor failed".
    #[test]
    fn a_failed_tag_load_names_the_tag() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        app.kit_and_view(0).open_tag_pane("objects/broken.model");

        app.handle_tag_loaded(
            kit,
            "objects/broken.model",
            Err("truncated".to_owned()),
        );

        let line = &app.terminal().lines.last().expect("a terminal line").text;
        assert_eq!(line, "Could not load objects/broken.model: truncated");
        assert_eq!(app.model.status, *line);
    }

    /// A shader the Material Editor holds that fails to load is recorded as
    /// failed, so the editor shows the error instead of asking again.
    #[test]
    fn a_held_shader_that_fails_to_load_is_recorded_for_the_material_editor() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let shader = "objects/broken.shader".to_owned();
        app.model.kits[0].hold_document(&shader, "objects/a.render_model");
        let material = crate::app::model_preview::material_editor::MaterialKey::new(0, "objects\\broken");
        app.views[kit]
            .caches
            .model_previews
            .entry("objects/a.render_model".to_owned())
            .or_default()
            .object
            .material_live
            .documents
            .insert(material.clone(), Ok(shader.clone()));

        app.handle_tag_loaded(kit, &shader, Err("truncated".to_owned()));

        let documents = &app.views[kit].caches.model_previews["objects/a.render_model"].object.material_live.documents;
        assert!(matches!(&documents[&material], Err(message) if message.contains("truncated")));
    }

    /// A loose kit with one real tag file, so a document can be stamped with
    /// something the watcher can compare against. Returns the app, the entry key,
    /// and the file.
    fn kit_with_one_tag(label: &str) -> (Baboon, String, std::path::PathBuf) {
        use crate::core::bundled::locate_definitions_root;
        use crate::core::game::GameId;

        let root = std::env::temp_dir().join(format!(
            "baboon-reimport-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(root.join("objects")).unwrap();
        let file = root.join("objects/crate.model");
        let tag = TagFile::new(locate_definitions_root().join("halo3_mcc/model.json")).expect("a tag");
        tag.write_atomic(&file).expect("a file to reimport onto");

        let game = GameId::Halo3;
        let names = TagNameIndex::default();
        let entries = crate::core::source::scan_folder_subtree_entries(&root, std::path::Path::new(""), &names).unwrap();
        crate::core::source::save_entry_index(game.as_str(), &root, &entries).unwrap();
        let entry = entries[0].clone();

        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            names,
            game: Some(game),
            reverse_dependencies: Some(std::sync::Arc::new(TagDependencies::default())),
            complete_scan: false,
            ..LoadedSourceData::for_test(
                crate::core::source::TagSource::LooseFolder {
                    root,
                    game: Some(game),
                    definitions_root: locate_definitions_root(),
                },
                entries,
            )
        });
        app.kit_and_view(0).open_tag_pane(&entry.key);
        (app, entry.key, file)
    }

    /// The same tag with its `render model` reference set, so the file it writes
    /// differs from the one `kit_with_one_tag` laid down.
    fn reimported(file: &std::path::Path) -> TagFile {
        let mut tag = TagFile::new(
            crate::core::bundled::locate_definitions_root().join("halo3_mcc/model.json"),
        )
        .expect("a tag");
        crate::core::document::apply::apply_field_edit(&mut tag, "render model", "mode:objects/crate")
            .expect("an edit to reimport");
        tag.write_atomic(file).expect("the reimport writes the file");
        tag
    }

    /// The kit's tag read as opening it reads it.
    fn read(app: &Baboon, key: &str) -> TagHandle {
        let kit = &app.model.kits[0];
        let source = &kit.source.as_ref().unwrap().source;
        read_entry_handle(source, kit.entry_for_key(key).unwrap()).expect("the tag reads")
    }

    /// Open the kit's tag, with unsaved edits if `edited`.
    fn open(app: &mut Baboon, key: &str, edited: bool) {
        let mut document = TagDocument::opened(read(app, key));
        if edited {
            document.test_touch();
        }
        app.model.kits[0].parsed_tags.insert(key.to_owned(), document);
    }

    /// Remove the kit's folder and its row in the entry index. Before the
    /// assertions, once everything they need is in memory: a failing one must
    /// not leave either behind.
    fn clean_up(file: &std::path::Path) {
        let root = file.parent().unwrap().parent().unwrap().to_path_buf();
        crate::core::source::remove_test_index_source(crate::core::game::GameId::Halo3.as_str(), &root);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A reimport that lands on an open, edited document must not take the edits.
    /// The tool has rewritten the file underneath, which is a change to answer —
    /// not a reason to replace a document the user is working in.
    #[test]
    fn a_reimport_leaves_an_unsaved_open_bitmap_alone() {
        let (mut app, key, file) = kit_with_one_tag("dirty");
        let kit = app.model.kits[0].id;
        open(&mut app, &key, true);
        let before = app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().expect("the edited bytes");

        let fresh = reimported(&file);
        app.handle_bitmap_reimport_finished(0, kit, &key, Ok(fresh));
        clean_up(&file);

        let held = &app.model.kits[0].parsed_tags[&key];
        assert!(held.dirty.is_set(), "the reimport dropped the unsaved state");
        assert_eq!(
            held.tag().write_to_bytes().expect("still the user's bytes"),
            before,
            "the reimport replaced the open document",
        );
        assert_eq!(
            app.model.status,
            "Bitmap reimported; the open copy has unsaved changes, so it was left alone"
        );
        let offered = matches!(
            app.model.kits[0].disk.notices.get(&key),
            Some(DiskNotice::Changed(_)),
        );
        assert!(offered, "the new file was not offered as a change");
    }

    /// A clean document is replaced, and the replacement stands for the file it
    /// came from: one that does not is never compared against disk again, so
    /// every later outside change goes unnoticed.
    #[test]
    fn a_reimport_replaces_a_clean_bitmap_and_stamps_it() {
        let (mut app, key, file) = kit_with_one_tag("clean");
        let kit = app.model.kits[0].id;
        open(&mut app, &key, false);
        let (replaced_id, stale) = {
            let document = &app.model.kits[0].parsed_tags[&key];
            (document.id, *document.disk().expect("a loose tag"))
        };
        app.model.kits[0].disk.notices.insert(key.clone(), DiskNotice::Changed(stale));

        let fresh = reimported(&file);
        app.handle_bitmap_reimport_finished(0, kit, &key, Ok(fresh));
        let unchanged = app.model.kits[0].parsed_tags[&key].disk().map(|stamp| stamp.check(&file));
        clean_up(&file);

        let held = &app.model.kits[0].parsed_tags[&key];
        assert_eq!(app.model.status, "Bitmap reimported and reloaded");
        assert!(!held.dirty.is_set(), "a replaced clean document came in dirty");
        assert_eq!(unchanged, Some(TagFileCheck::Same), "the document stands for the file as the reimport left it");
        assert_ne!(held.id, replaced_id, "the document was not replaced at all");
        assert!(
            !app.model.kits[0].disk.notices.contains_key(&key),
            "the banner is still asking about a change that was already taken",
        );
    }

    /// A read that comes back to a document that moved on since it was asked
    /// for does not land on it: saved in the meantime, the file is newer than
    /// the read. The check against the files is asked to settle it.
    #[test]
    fn a_reload_does_not_land_on_a_document_that_moved_on() {
        let (mut app, key, file) = kit_with_one_tag("moved-on");
        open(&mut app, &key, false);
        let made_from = app.model.kits[0].parsed_tags[&key].content_stamp();
        reimported(&file);
        let source = app.model.kits[0].source.as_ref().unwrap().source.clone();
        store::instances().mark_changed(&source, &[file.as_path()]);
        let fresh = read(&app, &key);
        let document = app.model.kits[0].parsed_tags.get_mut(&key).unwrap();
        document.test_touch();
        document.test_saved();
        let id = document.id;

        let outcome = app.reload_document(0, &key, Some(made_from), fresh.clone(), ChangeCause::Disk);
        assert_eq!(outcome, RewrittenTag::LeftAlone);
        assert_eq!(app.model.kits[0].parsed_tags[&key].id, id);
        assert!(app.model.kits[0].disk.check_due);

        let now = app.model.kits[0].parsed_tags[&key].content_stamp();
        let outcome = app.reload_document(0, &key, Some(now), fresh.clone(), ChangeCause::Disk);
        assert_eq!(outcome, RewrittenTag::Reloaded);
        let nothing_open = app.reload_document(0, "no such tag", None, fresh, ChangeCause::Disk);
        clean_up(&file);
        assert_ne!(app.model.kits[0].parsed_tags[&key].id, id);
        assert_eq!(nothing_open, RewrittenTag::NotOpen);
    }

    /// With Show Unsaved Edits off a page reads the saved tags, but for its own
    /// document and those it holds; on, every open one; and a draft lies over
    /// either.
    #[test]
    fn a_page_reads_its_own_documents_and_others_only_when_asked() {
        let (mut app, key, file) = kit_with_one_tag("page-tags");
        open(&mut app, &key, true);
        let tag = read(&app, &key).key;
        let edited = app.model.kits[0].parsed_tags[&key].version();
        let seen = |app: &Baboon, page: &str, drafts: &[(TagKey, OpenTag)]| {
            app.page_tags(0, page, drafts).expect("a kit").tags().raw(&tag).expect("the tag reads").version
        };

        app.model.prefs.viewport.unsaved_edits = false;
        let own = seen(&app, &key, &[]);
        let foreign = seen(&app, "another page", &[]);
        app.model.kits[0].hold_document(&key, "another page");
        let held = seen(&app, "another page", &[]);
        let draft = TagVersion::Document { id: u64::MAX, revision: 7 };
        let state = OpenTag { tag: app.model.kits[0].parsed_tags[&key].share().0, version: draft.clone() };
        let drafted = seen(&app, "another page", &[(tag.clone(), state)]);
        let saved = app.saved_tags(0).expect("a kit").tags().raw(&tag).expect("the tag reads").version;
        clean_up(&file);

        assert!(own.same(&edited), "the page's own document");
        assert!(matches!(foreign, TagVersion::File(_)), "another page's saved tag");
        assert!(held.same(&edited), "a document the page holds");
        assert!(drafted.same(&draft), "a draft lies over the document");
        assert!(matches!(saved, TagVersion::File(_)));
    }

    #[test]
    fn a_pre_move_read_cannot_replace_or_clear_a_newer_reload() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let key = "unchanged-referrer".to_owned();
        app.kit_and_view(0).open_tag_pane(&key);
        app.model.kits[0].tag_load_epoch = 1;
        app.model.kits[0].loading_tags.insert(key.clone());
        app.apply_worker_message(
            WorkerMessage::TagLoaded {
                kit,
                epoch: 0,
                key: key.clone(),
                result: Err("obsolete read".into()),
            },
            &egui::Context::default(),
        );
        assert!(app.model.kits[0].loading_tags.contains(&key));
        assert!(app.terminal().lines.is_empty());
    }

    #[test]
    fn an_old_failure_cannot_clear_a_reopened_tabs_request() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let key = "reopened".to_owned();
        app.kit_and_view(0).open_tag_pane(&key);
        let state = &mut app.model.kits[0];
        state.loading_tags.insert(key.clone());
        state.disk.loads.insert(key.clone(), (2, None));

        let older = OpenedTag { request: 1, result: Err("obsolete read".into()) };
        app.handle_tag_loaded(kit, &key, Ok(older));
        assert!(app.model.kits[0].loading_tags.contains(&key));
        assert!(app.terminal().lines.is_empty());
    }
}
