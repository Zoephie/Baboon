//! Selecting and loading tags: opening a tag's document, the loads behind
//! it, and dropping what was drawn from a document that changed.

use super::*;

/// What became of a tag a tool rewrote on disk: see
/// [`Baboon::adopt_rewritten_tag`].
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
        result: Result<(TagFile, Option<DiskStamp>), String>,
    ) {
        // Routed by kit id rather than generation: a parsed document stays
        // valid across a source reload, and must land in the kit that asked
        // for it even if the user has since switched to another.
        let Some(index) = self.model.resolve_kit(kit) else {
            return;
        };
        self.model.kits[index].loading_tags.remove(key);
        let disk_reload = self.model.kits[index].disk.reloads.remove(key);
        if !self.model.kits[index].document_is_wanted(key) {
            return;
        }
        match result {
            Ok((tag, stamp)) => {
                // A user edit made while a refresh was reading wins over the
                // older disk snapshot returned by that read.
                // Reload from Disk is the user choosing the file over their
                // edits, so it is the one read that lands on them.
                if disk_reload != Some(DiskReload::DiscardEdits)
                    && self.model.kits[index].parsed_tags.get(key).is_some_and(|doc| doc.dirty.is_set())
                {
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
                    });
                } else if !reloaded {
                    self.model.info("Tag loaded");
                }
                // The read survived something (a monolithic build's mesh whose
                // buffers would not decode, say): the tag opens, but the user is
                // told why part of it is missing instead of finding it empty.
                if !tag.read_warnings().is_empty() {
                    let name = self
                        .model.entry_for_key_in(index, key)
                        .map(|entry| entry.display_path.clone())
                        .unwrap_or_else(|| key.to_owned());
                    self.model.warning(tag_read_warning_status(&name, tag.read_warnings()));
                }
                // A fresh document: its undo history starts here, so undo
                // cannot bring back the version the file no longer holds.
                let mut doc = TagDocument::clean(tag);
                doc.disk = stamp;
                self.model.kits[index].parsed_tags.insert(key.to_owned(), doc);
                // The document is the file again: any banner about it goes.
                self.model.kits[index].disk.notices.remove(key);
                // Read again from disk (Refresh Bitmap, or after a rename):
                // previews drawn from the old bytes go, or a reimported
                // bitmap kept showing its old image.
                if reloaded {
                    self.invalidate_tag_caches_in(index, key);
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
                self.kit_tools.terminal
                    .lines
                    .push(TerminalLineEntry::new(message.clone()));
                trim_terminal_lines(&mut self.kit_tools.terminal.lines);
                self.kit_tools.terminal.scroll_to_bottom = true;
                // A Material Editor waiting on this shader would ask for it
                // again every frame and start another read each time. It
                // shows the failure instead, until the user picks again.
                let kit_id = self.model.kits[index].id;
                for preview in self.views[kit_id].caches.model_previews.values_mut() {
                    for document in preview.material_live.documents.values_mut() {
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
    }

    /// Applies `WorkerMessage::BitmapReimportFinished` and reloads an open bitmap document.
    pub(in crate::app) fn handle_bitmap_reimport_finished(
        &mut self,
        run_id: u64,
        kit: KitId,
        key: &str,
        result: Result<TagFile, String>,
    ) {
        // The terminal reset is global and must run even when the owning kit
        // has closed, so it happens before the routing check. A reimport the
        // user stopped has already freed the terminal, perhaps for a command
        // still running now, which this must not mark finished.
        if self.kit_tools.terminal.running_id == Some(run_id) {
            self.kit_tools.terminal.finish_run();
        }
        let Some(index) = self.model.resolve_kit(kit) else {
            return;
        };
        match result {
            Ok(tag) => {
                let status = match self.adopt_rewritten_tag(index, key, tag) {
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
        if !self.load_campaign_overlay_for_key(kit_index, &key) {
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
        let kit = self.model.kits[kit_index].id;
        let epoch = self.model.kits[kit_index].tag_load_epoch;
        self.model.kits[kit_index].loading_tags.insert(key.clone());
        self.model.info(format!("Loading {}", entry.display_path));
        let panic_key = key.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let result = read_entry_stamped(&source_kind, &entry).map_err(|error| format!("{error:#}"));
                WorkerMessage::TagLoaded { kit, epoch, key, result: result.map(Box::new) }
            },
            move |error| WorkerMessage::TagLoaded {
                kit,
                epoch,
                key: panic_key,
                result: Err(error),
            },
        );
        true
    }

    /// Take a tag a tool has just rewritten on disk (a reimport) into the
    /// document that is open for it, if one is.
    ///
    /// A document with unsaved edits holds work nobody else has: replacing it
    /// deleted them without a word, so it is left exactly as it was and the new
    /// file is offered the way every other outside change is -- the banner asks
    /// Reload from Disk or Keep My Edits. A clean document is replaced, stamped
    /// from the file (an un-stamped document is taken out of the changed-on-disk
    /// comparison, so every later outside change went unnoticed), a notice left
    /// by the watcher is forgotten, and the tag's caches are invalidated.
    pub(in crate::app) fn adopt_rewritten_tag(&mut self, kit: usize, key: &str, tag: TagFile) -> RewrittenTag {
        let Some(document) = self.model.kits[kit].parsed_tags.get(key) else {
            return RewrittenTag::NotOpen;
        };
        let dirty = document.dirty.is_set();
        let disk = self.loose_disk_stamp(kit, key);
        if dirty {
            if let Some(now) = disk {
                self.model.kits[kit].disk.notices.insert(key.to_owned(), DiskNotice::Changed(now));
            }
            return RewrittenTag::LeftAlone;
        }
        let mut document = TagDocument::clean(tag);
        document.disk = disk;
        self.model.kits[kit].parsed_tags.insert(key.to_owned(), document);
        self.model.kits[kit].disk.forget(key);
        self.invalidate_tag_caches_in(kit, key);
        RewrittenTag::Reloaded
    }

    /// The loose file's stamp now, which a document read from it records so
    /// the disk-change check can tell when the file moves on. A container tag
    /// has no loose file, and gets `None`.
    fn loose_disk_stamp(&self, kit: usize, key: &str) -> Option<DiskStamp> {
        self.model.entry_for_key_in(kit, key).and_then(|entry| match &entry.location {
            TagEntryLocation::LooseFile(path) => DiskStamp::of_file(path).ok(),
            _ => None,
        })
    }

    /// Open `tag`, just read for `key`, as a clean document, the way a tag
    /// opened from the browser is: stamped with its file, so a later change
    /// on disk is noticed, and with no stale banner. Inserted bare, a document
    /// had no stamp and the disk-change check passed it over for good.
    pub(in crate::app) fn insert_read_document(&mut self, kit: usize, key: &str, tag: TagFile) {
        let mut document = TagDocument::clean(tag);
        document.disk = self.loose_disk_stamp(kit, key);
        self.model.kits[kit].parsed_tags.insert(key.to_owned(), document);
        self.model.kits[kit].disk.notices.remove(key);
    }

    /// Drop the previews drawn from `key`'s contents in `kit`, after its
    /// document changed (an undo or redo, a reload), so they rebuild from it.
    pub(in crate::app) fn invalidate_tag_caches_in(&mut self, kit: usize, key: &str) {
        if let Some(preview) = self.views[self.model.kits[kit].id].caches.model_previews.get_mut(key) {
            preview.invalidate_load();
        }
        if let Some(bitmap) = self.views[self.model.kits[kit].id].caches.bitmap_previews.get_mut(key) {
            bitmap.decoded = None;
            bitmap.decoding = None;
            bitmap.texture = None;
            bitmap.texture_dirty = true;
        }
        // rmdf/rmop caches are keyed by external render-method paths, not by this
        // tag's contents, and the shader grid's model is keyed by the document's
        // dirty revision, which the change has already moved — so nothing to
        // clear there.
    }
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

        let line = &app.kit_tools.terminal.lines.last().expect("a terminal line").text;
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
            .material_live
            .documents
            .insert(material.clone(), Ok(shader.clone()));

        app.handle_tag_loaded(kit, &shader, Err("truncated".to_owned()));

        let documents = &app.views[kit].caches.model_previews["objects/a.render_model"].material_live.documents;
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
            source: crate::core::source::TagSource::LooseFolder {
                root,
                game: Some(game),
                definitions_root: PathBuf::new(),
            },
            names,
            game: Some(game),
            entries: entries.clone().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: entries.into(),
            reverse_dependencies: Some(ReverseDependencyIndex::default()),
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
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

    /// A reimport that lands on an open, edited document must not take the edits.
    /// The tool has rewritten the file underneath, which is a change to answer —
    /// not a reason to replace a document the user is working in.
    #[test]
    fn a_reimport_leaves_an_unsaved_open_bitmap_alone() {
        let (mut app, key, file) = kit_with_one_tag("dirty");
        let kit = app.model.kits[0].id;
        let mut document = TagDocument::clean(
            TagFile::new(crate::core::bundled::locate_definitions_root().join("halo3_mcc/model.json"))
                .expect("a tag"),
        );
        document.dirty.touch();
        document.disk = DiskStamp::of_file(&file).ok();
        let before = document.tag.write_to_bytes().expect("the edited bytes");
        app.model.kits[0].parsed_tags.insert(key.clone(), document);

        let fresh = reimported(&file);
        app.handle_bitmap_reimport_finished(0, kit, &key, Ok(fresh));

        // Everything the assertions need is in memory now, so the folder and the
        // test's row in the entry index go first: a failing assert must not leave
        // either behind.
        let root = file.parent().unwrap().parent().unwrap().to_path_buf();
        crate::core::source::remove_test_index_source(
            crate::core::game::GameId::Halo3.as_str(),
            &root,
        );
        let _ = std::fs::remove_dir_all(&root);

        let held = &app.model.kits[0].parsed_tags[&key];
        assert!(held.dirty.is_set(), "the reimport dropped the unsaved state");
        assert_eq!(
            held.tag.write_to_bytes().expect("still the user's bytes"),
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

    /// Import (the tool workflow) takes rewritten tags into open documents by the
    /// same rule as a bitmap reimport: an open document with unsaved edits keeps
    /// them and is offered the new file. It used to be replaced with an un-stamped
    /// clean copy, losing the edits and every later changed-on-disk notice.
    #[test]
    fn an_import_leaves_an_unsaved_open_tag_alone() {
        let (mut app, key, file) = kit_with_one_tag("import-dirty");
        let stamp = app.model.kit_stamp();
        let entry = app.model.entry_for_key_in(0, &key).expect("the tag's entry").clone();
        let mut document = TagDocument::clean(
            TagFile::new(crate::core::bundled::locate_definitions_root().join("halo3_mcc/model.json"))
                .expect("a tag"),
        );
        document.dirty.touch();
        document.disk = DiskStamp::of_file(&file).ok();
        let before = document.tag.write_to_bytes().expect("the edited bytes");
        app.model.kits[0].parsed_tags.insert(key.clone(), document);

        let fresh = reimported(&file);
        app.views[app.model.kits[0].id].blam.run_session = app.model.kits[0].source_session;
        app.handle_blam_import_finished(stamp, &Vec::new(), vec![(entry, fresh)]);

        let root = file.parent().unwrap().parent().unwrap().to_path_buf();
        crate::core::source::remove_test_index_source(crate::core::game::GameId::Halo3.as_str(), &root);
        let _ = std::fs::remove_dir_all(&root);

        let held = &app.model.kits[0].parsed_tags[&key];
        assert!(held.dirty.is_set(), "the import dropped the unsaved state");
        assert_eq!(held.tag.write_to_bytes().unwrap(), before, "the import replaced the open document");
        assert!(
            matches!(app.model.kits[0].disk.notices.get(&key), Some(DiskNotice::Changed(_))),
            "the imported file was not offered as a change"
        );
    }

    /// A clean document is replaced, and the replacement is stamped with the file
    /// it came from: an un-stamped document is never compared against disk again,
    /// so every later outside change goes unnoticed.
    /// A document opened from a fresh read carries its file's stamp, so the
    /// disk-change check watches it, and no banner from before survives.
    #[test]
    fn a_document_opened_from_a_read_is_stamped_and_its_banner_cleared() {
        let (mut app, key, file) = kit_with_one_tag("read-stamp");
        let stamp = DiskStamp::of_file(&file).ok();
        app.model.kits[0].disk.notices.insert(key.clone(), DiskNotice::Changed(stamp.unwrap()));
        let tag = TagFile::read(&file).expect("the tag reads");
        app.insert_read_document(0, &key, tag);

        let root = file.parent().unwrap().parent().unwrap().to_path_buf();
        crate::core::source::remove_test_index_source(
            crate::core::game::GameId::Halo3.as_str(),
            &root,
        );
        let _ = std::fs::remove_dir_all(&root);

        let held = &app.model.kits[0].parsed_tags[&key];
        assert!(!held.dirty.is_set());
        assert_eq!(held.disk, stamp, "the document carries its file's stamp");
        assert!(!app.model.kits[0].disk.notices.contains_key(&key));
    }

    #[test]
    fn a_reimport_replaces_a_clean_bitmap_and_stamps_it() {
        let (mut app, key, file) = kit_with_one_tag("clean");
        let kit = app.model.kits[0].id;
        let mut document = TagDocument::clean(
            TagFile::new(crate::core::bundled::locate_definitions_root().join("halo3_mcc/model.json"))
                .expect("a tag"),
        );
        // Stale on purpose: the reimport rewrote the file, and the new document
        // has to carry the new stamp rather than this one.
        let stale = DiskStamp::of_file(&file).ok();
        document.disk = stale;
        let replaced_id = document.id;
        app.model.kits[0].parsed_tags.insert(key.clone(), document);
        app.model.kits[0]
            .disk
            .notices
            .insert(key.clone(), DiskNotice::Changed(stale.unwrap()));

        let fresh = reimported(&file);
        app.handle_bitmap_reimport_finished(0, kit, &key, Ok(fresh));

        let root = file.parent().unwrap().parent().unwrap().to_path_buf();
        crate::core::source::remove_test_index_source(
            crate::core::game::GameId::Halo3.as_str(),
            &root,
        );
        let _ = std::fs::remove_dir_all(&root);

        let held = &app.model.kits[0].parsed_tags[&key];
        assert_eq!(app.model.status, "Bitmap reimported and reloaded");
        assert!(!held.dirty.is_set(), "a replaced clean document came in dirty");
        // The stamp of the file as the reimport left it: same bytes, and the
        // document has to say so without a second read.
        assert!(held.disk.is_some(), "the new document carries no disk stamp");
        assert_ne!(held.disk, stale, "the old stamp was carried over");
        assert_ne!(held.id, replaced_id, "the document was not replaced at all");
        assert_ne!(held.disk, stale, "the old stamp was carried over");
        assert!(
            !app.model.kits[0].disk.notices.contains_key(&key),
            "the banner is still asking about a change that was already taken",
        );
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
        assert!(app.kit_tools.terminal.lines.is_empty());
    }
}
