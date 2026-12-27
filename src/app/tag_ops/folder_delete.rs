//! Confirm and recoverably delete a loose folder, without rebuilding the tag set.
use super::*;
use crate::app::documents::changes::ChangedTag;
use crate::app::documents::commit::written_changes;
use crate::app::shell::LockKind;
use super::folder_rename::outside_referrer_paths;
use blam_sim::tag_files::TagKit;
use blam_tags::ChangeCause;

pub(in crate::app) struct DeleteFolderConfirm {
    kit: KitId,
    root: PathBuf,
    relative: PathBuf,
    entries: Vec<TagEntry>,
    outside_referrers: Option<Vec<String>>,
    scripts: Option<super::script_fixes::ScriptCheck>,
}

pub(in crate::app) struct DeletedFolder {
    /// The tags folder the job deleted from, so the cleanup lands on the kit
    /// that still has it loaded, not merely the one with the same id.
    root: PathBuf,
    relative: PathBuf,
    keys: HashSet<String>,
    /// Every file that went, tags and others, for whoever showed one.
    changes: Vec<ChangedTag>,
    destination: PathBuf,
    warning: Option<String>,
}

/// Resolve only a real descendant directory; never the tags root, a parent,
/// or a directory reached through a symlink/junction.
fn checked_folder(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    if relative.as_os_str().is_empty() || !relative.components()
        .all(|part| matches!(part, std::path::Component::Normal(_))) {
        return Err("Choose a folder inside the tags directory; the tags root cannot be deleted".into());
    }
    let canonical_root = root.canonicalize().map_err(|error| error.to_string())?;
    let mut folder = root.to_path_buf();
    for component in relative.components() {
        folder.push(component);
        if fs::symlink_metadata(&folder).map_err(|error| error.to_string())?.file_type().is_symlink() {
            return Err("Folders reached through links cannot be deleted".into());
        }
    }
    let resolved = folder.canonicalize().map_err(|error| error.to_string())?;
    if resolved == canonical_root || !resolved.starts_with(&canonical_root) || !folder.is_dir() {
        return Err("Choose a real folder inside the tags directory".into());
    }
    Ok(folder)
}

fn referrers(model: &Model, confirm: &DeleteFolderConfirm) -> Option<Vec<String>> {
    if confirm.entries.is_empty() { return Some(Vec::new()); }
    let kit = model.kit_index(confirm.kit)?;
    let source = model.kits[kit].source.as_ref()?;
    outside_referrer_paths(source, &confirm.entries, &source.names)
}

impl Dialog for DeleteFolderConfirm {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let Some(index) = cx.model.kit_index(self.kit) else { return false; };
        if cx.model.loaded_tags_root_for(index).as_ref() != Some(&self.root) { return false; }
        // A modal blocks editing. Cache a completed preview instead of
        // repeatedly walking a large folder's references during every repaint.
        if self.outside_referrers.is_none() { self.outside_referrers = referrers(cx.model, self); }
        // Scripts that name the folder's tags lose them too. The closure runs
        // only when the check starts, so the paths are borrowed there rather
        // than copied every frame.
        let entries = &self.entries;
        let scripts = super::script_fixes::ScriptCheck::rows_for(&mut self.scripts, cx, self.kit, |_| {
            crate::core::script_paths::ScriptChanges::deleting(entries.iter().map(|entry| entry.display_path.as_str()))
        });
        let outside = &self.outside_referrers;
        let unsaved = self.entries.iter().filter(|entry| cx.model.kits[index].parsed_tags.get(&entry.key)
            .is_some_and(|document| document.dirty.is_set())).count();
        let kit = &cx.model.kits[index];
        let source = kit.source.as_ref();
        let game = source.and_then(|source| source.source.game());
        let rows = match (outside, source) {
            (Some(paths), Some(source)) => crate::app::ui_kit::review_rows::referrer_rows(paths, &source.names, game),
            _ => Vec::new(),
        };
        let mut notes = vec!["Tags inside this folder aren't listed, since they're deleted too.".to_owned()];
        if outside.is_none() {
            notes.push(if kit.index_jobs.building_references || kit.scanning_entries {
                "Checking references before deletion…".to_owned()
            } else {
                "The reference count is unavailable. Build the reference index before deleting this folder.".to_owned()
            });
        }
        let tags = self.entries.len();
        let mut delete = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::unique("delete_folder_confirm"))
            .frame(egui::Frame::window(&cx.egui.global_style()))
            .show(cx.egui, |ui| {
                use crate::app::ui_kit::review_rows::{ITEM_ROW_HEIGHT, RowIcon, draw_item_row, draw_references_box, missing_references_title, references_box_height};
                WindowHeader::new("Delete Folder?").icon(ButtonIcon::Garbage)
                    .width(window_width(cx.egui, 480.0)).gap(12.0).draw(ui);
                crate::app::ui_kit::review_rows::padded_body(ui, |ui| {
                    draw_item_row(ui, RowIcon::Folder, game, &tag_path::relative_tag_path(&self.relative), ITEM_ROW_HEIGHT);
                    ui.add_space(10.0);
                    ui.label(format!("This folder contains {tags} {}. The entire folder, including subfolders and other files, will be moved to Baboon's deleted-tags folder so it can be recovered by hand.", if tags == 1 { "tag" } else { "tags" }));
                    if unsaved > 0 {
                        ui.add_space(6.0);
                        ui.label(format!("{unsaved} {} unsaved edits that will be discarded.", if unsaved == 1 { "tag has" } else { "tags have" }));
                    }
                    ui.add_space(14.0);
                    let max = (window_work_area(cx.egui).height() * 0.4).clamp(120.0, 320.0);
                    let height = references_box_height(scripts.total(rows.len()), notes.len() + scripts.note_lines(), max);
                    draw_references_box(ui, &missing_references_title(scripts.total(rows.len())), &rows, &scripts, &notes, game, height);
                });
                ui.add_space(12.0);
                popup_footer(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        cancel = icon_text_button(ui, ButtonIcon::Clear, "Cancel", true).clicked();
                        delete = accent_icon_text_button(ui, ButtonAccent::Destructive, ButtonIcon::Garbage, "Delete Folder", outside.is_some() && !scripts.checking)
                            .on_disabled_hover_text(if scripts.checking {
                                crate::app::ui_kit::review_rows::ScriptRows::WAITING
                            } else {
                                "Available once references are checked."
                            })
                            .clicked();
                    });
                });
            });
        if delete { cx.send(TagOpsCommand::DeleteFolder); }
        !cancel && !response.should_close()
    }
}

impl Baboon {
    pub(in crate::app) fn open_delete_folder(&mut self, relative: PathBuf, ctx: &egui::Context) {
        if self.refuse_read_only_edit(self.model.active) { return; }
        let result = (|| {
            if self.tag_ops.folder_refactor.is_some() { return Err("A folder operation is already running".to_owned()); }
            let root = self.model.loaded_tags_root().ok_or("Deletion requires a loose tags folder")?;
            let folder = checked_folder(&root, &relative)?;
            let source = self.model.source().ok_or("The source is no longer loaded")?;
            let entries = if source.complete_scan {
                source.full_entry_set().iter().filter(|entry| matches!(&entry.location,
                    TagEntryLocation::LooseFile(path) if path.starts_with(&folder))).cloned().collect()
            } else {
                scan_folder_subtree_entries(&root, &relative, &source.names).map_err(|error| error.to_string())?
            };
            Ok(DeleteFolderConfirm { kit: self.model.active_kit_id(), root, relative, entries, outside_referrers: None, scripts: None })
        })();
        match result {
            Ok(confirm) => {
                let needs_index = referrers(&self.model, &confirm).is_none();
                self.dialogs.open(confirm);
                if needs_index { self.begin_build_reverse_dependencies(ctx, false); }
            }
            Err(error) => self.model.error(error),
        }
    }

    pub(in crate::app) fn begin_delete_folder(&mut self, ctx: &egui::Context) {
        let Some(confirm) = self.dialogs.close::<DeleteFolderConfirm>() else { return; };
        if !self.focus_navigation_kit(confirm.kit) || self.refuse_read_only_edit(self.model.active) { return; }
        if self.model.loaded_tags_root().as_ref() != Some(&confirm.root) {
            self.model.warning("The folder's source has changed; deletion was cancelled");
            return;
        }
        if self.tag_ops.folder_refactor.is_some() || referrers(&self.model, &confirm).is_none() {
            self.model.warning("Wait for the folder operation or reference check to finish before deleting");
            return;
        }
        let stamp = self.model.kit_stamp();
        let game = self.model.source().and_then(|source| source.game);
        let recovery_target = match self.prepare_loose_recovery_target(self.model.active) {
            Ok(target) => target,
            Err(error) => { self.model.error(error); return; }
        };
        let names = self.model.names().clone();
        let Some(tags) = self.model.source().map(|source| source.tags.clone()) else {
            self.model.warning("The source is no longer loaded");
            return;
        };
        let tx = self.tx.clone();
        // A new file operation: the last import can no longer be undone.
        self.forget_import_undo();
        self.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind: crate::app::shell::LockKind::Folder,
            label: format!("Deleting {}", tag_path::relative_tag_path(&confirm.relative)),
            phase: "Moving folder to deleted-tags".into(), progress: None,
        });
        self.spawn_job(move || WorkerMessage::FolderDeleteFinished { stamp,
            result: delete_folder(confirm, game, &names, &tags, &recovery_target, &tx),
        }, move |_| WorkerMessage::FolderDeleteFinished { stamp, result: Err("Folder deletion worker crashed".into()) });
        ctx.request_repaint();
    }

    pub(in crate::app) fn handle_folder_delete_finished(&mut self, stamp: KitStamp,
        result: Result<DeletedFolder, String>, ctx: &egui::Context) {
        self.tag_ops.folder_refactor = None;
        let done = match result {
            Ok(done) => done,
            Err(error) => { self.model.error(error); return; }
        };
        // By kit id and tags folder, not by generation: the folder is already
        // gone from disk, and anything that moved the generation while the job
        // ran (an index refresh, a reference jump, closing a missing tab) used
        // to skip the whole cleanup, leaving the deleted tags open and saveable
        // -- saving one recreated the folder. A kit that reloaded a different
        // folder under the same id is still left alone.
        let kit = self.model.kit_index(stamp.kit)
            .filter(|&index| self.model.loaded_tags_root_for(index).as_deref() == Some(done.root.as_path()));
        if let Some(index) = kit {
            let tabs: HashSet<_> = self.model.kits[index].parsed_tags.keys().chain(self.model.kits[index].open_tabs.iter())
                .filter(|key| done.keys.contains(*key)).cloned()
                .chain(self.views[stamp.kit].browser.folder_browsers.iter()
                    .filter(|(_, pane)| pane.rel_path.starts_with(&done.relative)).map(|(key, _)| key.clone())).collect();
            for key in tabs {
                let mut both = self.kit_and_view(index);
                both.close_tag_pane(&key);
                both.drop_document(&key);
            }
            for key in &done.keys { self.forget_campaign_overlay(index, key); }
            let root = self.model.loaded_tags_root_for(index);
            let kit = &mut self.model.kits[index];
            if kit.selected_key.as_ref().is_some_and(|key| done.keys.contains(key)) { kit.selected_key = None; }
            for key in &done.keys {
                kit.forget_tag_row(key);
            }
            // In one pass: forgetting tag by tag scans every keyworded tag for
            // each one deleted.
            kit.keywords.forget_tags(done.keys.iter().map(String::as_str));
            // The folder's own keywords, and its folders', go with it.
            if let Some(root) = root {
                kit.keywords.forget_folder(&crate::core::tag_key::folder_entry_key(
                    &root, &tag_path::relative_tag_path(&done.relative)));
            }
            kit.keywords.save_if_dirty();
            kit.pending_container_folders.retain(|folder| !tag_path::to_relative(folder).starts_with(&done.relative));
            if let Some(source) = kit.source.as_mut() {
                crate::core::source::retain_loaded_folder_entries(&mut source.tree, &mut source.entries, |entry| !done.keys.contains(&entry.key));
                prune_folder(&mut source.tree.children, &done.relative);
                source.all_entries.retain(|entry| !done.keys.contains(&entry.key));
                source.group_tree = crate::core::source::build_group_tree(source.full_entry_set());
            }
            kit.entries_changed();
            self.queue_changes(stamp.kit, done.changes);
            self.refresh_favorite_entries_for(index);
            let browser = &mut self.views[self.model.kits[index].id].browser;
            for view in browser.views_mut() {
                if view.reveal_target.as_ref().is_some_and(|target| done.keys.contains(&target.key)) {
                    view.reveal_target = None;
                }
            }
        }
        let kind = if done.warning.is_some() { StatusKind::Warning } else { StatusKind::Info };
        self.model.set_status(Status::new(kind, format!("Deleted {} ({} tags) — moved to {}{}", tag_path::relative_tag_path(&done.relative),
            done.keys.len(), done.destination.display(), done.warning.map(|warning| format!("; {warning}")).unwrap_or_default())));
        ctx.request_repaint();
    }
}

fn prune_folder(children: &mut Vec<crate::core::source::TagTreeNode>, relative: &Path) {
    children.retain(|node| !node.rel_path.starts_with(relative));
    for node in children { prune_folder(&mut node.children, relative); }
}

fn delete_folder(confirm: DeleteFolderConfirm, game: Option<GameId>, names: &TagNameIndex, tags: &TagKit,
    recovery_target: &(PathBuf, crate::core::recovery::RecoveryOrigin),
    tx: &Sender<WorkerMessage>) -> Result<DeletedFolder, String> {
    let folder = checked_folder(&confirm.root, &confirm.relative)?;
    let current = scan_folder_subtree_entries(&confirm.root, &confirm.relative, names).map_err(|error| error.to_string())?;
    let keys: HashSet<_> = current.into_iter().map(|entry| entry.key).collect();
    if keys != confirm.entries.iter().map(|entry| entry.key.clone()).collect() {
        return Err("Folder contents changed. Open Delete Folder again to review the new tag count.".into());
    }
    // Listed while they are still there to list.
    let files: Vec<PathBuf> = walkdir::WalkDir::new(&folder)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|item| !item.file_type().is_dir())
        .map(walkdir::DirEntry::into_path)
        .collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let destination = crate::core::recovery::prepare_batch(&recovery_target.0, &recovery_target.1,
        &confirm.relative, "delete folder", now.as_secs())?;
    if let Err(error) = move_folder_to_trash(&confirm.root, &confirm.relative, &destination, tx) {
        // Reserved before the move's own checks ran; a refused or failed
        // move leaves no batch describing a deletion that never happened.
        super::delete::discard_unused_recovery_batch(&destination, &confirm.relative);
        return Err(error);
    }
    let changes = written_changes(tags, &files, ChangeCause::Delete);
    // A failed cache write must not hide the completed deletion from the UI.
    let warning = game.and_then(|game| (|| -> anyhow::Result<()> {
        if let Some(mut writer) = crate::core::source::EntryIndexWriter::open(game.as_str(), &confirm.root)? {
            for key in &keys { writer.delete_with_dependencies(key)?; }
        }
        Ok(())
    })().err().map(|error| format!("Could not update the saved index: {error}")));
    Ok(DeletedFolder { root: confirm.root, relative: confirm.relative, keys, changes, destination, warning })
}

fn move_folder_to_trash(root: &Path, relative: &Path, destination: &Path,
    tx: &Sender<WorkerMessage>) -> Result<(), String> {
    let folder = checked_folder(root, relative)?;
    if destination.exists() { return Err(format!("{} already exists; no files were moved", destination.display())); }
    // Preflight every descendant before moving anything. In particular a
    // cross-volume copy must never follow a junction outside this folder.
    let canonical = folder.canonicalize().map_err(|error| error.to_string())?;
    for item in walkdir::WalkDir::new(&folder).follow_links(false) {
        let item = item.map_err(|error| error.to_string())?;
        if item.file_type().is_symlink() || !item.path().canonicalize().map_err(|error| error.to_string())?.starts_with(&canonical) {
            return Err("Folders containing links cannot be deleted; no files were moved".into());
        }
    }
    let parent = destination.parent().ok_or("The recovery folder has no parent")?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    if parent.canonicalize().map_err(|error| error.to_string())?.starts_with(&canonical) {
        return Err("The recovery folder cannot be inside the folder being deleted".into());
    }
    match fs::rename(&folder, destination) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {},
        Err(error) => return Err(format!("Could not move {} to recovery; no files were removed: {error}", folder.display())),
    }
    // Another drive: copy everything to recovery, then remove the originals
    // through the same rollback journal as Delete Selected Items, so a file
    // that can't be removed partway puts every removed one back.
    send_folder_refactor_progress(tx, LockKind::Folder, "Deleting folder", "Copying to the recovery folder", None);
    fs::create_dir(destination).map_err(|error| error.to_string())?;
    for item in walkdir::WalkDir::new(&folder).follow_links(false).min_depth(1) {
        let item = item.map_err(|error| error.to_string())?;
        if item.file_type().is_dir() {
            let relative = item.path().strip_prefix(&folder).map_err(|error| error.to_string())?;
            fs::create_dir_all(destination.join(relative)).map_err(|error| error.to_string())?;
        }
    }
    checked_folder(root, relative)?;
    let mut journal = crate::core::folder_merge::Transaction::for_kit(root)?;
    let removed = journal.delete_items(std::slice::from_ref(&folder), |path| {
        let saved = destination.join(path.strip_prefix(&folder).map_err(|error| error.to_string())?);
        crate::core::folder_merge::copy_backup(path, &saved)
    });
    match removed {
        Ok(()) => {
            journal.commit();
            Ok(())
        }
        Err(error) => Err(journal.rollback(&format!("Could not delete {}: {error}", folder.display()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::{app, ctx, LooseKit, group_tag, set_reference};

    fn fixture() -> LooseKit {
        let kit = LooseKit::new("delete-folder", "halo3_mcc");
        let render = group_tag("halo3_mcc", "render_model");
        let collision = group_tag("halo3_mcc", "collision_model");
        kit.write_mcc("doomed/render", "render_model", |_| {});
        kit.write_mcc("doomed/sub/collision", "collision_model", |_| {});
        for path in ["doomed/internal", "outside/user"] {
            kit.write_mcc(path, "model", |tag| {
                set_reference(tag, "render model", render, "doomed\\render");
                set_reference(tag, "collision model", collision, "doomed\\sub\\collision");
            });
        }
        kit
    }

    #[test]
    fn confirmation_counts_distinct_outside_tags_and_cancel_keeps_everything() {
        let kit = fixture();
        let mut app = app();
        kit.install_indexed(&mut app);
        app.open_delete_folder("doomed".into(), &ctx());
        let confirm = app.dialogs.get::<DeleteFolderConfirm>().unwrap();
        assert_eq!(confirm.entries.len(), 3);
        assert_eq!(referrers(&app.model, confirm).unwrap(), ["outside\\user.model"]);
        app.dialogs.close::<DeleteFolderConfirm>();
        assert!(kit.path("doomed/render.render_model").exists());
        assert!(kit.path("doomed/internal.model").exists());
        for invalid in ["", ".", "..", "doomed/../outside"] {
            app.open_delete_folder(invalid.into(), &ctx());
            assert!(app.dialogs.get::<DeleteFolderConfirm>().is_none(), "{invalid}");
        }
    }

    #[test]
    fn folder_moves_as_a_whole_and_finish_removes_only_its_documents_and_index_rows() {
        let kit = fixture();
        fs::write(kit.root.join("doomed/readme.txt"), b"keep these bytes").unwrap();
        let mut app = app();
        kit.install_indexed(&mut app);
        let internal = kit.open(&mut app, "doomed/internal.model");
        let outside = kit.open(&mut app, "outside/user.model");
        let outside_bytes = fs::read(kit.path("outside/user.model")).unwrap();
        app.open_delete_folder("doomed".into(), &ctx());
        let confirm = app.dialogs.close::<DeleteFolderConfirm>().unwrap();
        let keys = confirm.entries.iter().map(|entry| entry.key.clone()).collect();
        let stamp = app.model.kit_stamp();
        let destination = kit.root.parent().unwrap().join("recovery/doomed");
        let (tx, _rx) = mpsc::channel();
        move_folder_to_trash(&kit.root, Path::new("doomed"), &destination, &tx).unwrap();
        assert_eq!(fs::read(destination.join("readme.txt")).unwrap(), b"keep these bytes");
        assert!(destination.join("sub/collision.collision_model").exists());
        assert!(!kit.root.join("doomed").exists());
        app.handle_folder_delete_finished(stamp, Ok(DeletedFolder {
            root: kit.root.clone(), relative: "doomed".into(), keys, changes: Vec::new(), destination, warning: None,
        }), &ctx());
        assert!(!app.model.kits[0].parsed_tags.contains_key(&internal));
        assert!(app.model.kits[0].parsed_tags.contains_key(&outside));
        assert_eq!(fs::read(kit.path("outside/user.model")).unwrap(), outside_bytes);
        let source = app.model.source().unwrap();
        assert_eq!(source.full_entry_set().len(), 1);
        assert!(!source.tree.children.iter().any(|node| node.rel_path == Path::new("doomed")));
        assert!(!source.reverse_dependencies.as_ref().unwrap().contains_tag(&internal));
        assert!(source.reverse_dependencies.as_ref().unwrap().contains_tag(&outside));
    }

    /// The cleanup runs on the kit the folder was deleted from even when its
    /// generation moved during the job, and not on a kit that has since loaded
    /// another tags folder under the same id.
    #[test]
    fn a_finished_delete_cleans_up_after_a_generation_bump_but_not_another_folder() {
        for (root_moved, cleaned) in [(false, true), (true, false)] {
            let kit = fixture();
            let mut app = app();
            kit.install_indexed(&mut app);
            let internal = kit.open(&mut app, "doomed/internal.model");
            app.open_delete_folder("doomed".into(), &ctx());
            let confirm = app.dialogs.close::<DeleteFolderConfirm>().unwrap();
            let keys = confirm.entries.iter().map(|entry| entry.key.clone()).collect();
            let stamp = app.model.kit_stamp();
            let destination = kit.root.parent().unwrap().join("recovery/doomed");
            let (tx, _rx) = mpsc::channel();
            move_folder_to_trash(&kit.root, Path::new("doomed"), &destination, &tx).unwrap();
            // An index refresh landing mid-job.
            app.model.kits[0].entries_changed();
            let root = if root_moved { kit.root.join("elsewhere") } else { kit.root.clone() };
            app.handle_folder_delete_finished(stamp, Ok(DeletedFolder {
                root, relative: "doomed".into(), keys, changes: Vec::new(), destination, warning: None,
            }), &ctx());
            assert_eq!(
                !app.model.kits[0].parsed_tags.contains_key(&internal),
                cleaned,
                "root moved: {root_moved}"
            );
        }
    }

    #[test]
    fn a_changed_tag_set_or_occupied_recovery_destination_is_refused() {
        let kit = fixture();
        let mut app = app();
        kit.install_indexed(&mut app);
        app.open_delete_folder("doomed".into(), &ctx());
        let confirm = app.dialogs.close::<DeleteFolderConfirm>().unwrap();
        kit.write_mcc("doomed/new", "model", |_| {});
        let (tx, _rx) = mpsc::channel();
        let target = app.loose_recovery_context(0).unwrap();
        let tags = app.model.source().unwrap().tags.clone();
        assert!(delete_folder(confirm, Some(GameId::Halo3), &kit.names(), &tags, &target, &tx).is_err());
        assert!(kit.root.join("doomed").exists());
        let occupied = kit.root.parent().unwrap().join("occupied");
        fs::create_dir_all(&occupied).unwrap();
        fs::write(occupied.join("important.txt"), b"existing recovery").unwrap();
        assert!(move_folder_to_trash(&kit.root, Path::new("doomed"), &occupied, &tx).is_err());
        assert_eq!(fs::read(occupied.join("important.txt")).unwrap(), b"existing recovery");
        assert!(kit.root.join("doomed").exists());
    }

    #[cfg(windows)]
    #[test]
    fn locked_folder_delete_leaves_every_original_file_intact() {
        use std::os::windows::fs::OpenOptionsExt;
        let kit = fixture();
        let free = kit.root.join("doomed/aaa_free.txt");
        let locked = kit.root.join("doomed/zzz_locked.txt");
        fs::write(&free, b"unlocked").unwrap();
        fs::write(&locked, b"locked").unwrap();
        let _lock = fs::OpenOptions::new().read(true).share_mode(3).open(&locked).unwrap();
        let destination = kit.root.parent().unwrap().join("locked-recovery/doomed");
        let (tx, _rx) = mpsc::channel();
        assert!(move_folder_to_trash(&kit.root, Path::new("doomed"), &destination, &tx).is_err());
        assert_eq!(fs::read(&free).unwrap(), b"unlocked", "failed deletion must leave unlocked siblings intact too");
        assert!(kit.path("doomed/render.render_model").exists());
        assert!(!destination.exists(), "a sharing violation must not start a fallback copy");
    }

    #[test]
    fn folder_deletion_uses_profile_recovery_and_records_non_tag_contents() {
        let kit = fixture();
        let mut app = app();
        kit.install_indexed(&mut app);
        let root = kit.root.parent().unwrap().to_path_buf();
        let custom = root.join("deleted-tags");
        let id = uuid::Uuid::new_v4().to_string();
        app.model
            .prefs
            .custom_editing_kit_profiles
            .push(CustomEditingKitProfile {
                recovery: crate::core::recovery::RecoveryLocation {
                    name: "test_kit".into(),
                    folder: Some("deleted-tags".into()),
                },
                id: id.clone(),
                name: "Test Kit".into(),
                game: GameId::Halo3,
                root,
                read_only: false,
                git_tracked: false,
                icon: None,
                tags_folder: None,
                data_folder: None,
            });
        app.model.kits[0].profile = Some(EditingKitProfileIdentity {
            id: id.clone(),
            name: "Test Kit".into(),
        });
        fs::write(kit.root.join("doomed/readme.txt"), b"non-tag content").unwrap();
        fs::create_dir_all(kit.root.join("doomed/empty")).unwrap();
        app.open_delete_folder("doomed".into(), &ctx());
        app.begin_delete_folder(&ctx());
        crate::app::loose_fixture::pump_until(&mut app, "custom folder recovery", |app| {
            app.tag_ops.folder_refactor.is_none()
        });
        assert!(!kit.root.join("doomed").exists(), "{}", app.model.status);
        let destination = PathBuf::from(app.model.status.text().split(" — moved to ").nth(1).unwrap());
        assert!(destination.starts_with(custom.canonicalize().unwrap()));
        assert_eq!(
            fs::read(destination.join("readme.txt")).unwrap(),
            b"non-tag content"
        );
        assert!(destination.join("empty").is_dir());
        let batch = destination
            .ancestors()
            .find(|p| p.file_name().is_some_and(|n| n == "files"))
            .unwrap()
            .parent()
            .unwrap();
        let info: serde_json::Value =
            serde_json::from_slice(&fs::read(batch.join("recovery-info.json")).unwrap()).unwrap();
        assert_eq!(info["origin"]["kit_id"], id);
        assert_eq!(info["operation"], "delete folder");
    }

    #[test]
    fn confirmed_folder_deletion_runs_the_worker_and_keeps_a_recovery_copy() {
        let kit = fixture();
        let mut app = app();
        kit.install_indexed(&mut app);
        // Recovered inside the fixture rather than the user's own data folder.
        let recovery = crate::app::tag_ops::scope_recovery_to(
            &mut app,
            0,
            kit.root.parent().unwrap(),
        );
        app.open_delete_folder("doomed".into(), &ctx());
        app.begin_delete_folder(&ctx());
        crate::app::loose_fixture::pump_until(&mut app, "folder delete", |app| app.tag_ops.folder_refactor.is_none());
        assert!(!kit.root.join("doomed").exists(), "{}", app.model.status);
        assert_eq!(app.model.source().unwrap().full_entry_set().len(), 1);
        let destination = PathBuf::from(app.model.status.text().split(" — moved to ").nth(1).expect("recovery location"));
        assert!(destination.starts_with(recovery.canonicalize().unwrap()));
        assert!(destination.join("render.render_model").is_file());
        let _ = fs::remove_dir_all(&kit.base);
    }

    #[test]
    fn unavailable_reference_count_does_not_authorize_deletion() {
        let kit = fixture();
        let mut app = app();
        kit.install(&mut app);
        app.open_delete_folder("doomed".into(), &ctx());
        assert!(referrers(&app.model, app.dialogs.get::<DeleteFolderConfirm>().unwrap()).is_none());
        app.begin_delete_folder(&ctx());
        assert!(app.tag_ops.folder_refactor.is_none());
        assert!(kit.root.join("doomed").is_dir());
        crate::app::loose_fixture::pump_until(&mut app, "reference check", |app| !app.model.kits[0].index_jobs.building_references);
    }
}
