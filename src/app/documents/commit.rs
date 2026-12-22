//! The one way a change of a tag reaches everybody who shows it.
//!
//! Who changes a document hands over the [`Committed`] it got; who writes a
//! tag's file says which. Once per frame [`Baboon::publish_changes`] tells
//! the listeners, in a fixed order, what changed since the last time.

use super::*;
use super::changes::{ChangedTag, DueBatch};

use blam_sim::tag_files::TagKit;
use blam_tags::{ChangeCause, ChangedParts, TagChange, TagKey, TagVersion};

use crate::app::ui_kit::pace::window_hidden;
use crate::core::document::{Committed, LayoutStamp};
use crate::core::source::store;
use crate::core::tag_key::path_relative_to;

impl Baboon {
    /// Take in what one action of the user changed, called once after every
    /// document of it holds its new content: no reader then sees half of the
    /// action.
    pub(in crate::app) fn commit_documents(&mut self, kit_index: usize, commits: Vec<(String, Committed)>) {
        self.commit_run(kit_index, commits, true);
    }

    /// [`Self::commit_documents`]; `settled` is false for an edit in the
    /// middle of a drag, of which the end is published as well.
    pub(in crate::app) fn commit_run(&mut self, kit_index: usize, mut commits: Vec<(String, Committed)>, settled: bool) {
        // An undo that differs in nothing still moves the version, which the
        // readers compare.
        commits.retain(|(_, committed)| {
            debug_assert_eq!(committed.before.document, committed.after.document);
            debug_assert!(
                committed.parts == ChangedParts::Nothing
                    || committed.after.revision == committed.before.revision.wrapping_add(1),
                "a content change must advance the document revision",
            );
            committed.parts != ChangedParts::Nothing || !committed.from.same(&committed.to)
        });
        if commits.is_empty() {
            return;
        }
        let kit = self.model.kits[kit_index].id;
        for (key, committed) in &commits {
            if committed.layout_changed {
                self.views[kit].edit_buffers.forget_tag(key);
                self.close_void_popups(kit_index, key);
            }
        }
        // A load that starts later in this frame must see the edit.
        let mut changes = Vec::with_capacity(commits.len());
        let mut changed_keys = Vec::with_capacity(commits.len());
        for (key, committed) in commits {
            if let Some(tag) = self.documents.changes.register(&self.model.kits[kit_index], &key) {
                let Committed { from, to, parts, cause, .. } = committed;
                changes.push(ChangedTag {
                    change: TagChange { tag, from, to, parts, cause, settled },
                    entry: Some(Arc::from(key.as_str())),
                });
            }
            changed_keys.push(key);
        }
        self.record_scenario_commit(kit_index, move |key| changed_keys.iter().any(|changed| changed == key));
        for changed in changes {
            self.documents.changes.push(kit, changed);
        }
        self.egui_ctx.request_repaint();
    }

    /// Close the color and function popups over the tag `key` that opened
    /// before its blocks changed shape: the path such a popup writes to may
    /// name another element now. One that opened on the shape the tag has now
    /// stays.
    fn close_void_popups(&mut self, kit_index: usize, key: &str) {
        let kit = self.model.kits[kit_index].id;
        let Some(now) = self.model.kits[kit_index].parsed_tags.get(key).map(TagDocument::layout_stamp) else {
            return;
        };
        let is_void = |popup_kit: KitId, tag_key: &str, opened_at: Option<LayoutStamp>| {
            popup_kit == kit && tag_key == key && opened_at.is_some_and(|stamp| stamp != now)
        };
        let function_closed = self
            .dialogs
            .close_where::<FunctionPopupWindow>(|window| {
                window.popup.as_ref().is_some_and(|popup| is_void(window.kit, popup.tag_key(), window.opened_at))
            })
            .is_some();
        // The function editor's own color picker goes with it.
        self.dialogs.close_where::<ColorPopupWindow>(|window| {
            window.popup.as_ref().is_some_and(|popup| {
                if popup.edits_function_draft() {
                    function_closed
                } else {
                    is_void(window.kit, popup.tag_key(), window.opened_at)
                }
            })
        });
    }

    /// Something outside the documents changed a tag or a kit file. `entry`:
    /// the browser's key, if there is one.
    pub(in crate::app) fn queue_change(&mut self, kit: KitId, change: TagChange, entry: Option<Arc<str>>) {
        self.documents.changes.push(kit, ChangedTag { change, entry });
        self.egui_ctx.request_repaint();
    }

    /// Baboon itself wrote, renamed or deleted `files` under the kit (a move,
    /// an import, an extract into tags). Costs one stat per file: a job that
    /// wrote many calls [`written_changes`] on its worker and passes the
    /// result to [`Self::queue_changes`].
    pub(in crate::app) fn files_written(&mut self, kit_index: usize, files: &[PathBuf], cause: ChangeCause) {
        let kit = &self.model.kits[kit_index];
        let Some(source) = &kit.source else {
            return;
        };
        let changes = written_changes(&source.tags, files, cause);
        self.queue_changes(kit.id, changes);
    }

    /// Queue `changes` of files or packages. The next read asks the files
    /// again, and the folder watch leaves alone what Baboon wrote itself.
    pub(in crate::app) fn queue_changes(&mut self, kit: KitId, changes: Vec<ChangedTag>) {
        if changes.is_empty() {
            return;
        }
        if let Some(index) = self.model.kit_index(kit) {
            let kit = &mut self.model.kits[index];
            let file_of = |changed: &ChangedTag| changed.entry.as_deref().and_then(file_key_path).map(Path::to_path_buf);
            if let Some(source) = &kit.source {
                let files: Vec<PathBuf> = changes.iter().filter_map(file_of).collect();
                let files: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
                store::instances().mark_changed(source.tags.store().backend().as_ref(), &files);
            }
            for changed in changes.iter().filter(|changed| is_own_write(changed.change.cause)) {
                let Some(file) = file_of(changed) else { continue };
                match &changed.change.to {
                    TagVersion::File(stamp) => kit.disk.note_own_write(&file, Some(*stamp)),
                    TagVersion::Missing => kit.disk.note_own_write(&file, None),
                    TagVersion::Packed(_) | TagVersion::Document { .. } => {}
                }
            }
        }
        for changed in changes {
            self.documents.changes.push(kit, changed);
        }
        self.egui_ctx.request_repaint();
    }

    /// Tell everybody what changed since the last frame. Runs without a UI
    /// pass too (a minimized window).
    pub(in crate::app) fn publish_changes(&mut self, ctx: &egui::Context) {
        self.documents.changes.reconcile(&self.model);
        // Nobody holds a button over a window that cannot be seen, whatever
        // its last event was.
        let released = !ctx.input(|input| input.pointer.any_down()) || window_hidden(ctx);
        let due = self.documents.changes.take_due(&self.model, released);
        if due.is_empty() {
            return;
        }
        self.documents.changes.set_publishing(true);
        for due in &due {
            self.tell_listeners(due, ctx);
        }
        self.documents.changes.set_publishing(false);
    }

    /// The order matters: the raw tags' table asks the files again before
    /// anybody reads, and sound plans what the previews show.
    fn tell_listeners(&mut self, due: &DueBatch, ctx: &egui::Context) {
        let batch = &due.batch;
        // Of a workspace that closed, only the previews and players may still
        // hold a tag.
        if let Some(index) = self.model.kit_index(batch.kit) {
            if let Some(source) = &self.model.kits[index].source
                && !due.on_disk.is_empty()
            {
                let changed: Vec<TagKey> = due.on_disk.iter().map(|&place| batch.changes[place].tag.clone()).collect();
                let files: Vec<&Path> =
                    due.on_disk.iter().filter_map(|&place| file_key_path(batch.entries[place].as_deref()?)).collect();
                store::note_batch(&source.tags, &changed, &files);
            }
            self.kit_rows_changed(batch);
            self.find_results_changed(batch);
            self.thumbnails.changed(batch);
            self.shader_grids_changed(batch, ctx);
            self.bitmap_pages_changed(batch);
            self.menus_changed(batch);
        }
        self.previews_tags_changed(&batch.changes, ctx);
        crate::app::audio::scene::tags_changed(ctx, batch.kit, &batch.changes);
    }
}

/// Whether a change of this cause is Baboon's own write, which the folder
/// watch reports a moment later.
fn is_own_write(cause: ChangeCause) -> bool {
    match cause {
        ChangeCause::Edit
        | ChangeCause::Undo
        | ChangeCause::Save
        | ChangeCause::Import
        | ChangeCause::Rename
        | ChangeCause::Delete
        | ChangeCause::Close => true,
        ChangeCause::Disk | ChangeCause::Mount => false,
    }
}

/// Which tags and kit files `files` are, each at the version it has on disk
/// now; one outside the kit is left out. Any thread, one stat per file.
pub(in crate::app) fn written_changes(tags: &TagKit, files: &[PathBuf], cause: ChangeCause) -> Vec<ChangedTag> {
    let store = tags.store();
    let backend = store.backend();
    files
        .iter()
        .filter_map(|file| {
            let (tag, to, entry) = match backend.tag_file_name_from_path(file) {
                Some(name) => {
                    let entry: Arc<str> = Arc::from(file_entry_key(file));
                    (TagKey::of(store.id(), &name), backend.tag_version(&name), Some(entry))
                }
                None => {
                    // Arbitrary files under tags are not dependencies of a
                    // kit-file reader and do not name a missing tag.
                    if path_relative_to(file, backend.root_directory_path()).is_some() {
                        return None;
                    }
                    let relative = path_relative_to(file, tags.kit_folder()?)?;
                    (TagKey::kit_file(store.id(), &relative.to_string_lossy()), kit_file_version(file), None)
                }
            };
            // What it was before is not known any more.
            let from = TagVersion::File(TagFileStamp::unknown());
            let change = TagChange { tag, from, to, parts: ChangedParts::Whole, cause, settled: true };
            Some(ChangedTag { change, entry })
        })
        .collect()
}

fn kit_file_version(file: &Path) -> TagVersion {
    match TagFileStamp::of_file(file) {
        Ok(stamp) => TagVersion::File(stamp),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => TagVersion::Missing,
        Err(_) => TagVersion::File(TagFileStamp::unknown()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::{LooseKit, app, edit_field};

    const FIELD: &str = "node list checksum";

    /// A kit with one render model, open.
    fn open_model(name: &str) -> (LooseKit, Baboon, String) {
        let kit = LooseKit::new(name, "halo3_mcc");
        kit.write_mcc(r"objects\crate", "render_model", |_| {});
        let mut app = app();
        kit.install(&mut app);
        let key = kit.open(&mut app, r"objects\crate.render_model");
        assert!(due(&mut app).is_empty(), "opening a tag changes nothing");
        (kit, app, key)
    }

    /// What the listeners would be told now.
    fn due(app: &mut Baboon) -> Vec<TagChange> {
        app.documents.changes.reconcile(&app.model);
        let due = app.documents.changes.take_due(&app.model, true);
        due.into_iter().flat_map(|due| due.batch.changes).collect()
    }

    fn tag_of(app: &Baboon, key: &str) -> TagKey {
        let kit = &app.model.kits[app.model.active];
        let source = kit.source.as_ref().expect("a source");
        store::tag_key(&source.tags, kit.entry_for_key(key).expect("its entry"))
    }

    fn document<'a>(app: &'a Baboon, key: &str) -> &'a TagDocument {
        &app.model.kits[app.model.active].parsed_tags[key]
    }

    /// An edit can be read as soon as it is made, and the listeners hear of it
    /// once, with the field it changed; undoing it gives the state its old
    /// number back.
    #[test]
    fn an_edit_is_read_at_once_and_told_once() {
        let (_kit, mut app, key) = open_model("commit-edit");
        let tag = tag_of(&app, &key);
        edit_field(&mut app, &key, FIELD, "7");

        let open = store::open_tags().get(&tag).expect("an open document");
        assert!(open.version.same(&document(&app, &key).version()));
        assert!(Arc::ptr_eq(&open.tag, &document(&app, &key).share().0));

        let told = due(&mut app);
        assert_eq!(told.len(), 1);
        assert_eq!((told[0].cause, told[0].settled), (ChangeCause::Edit, true));
        assert!(told[0].parts != ChangedParts::Whole && told[0].parts.touches_name(FIELD));
        assert!(told[0].to.same(&open.version));
        assert!(due(&mut app).is_empty(), "told once");

        edit_field(&mut app, &key, FIELD, "8");
        app.undo_current_tag();
        assert!(due(&mut app).is_empty(), "undone before anybody saw it: {}", app.model.status);
        app.undo_current_tag();
        let told = due(&mut app);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].cause, ChangeCause::Undo);
        assert!(matches!(told[0].to, TagVersion::File(_)), "it equals its file again");
    }

    /// A save changes the version and nothing else.
    #[test]
    fn a_save_changes_nothing_but_the_version() {
        let (_kit, mut app, key) = open_model("commit-save");
        edit_field(&mut app, &key, FIELD, "7");
        assert_eq!(due(&mut app).len(), 1);
        app.save_tag_by_key(&key).expect("the tag saves");
        let told = due(&mut app);
        assert_eq!(told.len(), 1);
        assert_eq!((told[0].cause, &told[0].parts), (ChangeCause::Save, &ChangedParts::Nothing));
        assert!(matches!(told[0].from, TagVersion::Document { .. }) && matches!(told[0].to, TagVersion::File(_)));
    }

    /// Whoever read a document's unsaved edits reads the file once it closed.
    #[test]
    fn a_closed_document_leaves_its_file() {
        let (_kit, mut app, key) = open_model("commit-close");
        let tag = tag_of(&app, &key);
        edit_field(&mut app, &key, FIELD, "7");
        assert_eq!(due(&mut app).len(), 1);
        let active = app.model.active;
        app.model.kits[active].parsed_tags.remove(&key);
        let told = due(&mut app);
        assert!(store::open_tags().get(&tag).is_none());
        assert_eq!(told.len(), 1);
        assert_eq!((told[0].cause, &told[0].parts), (ChangeCause::Close, &ChangedParts::Whole));
        assert!(matches!(told[0].to, TagVersion::File(_)));
    }

    /// A tag's file, another file of the kit, one that is gone and one of
    /// nobody's.
    #[test]
    fn written_files_are_named_as_their_readers_name_them() {
        let (kit, app, key) = open_model("commit-files");
        let source = app.model.kits[app.model.active].source.as_ref().expect("a source");
        let shader = kit.root.parent().expect("a kit folder").join("source").join("lit.fx");
        fs::create_dir_all(shader.parent().expect("a folder")).unwrap();
        fs::write(&shader, b"float4 main;").unwrap();
        let files =
            [kit.path(r"objects\crate.render_model"), shader, kit.path(r"objects\gone.model"), kit.base.join("else.txt")];
        let changes = written_changes(&source.tags, &files, ChangeCause::Import);
        assert_eq!(changes.len(), 3);
        assert_eq!((&changes[0].change.tag, changes[0].entry.as_deref()), (&tag_of(&app, &key), Some(key.as_str())));
        assert!(matches!(changes[0].change.to, TagVersion::File(_)));
        assert_eq!(changes[1].change.tag.group, TagKey::KIT_FILE);
        assert_eq!((changes[1].change.tag.name.as_str(), changes[1].entry.is_none()), (r"source\lit.fx", true));
        assert!(matches!(changes[2].change.to, TagVersion::Missing));
    }
}
