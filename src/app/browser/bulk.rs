//! Selection actions: one preflight, one review, one rollback journal per job.
use super::*;
use crate::app::documents::changes::ChangedTag;
use crate::app::documents::commit::written_changes;
use crate::app::references::dependency_entry_reference_path;
use crate::app::shell::{FolderRefactorFinished, FolderRefactorUiState, WorkerMessage};
use crate::app::tag_ops::{folder_merge_ops, folder_merge_review as review};
use crate::core::{folder_merge as disk, recovery};
use blam_sim::tag_files::TagKit;
use blam_tags::ChangeCause;

#[derive(Clone)]
pub(in crate::app) struct BulkRequest {
    pub stamp: KitStamp,
    pub pane: String,
    pub keys: Vec<String>,
    pub action: BulkAction,
    /// Where a Move or Copy goes when it is already chosen (a drop onto a
    /// folder); `None` asks with a folder picker.
    pub destination: Option<PathBuf>,
}
pub(in crate::app) struct BulkPrompt {
    pub request: BulkRequest,
    pub message: String,
    /// What Continue also does, which its label names: saving every unsaved
    /// tag first, or nothing more.
    pub saves_first: bool,
}
impl Dialog for BulkPrompt {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let mut open = true;
        let modal = egui::Modal::new(egui::Id::unique("bulk_browser_prompt"))
            .frame(egui::Frame::window(&cx.egui.global_style()))
            .show(cx.egui, |ui| {
                WindowHeader::new("Confirm Selection Action").icon(ButtonIcon::FolderClosed)
                    .width(window_width(cx.egui, 480.0)).gap(12.0).draw(ui);
                ui.label(&self.message);
                ui.add_space(12.0);
                popup_footer(ui, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_text_button(ui, ButtonIcon::Clear, "Cancel", true).clicked() {
                            open = false;
                        }
                        if icon_text_button(
                            ui,
                            ButtonIcon::Confirm,
                            if self.saves_first {
                                "Save All and Continue"
                            } else {
                                "Continue"
                            },
                            true,
                        )
                        .clicked()
                        {
                            cx.send(BrowserCommand::BulkConfirmed(self.request.clone()));
                            open = false;
                        }
                    });
                });
            });
        open && !modal.should_close()
    }
}
pub(in crate::app) struct BulkOutcome {
    pub done: FolderRefactorFinished,
    pub pane: String,
    pub completed: Vec<String>,
    pub deleted: Vec<String>,
    pub deleted_folders: Vec<PathBuf>,
    /// The deleted files' tags, for everything that shows or keeps something
    /// made from them. What a move or a copy wrote is reported where its
    /// result is installed, as for every other folder job.
    pub changes: Vec<ChangedTag>,
    pub renamed: bool,
    /// What went with a selected folder, for a copy, which has no review to
    /// say it in.
    pub note: Option<String>,
}

impl Baboon {
    pub(in crate::app) fn begin_browser_bulk(
        &mut self,
        pane: String,
        keys: Vec<String>,
        action: BulkAction,
        ctx: &egui::Context,
    ) {
        self.run_browser_bulk(
            BulkRequest {
                stamp: self.model.kit_stamp(),
                pane,
                keys,
                action,
                destination: None,
            },
            false,
            ctx,
        );
    }
    /// Items dropped onto `folder` (relative to the tags folder): the same
    /// Move or Copy as the selection menu's, with the folder already chosen.
    pub(in crate::app) fn begin_browser_drop(
        &mut self,
        pane: String,
        keys: Vec<String>,
        copy: bool,
        folder: PathBuf,
        ctx: &egui::Context,
    ) {
        let Some(root) = self.model.loaded_tags_root_for(self.model.active) else {
            return;
        };
        self.run_browser_bulk(
            BulkRequest {
                stamp: self.model.kit_stamp(),
                pane,
                keys,
                action: if copy {
                    BulkAction::Copy
                } else {
                    BulkAction::Move
                },
                destination: Some(root.join(folder)),
            },
            false,
            ctx,
        );
    }
    pub(in crate::app) fn run_browser_bulk(
        &mut self,
        mut request: BulkRequest,
        confirmed: bool,
        ctx: &egui::Context,
    ) {
        // A confirmed request has sat in a prompt, where an index refresh
        // can move the generation of the same workspace; it is matched by
        // kit and re-stamped, and every path is checked again below before
        // anything is touched. A fresh one must match exactly.
        let resolved = if confirmed {
            self.model.resolve_kit(request.stamp.kit)
        } else {
            self.model.resolve_stamp(request.stamp)
        };
        let Some(kit_index) = resolved else {
            self.model.warning("The workspace changed; select the items again");
            return;
        };
        request.stamp.generation = self.model.kits[kit_index].generation;
        if self.tag_ops.folder_refactor.is_some() {
            self.model.warning("A file operation is already running");
            return;
        }
        self.focus_kit(kit_index);
        if request.keys.is_empty() {
            return;
        }
        if request.action == BulkAction::Rename {
            self.open_bulk_rename(request);
            return;
        }
        let Some(source) = self.model.source() else {
            return;
        };
        let entries = selection_entries(&request.keys, source.full_entry_set());
        if !matches!(
            request.action,
            BulkAction::Open | BulkAction::Move | BulkAction::Copy | BulkAction::Delete
        ) {
            let keys = export_keys(request.action, &entries);
            if keys.is_empty() {
                self.model.warning("No compatible tags in this selection");
                return;
            }
            let action = match request.action {
                BulkAction::Bitmaps => BrowserAction::ExtractBitmapFolder(keys),
                BulkAction::Sounds => BrowserAction::ExtractSound {
                    keys,
                    all_languages: false,
                },
                BulkAction::Shaders => BrowserAction::ExtractMaterialShaderSourceFolder(keys),
                BulkAction::Includes => BrowserAction::ExtractHlslIncludeFolder(keys),
                BulkAction::Raw => BrowserAction::ExtractContainerFolderTags {
                    label: "Selected Tags".into(),
                    keys,
                },
                _ => BrowserAction::DumpLoadedFolderJson(keys),
            };
            self.handle_browser_action(action, ctx.clone());
            return;
        }
        if request.action == BulkAction::Open {
            let new_tags = request
                .keys
                .iter()
                .filter(|key| {
                    !is_folder_pane_key(key) && !self.model.kits[kit_index].open_tabs.contains(key)
                })
                .count();
            let new_folders = request
                .keys
                .iter()
                .filter_map(|key| key.strip_prefix(FOLDER_PANE_PREFIX))
                .filter(|path| {
                    !self.views[request.stamp.kit]
                        .browser
                        .folder_browsers
                        .values()
                        .any(|pane| {
                            tag_path::relative_tag_path(&pane.rel_path).eq_ignore_ascii_case(path)
                        })
                })
                .count();
            if !confirmed && new_tags + new_folders >= 10 {
                self.dialogs.open(BulkPrompt {
                    message: format!("Open {new_tags} tag tabs and {new_folders} folder tabs?"),
                    request,
                    saves_first: false,
                });
                return;
            }
            for key in &request.keys {
                if let Some(path) = key.strip_prefix(FOLDER_PANE_PREFIX) {
                    let path = tag_path::to_relative(path);
                    let label = super::actions::folder_pane_label(&path);
                    if request.keys.len() == 1 {
                        let kit = self.model.active_kit_id();
                        if let Some(pane) = self.views[kit]
                            .browser
                            .folder_browsers
                            .get_mut(&request.pane)
                        {
                            crate::app::shell::frame::pane_header::navigate_folder_browser(pane, path, label);
                        }
                    } else {
                        self.handle_browser_action(
                            BrowserAction::OpenFolderBrowser {
                                rel_path: path,
                                label,
                                open_in_new_tab: false,
                            },
                            ctx.clone(),
                        );
                    }
                } else {
                    self.select_entry(key.clone(), &ctx.clone());
                }
            }
            return;
        }
        if self.model.editing_kit_is_read_only(kit_index) {
            self.model.warning("This editing kit is read-only");
            return;
        }
        let Some(root) = source.source.loose_root() else {
            self.model.error("This selection cannot be changed as loose files");
            return;
        };
        let root = root.to_path_buf();
        let (kept, covered) = without_covered(&request.keys, source.full_entry_set(), request.action);
        // The save prompt keeps the whole selection, so the items inside a
        // selected folder are found, and said, again when it comes back.
        let selected = request.keys.clone();
        let mut request = request;
        request.keys = kept;
        let mut paths = Vec::new();
        for key in &request.keys {
            let path = if let Some(path) = key.strip_prefix(FOLDER_PANE_PREFIX) {
                root.join(tag_path::to_relative(path))
            } else {
                let Some(entry) = source.entry_for_key(key) else {
                    self.model.warning("A selected tag no longer exists");
                    return;
                };
                let TagEntryLocation::LooseFile(path) = &entry.location else {
                    self.model.warning("Every selected item must support this action");
                    return;
                };
                path.clone()
            };
            if !path.starts_with(&root) || path == root || !path.exists() {
                self.model.error("A selected path is invalid or missing");
                return;
            }
            paths.push((key.clone(), path));
        }
        let dirty = self.model.kits[kit_index]
            .parsed_tags
            .values()
            .any(|doc| doc.dirty.is_set());
        if dirty && !confirmed {
            request.keys = selected;
            self.dialogs.open(BulkPrompt {
                message: "Save all unsaved tags in this workspace and continue?".into(),
                request,
                saves_first: true,
            });
            return;
        }
        if dirty {
            let keys: Vec<_> = self.model.kits[kit_index]
                .parsed_tags
                .iter()
                .filter(|(_, doc)| doc.dirty.is_set())
                .map(|(key, _)| key.clone())
                .collect();
            for key in keys {
                if let Err(error) = self.save_tag_by_key(&key) {
                    self.model.error(error);
                    return;
                }
            }
        }
        let destination = if request.action == BulkAction::Delete {
            None
        } else {
            let start = paths[0].1.parent().unwrap_or(&root);
            let chosen = request.destination.clone().or_else(|| {
                rfd::FileDialog::new()
                    .set_title(if request.action == BulkAction::Move {
                        "Move Selected Items To"
                    } else {
                        "Copy Selected Items To"
                    })
                    .set_directory(start)
                    .pick_folder()
            });
            let Some(parent) = chosen else {
                return;
            };
            let resolved = match recovery::resolved_path(&parent) {
                Ok(path) => path,
                Err(error) => {
                    self.model.error(error);
                    return;
                }
            };
            if !resolved
                .starts_with(recovery::resolved_path(&root).unwrap_or_else(|_| root.clone()))
            {
                let sources: Vec<PathBuf> = paths.iter().map(|(_, path)| path.clone()).collect();
                self.picked_outside_kit(&parent, &sources, request.action == BulkAction::Copy);
                return;
            }
            Some(parent)
        };
        let source = self.model.source().unwrap();
        let previous = KnownEntries {
            entries: source.shared_full_entry_set(),
            complete: source.complete_scan,
        };
        let index = source.reverse_dependencies.clone();
        let names = self.model.names().clone();
        let game = source.game;
        let tags = source.tags.clone();
        let context = self.new_merge_context();
        let reviewed = match (&request.action, &destination) {
            (BulkAction::Delete, _) => Some(review::ItemsAction::Delete),
            (BulkAction::Move, Some(folder)) => Some(review::ItemsAction::Move {
                destination: crate::app::ui_kit::review_rows::folder_display(folder, &root),
            }),
            _ => None,
        };
        if let Some(action) = reviewed {
            // Open the review at once with what is selected; the check fills
            // in the rest.
            let roots: Vec<_> = paths.iter().map(|(_, path)| path.clone()).collect();
            if let Some(merge) = &mut self.tag_ops.folder_merge {
                merge.items_preview = Some(review::ItemsPreview {
                    action,
                    selected: selection_rows(&root, &roots, &previous.entries),
                    game,
                    covered: covered.clone(),
                });
            }
        }
        let stamp = request.stamp;
        let copying = request.action == BulkAction::Copy;
        let tx = self.tx.clone();
        // A delete first only checks what it would remove, so it is shown as
        // the question it leads to rather than as a delete in progress.
        // A new file operation: the last import can no longer be undone.
        self.forget_import_undo();
        self.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind: match request.action {
                BulkAction::Delete => crate::app::shell::LockKind::DeleteReview,
                _ => crate::app::shell::LockKind::Folder,
            },
            label: match request.action {
                BulkAction::Delete => review::DELETE_REVIEW_TITLE.into(),
                BulkAction::Move => "Moving Items".into(),
                _ => "Copying Items".into(),
            },
            phase: if request.action == BulkAction::Copy {
                "Preparing"
            } else {
                "Checking references"
            }
            .into(),
            progress: None,
        });
        self.spawn_job(
            move || WorkerMessage::BrowserBulkFinished {
                stamp,
                result: run_files(
                    BulkJob { root: &root, names: &names, game, tags: &tags, context: &context, tx: &tx },
                    &paths,
                    destination.as_deref(),
                    request,
                    previous,
                    // Copied here, on the worker, the first time it changes.
                    index.map(std::sync::Arc::unwrap_or_clone),
                    covered.filter(|_| copying),
                )
                .map(Box::new),
            },
            move |_| WorkerMessage::BrowserBulkFinished {
                stamp,
                result: Err("Selection operation worker crashed".into()),
            },
        );
    }
    pub(in crate::app) fn handle_browser_bulk_finished(
        &mut self,
        stamp: KitStamp,
        result: Result<BulkOutcome, String>,
        ctx: &egui::Context,
    ) {
        let Some(index) = self.model.resolve_stamp(stamp) else {
            // The kit was closed or reloaded while the job ran. The work on disk
            // is done (or failed), and the user still needs to hear which: the
            // folder refactor handler reports both for a stale stamp. A kit that
            // is still there still shows what was made from the deleted tags, and
            // its folder watch passes over files a job already accounted for.
            let done = result.map(|mut outcome| {
                outcome.done.changes.extend(outcome.changes);
                outcome.done
            });
            self.handle_folder_refactor_finished(stamp, done, ctx);
            return;
        };
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => return self.handle_folder_refactor_finished(stamp, Err(error), ctx),
        };
        self.model.kits[index].keywords.forget_tags(outcome.deleted.iter().map(String::as_str));
        for key in &outcome.deleted {
            self.forget_campaign_overlay(index, key);
            let mut both = self.kit_and_view(index);
            both.close_tag_pane(key);
            both.drop_document(key);
        }
        // Deleted folders' own keywords go with them.
        if let Some(root) = self.model.loaded_tags_root_for(index) {
            for folder in &outcome.deleted_folders {
                self.model.kits[index].keywords.forget_folder(
                    &crate::core::tag_key::folder_entry_key(&root, &tag_path::relative_tag_path(folder)),
                );
            }
        }
        self.model.kits[index].keywords.save_if_dirty();
        let kit = stamp.kit;
        let close_folders: Vec<_> = self.views[kit]
            .browser
            .folder_browsers
            .iter()
            .filter(|(_, pane)| {
                outcome
                    .deleted_folders
                    .iter()
                    .any(|folder| pane.rel_path.starts_with(folder))
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in close_folders {
            self.kit_and_view(index).close_tag_pane(&key);
        }
        let rename_map = outcome.renamed.then(|| {
            let mut map = outcome.done.old_to_new_keys.clone();
            for (from, to) in &outcome.done.moved_folders {
                map.insert(folder_pane_key(from), folder_pane_key(to));
            }
            map
        });
        // A set: the selection is filtered against it key by key.
        let completed: HashSet<String> = outcome.completed.into_iter().collect();
        let pane = outcome.pane;
        self.handle_folder_refactor_finished(stamp, Ok(outcome.done), ctx);
        if let Some(note) = outcome.note {
            self.model.info(format!("{} {note}", self.model.status));
        }
        self.refresh_favorite_entries_for(index);
        for key in &outcome.deleted {
            self.model.kits[index].forget_tag_row(key);
        }
        self.queue_changes(kit, outcome.changes);
        if let Some(pane) = self.views[kit].browser.folder_browsers.get_mut(&pane) {
            if let Some(map) = rename_map {
                let remap = |key: String| map.get(&key).cloned().unwrap_or(key);
                pane.selection.keys = std::mem::take(&mut pane.selection.keys)
                    .into_iter()
                    .map(remap)
                    .collect();
                pane.selection.anchor = pane.selection.anchor.take().map(remap);
                pane.selection.focus = pane.selection.focus.take().map(remap);
                pane.selected_tag = pane.selected_tag.take().map(remap);
                for (key, _) in Arc::make_mut(&mut pane.selection.rows) {
                    if let Some(new) = map.get(key) {
                        *key = new.clone();
                    }
                }
            }
            pane.selection.keys.retain(|key| !completed.contains(key));
            if pane
                .selected_tag
                .as_ref()
                .is_some_and(|key| completed.contains(key))
            {
                pane.selected_tag = None;
            }
        }
    }
}

fn resolved_item(path: &Path) -> Result<PathBuf, String> {
    if path.try_exists().map_err(|e| e.to_string())? {
        path.canonicalize().map_err(|e| e.to_string())
    } else {
        recovery::resolved_path(path)
    }
}

/// The kit's tags as the browser knows them when a job starts.
struct KnownEntries {
    /// Shared with the source, not copied.
    entries: Arc<Vec<TagEntry>>,
    /// A full scan installed them. Before one, `full_entry_set` falls back to
    /// the tags of the folders that are open, which is not the kit.
    complete: bool,
}

/// What every step of one bulk delete, move or copy works in: the kit's
/// tags folder, its names, game and tags, the job's merge context (control,
/// data folder) and where it reports.
#[derive(Clone, Copy)]
struct BulkJob<'a> {
    root: &'a Path,
    names: &'a TagNameIndex,
    game: Option<GameId>,
    tags: &'a TagKit,
    context: &'a folder_merge_ops::MergeContext,
    tx: &'a Sender<WorkerMessage>,
}

fn run_files(
    job: BulkJob,
    paths: &[(String, PathBuf)],
    destination: Option<&Path>,
    request: BulkRequest,
    known: KnownEntries,
    mut index: Option<TagDependencies>,
    note: Option<String>,
) -> Result<BulkOutcome, String> {
    let BulkJob { root, names, game, context, tx, .. } = job;
    let KnownEntries { entries: mut previous, complete } = known;
    let moving = request.action == BulkAction::Move;
    let mut roots = Vec::new();
    let mut names_seen = HashSet::new();
    let mut reserved = HashSet::new();
    let naming = crate::core::group_folders::TagNaming::of(game);
    // Resolved once: it is a file-system call, and the same for every item.
    let resolved_root = recovery::resolved_path(root)?;
    for (_, path) in paths {
        let resolved = resolved_item(path)?;
        if !resolved.starts_with(&resolved_root) {
            return Err("Selected links cannot escape the tags folder".into());
        }
        if request.action != BulkAction::Delete
            && !names_seen.insert(
                path.file_name()
                    .ok_or("Invalid name")?
                    .to_string_lossy()
                    .to_ascii_lowercase(),
            )
        {
            return Err("Two incoming items have the same destination name. Rename or deselect one before moving/copying; no files changed.".into());
        }
        if let Some(parent) = &destination {
            let mut target = parent.join(path.file_name().unwrap());
            let resolved_target = resolved_item(&target)?;
            if resolved_target == resolved {
                if moving {
                    continue;
                }
                target = disk::unused_name(&target, path.is_dir(), naming, &reserved)?;
            } else if resolved_target.starts_with(&resolved) {
                return Err("Cannot move/copy a folder into itself".into());
            }
            reserved.insert(target.to_string_lossy().to_ascii_lowercase());
            roots.push((path.clone(), target));
        }
    }
    let folder_roots: Vec<_> = paths
        .iter()
        .filter(|(_, path)| path.is_dir())
        .map(|(_, path)| path.clone())
        .collect();
    // The tags the delete actually removed, not the selection resolved
    // against the UI's snapshot: a review rebuilt because files changed
    // re-reads the kit, and a tag that appeared in a selected folder
    // meanwhile is removed too, so it must be cleaned up after too.
    let mut deleted = Vec::new();
    let mut changes = Vec::new();
    let done = if request.action == BulkAction::Delete {
        let (done, removed, reported) = delete_files(job, paths, previous, index)?;
        deleted = removed;
        changes = reported;
        done
    } else if roots.is_empty() {
        return Err("All selected items are already at the destination; no files changed".into());
    // The quick copy installs what it was given, plus the copies, as the kit's
    // whole catalogue (and may save it as the index snapshot the next launch
    // trusts), so it needs the whole catalogue: before the first full scan the
    // reviewed copy, which reads the kit itself, does the job.
    } else if let Some(done) = (request.action == BulkAction::Copy && complete)
        .then(|| {
            // What the quick copy leaves in the snapshot goes back, for the
            // reviewed copy below.
            let mut snapshot = crate::app::tag_ops::refactor::RefactorSnapshot {
                root,
                names,
                game,
                all_entries: std::mem::take(&mut previous),
                reverse_dependencies: index.take(),
            };
            let result = crate::app::tag_ops::refactor::copy_items_to_free_targets_in(
                &mut snapshot,
                &roots,
                context,
                "Copying Items",
                tx,
            );
            previous = snapshot.all_entries;
            index = snapshot.reverse_dependencies;
            result
        })
        .transpose()?
        .flatten()
    {
        done
    } else {
        folder_merge_ops::run_many_in(
            crate::app::tag_ops::refactor::RefactorSnapshot {
                root,
                names,
                game,
                all_entries: previous,
                reverse_dependencies: index,
            },
            &roots.clone(),
            moving,
            crate::app::tag_ops::refactor::FolderJobProgress {
                tx,
                kind: crate::app::shell::LockKind::Folder,
                label: if moving { "Moving Items" } else { "Copying Items" },
            },
            context,
            true,
        )?
    };
    let completed = if request.action == BulkAction::Copy {
        Vec::new()
    } else {
        paths
            .iter()
            .filter(|(_, path)| !path.exists())
            .map(|(key, _)| key.clone())
            .collect()
    };

    Ok(BulkOutcome {
        done,
        pane: request.pane,
        renamed: false,
        note,
        completed,
        deleted,
        changes,
        deleted_folders: if request.action == BulkAction::Delete {
            folder_roots
                .iter()
                .map(|path| path.strip_prefix(root).unwrap().to_owned())
                .collect()
        } else {
            Vec::new()
        },
    })
}

/// Loose tags by file path, for looking many up at once.
fn entries_by_path(entries: &[TagEntry]) -> HashMap<&Path, &TagEntry> {
    entries
        .iter()
        .filter_map(|entry| match &entry.location {
            TagEntryLocation::LooseFile(path) => Some((path.as_path(), entry)),
            _ => None,
        })
        .collect()
}

/// `keys` without the items inside a selected folder, which go with it,
/// and what to tell the user about them.
pub(in crate::app) fn without_covered(
    keys: &[String],
    entries: &[TagEntry],
    action: BulkAction,
) -> (Vec<String>, Option<String>) {
    // Each selected folder lowercased to match, and as it is spelled.
    let folders: Vec<(String, String)> = keys
        .iter()
        .filter_map(|key| key.strip_prefix(FOLDER_PANE_PREFIX))
        .map(|path| {
            let path = path.replace('/', "\\");
            (path.to_ascii_lowercase(), path)
        })
        .collect();
    if folders.is_empty() {
        return (keys.to_vec(), None);
    }
    let selected: std::collections::HashSet<&str> = keys.iter().map(String::as_str).collect();
    let paths: std::collections::HashMap<&str, &str> = entries
        .iter()
        .filter(|entry| selected.contains(entry.key.as_str()))
        .map(|entry| (entry.key.as_str(), entry.display_path.as_str()))
        .collect();
    let path_of = |key: &str| match key.strip_prefix(FOLDER_PANE_PREFIX) {
        Some(path) => Some(path.replace('/', "\\")),
        None => paths.get(key).map(|path| path.replace('/', "\\")),
    };
    let holder = |path: &str| {
        let lower = path.to_ascii_lowercase();
        folders
            .iter()
            .filter(|(folder, _)| lower != *folder && tag_path::is_within(&lower, folder))
            .min_by_key(|(folder, _)| folder.len())
            .map(|(_, spelled)| spelled.clone())
    };
    let mut kept = Vec::new();
    let mut covered = Vec::new();
    for key in keys {
        match path_of(key).and_then(|path| holder(&path).map(|folder| (path, folder))) {
            Some(found) => covered.push(found),
            None => kept.push(key.clone()),
        }
    }
    let verb = match action {
        BulkAction::Delete => "is deleted",
        BulkAction::Copy => "is copied",
        _ => "moves",
    };
    let note = match covered.as_slice() {
        [] => None,
        [(path, folder)] => Some(format!(
            "\u{201c}{}\u{201d} {verb} with its folder \u{201c}{}\u{201d}, which is also selected.",
            tag_path::name(path),
            tag_path::name(folder),
        )),
        many => Some(format!(
            "{} selected items are inside selected folders, and go with them.",
            many.len()
        )),
    };
    (kept, note)
}

/// The selected items of a bulk delete or move as review rows: folders with a folder
/// icon, tags with their group's icon, other files with the generic icon.
pub(in crate::app) fn selection_rows(
    root: &Path,
    roots: &[PathBuf],
    entries: &[TagEntry],
) -> Vec<(String, crate::app::ui_kit::review_rows::RowIcon)> {
    use crate::app::ui_kit::review_rows::RowIcon;
    let relative =
        |path: &Path| tag_path::relative_tag_path(path.strip_prefix(root).unwrap_or(path));
    let by_path = entries_by_path(entries);
    let mut selected: Vec<_> = roots
        .iter()
        .map(|path| match by_path.get(path.as_path()) {
            _ if path.is_dir() => (relative(path), RowIcon::Folder),
            Some(entry) => (
                entry.display_path.clone(),
                RowIcon::Tag(Some(entry.group_tag)),
            ),
            None => (relative(path), RowIcon::Tag(None)),
        })
        .collect();
    selected.sort_by_cached_key(|(path, _)| crate::core::source::natural_key(path));
    selected
}

/// The bulk delete review: each selected item with its icon, what the
/// selection holds, and every tag outside it that references a deleted tag.
fn delete_review(
    job: BulkJob,
    roots: &[PathBuf],
    snapshot: &std::collections::BTreeMap<PathBuf, disk::Fingerprint>,
    entries: &[TagEntry],
    deleting: &HashSet<String>,
    index: &TagDependencies,
    cancelled: &dyn Fn() -> bool,
) -> review::ReviewKind {
    let BulkJob { root, names, game, context, .. } = job;
    let data = context.data.as_deref();
    let by_path = entries_by_path(entries);
    let entry_at = |path: &Path| by_path.get(path).copied();
    let selected = selection_rows(root, roots, entries);
    let mut referrer_keys: HashSet<&str> = HashSet::new();
    let (mut tags, mut files) = (0, 0);
    for (path, info) in snapshot {
        if info.directory {
            continue;
        }
        let Some(entry) = entry_at(path) else {
            files += 1;
            continue;
        };
        tags += 1;
        let target = dependency_entry_reference_path(entry, names);
        referrer_keys.extend(
            index
                .dependents_for(entry.group_tag, &target)
                .iter()
                .filter(|&key| !deleting.contains(key)),
        );
    }
    let mut referrers: Vec<_> = entries
        .iter()
        .filter(|entry| referrer_keys.contains(entry.key.as_str()))
        .map(|entry| (entry.display_path.clone(), entry.group_tag))
        .collect();
    referrers.sort_by_cached_key(|(path, _)| crate::core::source::natural_key(path));
    let changes = crate::core::script_paths::ScriptChanges::deleting(
        entries
            .iter()
            .filter(|entry| deleting.contains(&entry.key))
            .map(|entry| entry.display_path.as_str()),
    );
    let scripts = crate::app::tag_ops::script_fixes::check_rows(root, data, game, entries, &changes, cancelled);
    review::ReviewKind::Delete {
        selected,
        referrers,
        scripts,
        game,
        tags,
        files,
        folders: snapshot.values().filter(|info| info.directory).count(),
    }
}

/// Review and delete the items at `paths`. Returns the kit without them, the
/// keys of the tags that went, and what their files' going means to whoever
/// made something from them.
fn delete_files(
    job: BulkJob,
    paths: &[(String, PathBuf)],
    mut previous: Arc<Vec<TagEntry>>,
    index: Option<TagDependencies>,
) -> Result<(FolderRefactorFinished, Vec<String>, Vec<ChangedTag>), String> {
    let BulkJob { root, names, game, tags: kit_tags, context, tx } = job;
    use crate::app::tag_ops::refactor;
    let source = TagSource::LooseFolder {
        root: root.to_owned(),
        game,
        definitions_root: locate_definitions_root(),
    };
    let cancelled = || context.control.cancelled();
    let roots: Vec<_> = paths.iter().map(|(_, path)| path.clone()).collect();
    let mut previous_index = index;
    // Reviews rebuilt in a row because files changed meanwhile, and why the
    // last one was.
    let mut rebuilds = 0;
    let mut rebuilt: Option<String> = None;
    loop {
        let (entries, mut index, mut changes) = refactor::prepare_refactor_index(
            &source,
            names,
            &previous,
            previous_index.take(),
            refactor::FolderJobProgress {
                tx,
                kind: crate::app::shell::LockKind::DeleteReview,
                label: review::DELETE_REVIEW_TITLE,
            },
            &cancelled,
        )?;
        if entries.iter().any(|entry| !index.contains_tag(&entry.key)) {
            return Err(
                "Cannot verify all reference records; rebuild the reference index before deleting"
                    .into(),
            );
        }
        let snapshot = disk::snapshot(&roots, &cancelled)?;
        let metadata = entries
            .iter()
            .filter_map(|entry| {
                if let TagEntryLocation::LooseFile(path) = &entry.location {
                    Some(disk::metadata_fingerprint(path).map(|info| (path.clone(), info)))
                } else {
                    None
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let deleting: HashSet<_> = entries
            .iter()
            .filter(|entry| {
                matches!(&entry.location, TagEntryLocation::LooseFile(path) if snapshot.contains_key(path))
            })
            .map(|entry| entry.key.clone())
            .collect();
        let review = delete_review(job, &roots, &snapshot, &entries, &deleting, &index, &cancelled);
        let (tags, other_files) = match &review {
            review::ReviewKind::Delete { tags, files, .. } => (*tags, *files),
            _ => (0, 0),
        };
        review::ask_again(tx, &context.control, review, rebuilt.take())?;
        let current_entries =
            scan_folder_subtree_entries(root, Path::new(""), names).map_err(|e| e.to_string())?;
        let shown = |path: &Path| {
            path.strip_prefix(root)
                .map(tag_path::relative_tag_path)
                .unwrap_or_else(|_| path.display().to_string())
        };
        let mut reasons = Vec::new();
        // Compared as files: letter case and separators aside.
        let now: HashSet<_> = current_entries
            .iter()
            .map(|entry| crate::core::tag_key::key_identity(&entry.key))
            .collect();
        let before: HashSet<_> = entries
            .iter()
            .map(|entry| crate::core::tag_key::key_identity(&entry.key))
            .collect();
        if now != before {
            let new: Vec<_> = now.difference(&before).collect();
            let gone: Vec<_> = before.difference(&now).collect();
            let example = new
                .first()
                .or(gone.first())
                .map(|key| key.strip_prefix("file:").unwrap_or(key))
                .map(|path| shown(Path::new(path)))
                .unwrap_or_default();
            reasons.push(format!(
                "the kit's tags changed ({} new, {} gone, such as {example})",
                new.len(),
                gone.len()
            ));
        }
        let mut edited = Vec::new();
        for (path, info) in metadata {
            if cancelled() {
                return Err("Folder operation cancelled; no files changed".into());
            }
            if !disk::metadata_fingerprint(&path).is_ok_and(|current| current == info) {
                index.clear_tag(&crate::core::source::file_entry_key(&path));
                edited.push(path);
            }
        }
        if let Some(first) = edited.first() {
            reasons.push(format!(
                "{} tag(s) were edited, such as {}",
                edited.len(),
                shown(first)
            ));
        }
        if snapshot != disk::snapshot(&roots, &cancelled)? {
            reasons.push("the selected items changed".to_owned());
        }
        if !reasons.is_empty() {
            let reason = reasons.join("; ");
            rebuilds += 1;
            if rebuilds >= 3 {
                return Err(format!(
                    "Files kept changing while the review was open ({reason}). Nothing was deleted; try again, or reload the kit if it repeats."
                ));
            }
            let _ = tx.send(WorkerMessage::TerminalLine(format!(
                "Rebuilding the review: {reason}"
            )));
            rebuilt = Some(format!(
                "Files changed while this was open, so it was checked again: {reason}."
            ));
            previous_index = Some(index);
            // From what is on disk now, so a stale remembered tag can't make
            // every rebuild disagree again.
            previous = current_entries.into();
            continue;
        }
        context.control.begin_apply()?;
        let (base, origin) = context.recovery.as_ref().map_err(Clone::clone)?;
        recovery::prepare_custom_location(&crate::core::storage::data_path("deleted-tags"), base)?;
        let relative = roots
            .iter()
            .map(|path| path.strip_prefix(root).map(Path::to_path_buf))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let files = recovery::prepare_batch_paths(
            base,
            origin,
            &relative,
            "delete selected items",
            recovery::now_secs(),
        )?;
        for (path, info) in &snapshot {
            if info.directory {
                std::fs::create_dir_all(
                    files.join(path.strip_prefix(root).map_err(|e| e.to_string())?),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        let _ = tx.send(WorkerMessage::FolderRefactorProgress(
            crate::app::shell::FolderRefactorProgress {
                kind: crate::app::shell::LockKind::Folder,
                label: "Deleting Items".into(),
                phase: "Preserving and deleting files (Cancel unavailable)".into(),
                progress: None,
            },
        ));
        let mut transaction = disk::Transaction::for_kit(root)?;
        let result = (|| {
            transaction.delete_items(&roots, |path| {
                let target = files.join(path.strip_prefix(root).map_err(|e| e.to_string())?);
                std::fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
                disk::copy_backup(path, &target)
            })?;
            crate::core::source::build_folder_directory_tree(root).map_err(|e| e.to_string())
        })();
        let tree = match result {
            Ok(tree) => tree,
            Err(error) => return Err(transaction.rollback(&error)),
        };
        transaction.commit();
        // Asked of every file, not of the entries: whether one is a tag the
        // kit knows by another spelling is the kit's to say.
        let gone: Vec<PathBuf> = snapshot
            .iter()
            .filter(|(_, info)| !info.directory)
            .map(|(path, _)| path.clone())
            .collect();
        let reported = written_changes(kit_tags, &gone, ChangeCause::Delete);
        for key in &deleting {
            index.clear_tag(key);
            changes.removed.push(key.clone());
        }
        let all_entries = entries
            .into_iter()
            .filter(|entry| !deleting.contains(&entry.key))
            .collect::<Vec<_>>();
        refactor::persist_refactor_indexes(root, game, &all_entries, Some(&index), &changes, tx);
        let mut removed: Vec<String> = deleting.into_iter().collect();
        removed.sort();
        return Ok((
            FolderRefactorFinished {
                status: format!("Deleted {tags} tags and {other_files} other files"),
                lines: vec![format!("Deleted items preserved at {}", files.display())],
                tree,
                all_entries,
                reverse_dependencies: Some(index),
                old_to_new_keys: HashMap::new(),
                changes: Vec::new(),
                moved: false,
                moved_folder: None,
                moved_folders: Vec::new(),
            },
            removed,
            reported,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::*;
    fn context(kit: &LooseKit) -> folder_merge_ops::MergeContext {
        folder_merge_ops::MergeContext {
            recovery: Ok((
                kit.base.join("recovery"),
                recovery::RecoveryOrigin {
                    source: recovery::RecoverySource::TagsFolder,
                    tags_root: kit.root.clone(),
                    game: Some(kit.game_id()),
                    kit_id: None,
                    kit_name: None,
                },
            )),
            control: Arc::new(review::MergeControl::default()),
            data: None,
        }
    }
    fn run(
        kit: &LooseKit,
        paths: &[(String, PathBuf)],
        action: BulkAction,
        answer: bool,
    ) -> Result<BulkOutcome, String> {
        run_to(kit, paths, action, answer, &kit.path("dest"))
    }
    impl KnownEntries {
        fn scanned(entries: Vec<TagEntry>) -> Self {
            Self { entries: entries.into(), complete: true }
        }
    }

    fn run_to(
        kit: &LooseKit,
        paths: &[(String, PathBuf)],
        action: BulkAction,
        answer: bool,
        destination: &Path,
    ) -> Result<BulkOutcome, String> {
        run_to_knowing(kit, paths, action, answer, destination, KnownEntries::scanned(kit.entries()))
    }

    fn run_to_knowing(
        kit: &LooseKit,
        paths: &[(String, PathBuf)],
        action: BulkAction,
        answer: bool,
        destination: &Path,
        known: KnownEntries,
    ) -> Result<BulkOutcome, String> {
        let destination = (action != BulkAction::Delete).then_some(destination);
        let (result, ()) = run_with(kit, paths, action, destination, known, move |rx| {
            reviews(&rx, |kind| {
                let choice = matches!(kind, review::ReviewKind::Conflict { .. })
                    .then_some(disk::Choice::KeepBoth);
                answer.then_some(review::MergeAnswer { choice, apply_remaining: true })
            });
        });
        result
    }

    /// Run a bulk `action` of `paths` in `kit` to `destination` (none for a
    /// Delete), knowing `known`, as the worker would: every message it sends
    /// goes to `respond` on a thread of its own, which answers any review.
    /// Returns the run's result and what `respond` returned.
    fn run_with<T: Send + 'static>(
        kit: &LooseKit,
        paths: &[(String, PathBuf)],
        action: BulkAction,
        destination: Option<&Path>,
        known: KnownEntries,
        respond: impl FnOnce(mpsc::Receiver<WorkerMessage>) -> T + Send + 'static,
    ) -> (Result<BulkOutcome, String>, T) {
        let (tx, rx) = mpsc::channel();
        let responder = std::thread::spawn(move || respond(rx));
        let request = BulkRequest {
            destination: None,
            stamp: KitStamp { kit: KitId(0), generation: 0 },
            pane: "test".into(),
            keys: paths.iter().map(|(key, _)| key.clone()).collect(),
            action,
        };
        let result = run_files(
            BulkJob { root: &kit.root, names: &kit.names(), game: Some(kit.game_id()), tags: &kit.source().tags, context: &context(kit), tx: &tx },
            paths,
            destination,
            request,
            known,
            Some(kit.index()),
            None,
        );
        drop(tx);
        (result, responder.join().unwrap())
    }

    /// Answer each review `rx` brings with what `answer` makes of its kind,
    /// until the run hangs up; other messages are dropped.
    fn reviews(
        rx: &mpsc::Receiver<WorkerMessage>,
        mut answer: impl FnMut(&review::ReviewKind) -> Option<review::MergeAnswer>,
    ) {
        while let Ok(message) = rx.recv() {
            if let WorkerMessage::FolderMergeReview(request) = message {
                let _ = request.answer.send(answer(&request.kind));
            }
        }
    }
    fn mixed_kit() -> LooseKit {
        let kit = LooseKit::new("bulk-mixed-files", "halo3_mcc");
        let group = group_tag(kit.game, "render_model");
        kit.write_mcc("from/a", "render_model", |_| {});
        kit.write_mcc("from/group/b", "render_model", |_| {});
        kit.write_mcc("outside/uses_a", "model", |tag| {
            set_reference(tag, "render model", group, "from\\a")
        });
        kit.write_mcc("outside/uses_b", "model", |tag| {
            set_reference(tag, "render model", group, "from\\group\\b")
        });
        std::fs::create_dir_all(kit.path("dest")).unwrap();
        std::fs::create_dir_all(kit.path("from/group/empty")).unwrap();
        std::fs::write(kit.path("from/group/note.txt"), b"note").unwrap();
        kit
    }
    #[test]
    fn a_mixed_batch_moves_once_and_rewrites_cross_selection_references() {
        let kit = mixed_kit();
        let paths = vec![
            (
                kit.key("from/a.render_model"),
                kit.path("from/a.render_model"),
            ),
            (
                folder_pane_key(Path::new("from/group")),
                kit.path("from/group"),
            ),
        ];
        let outcome = run(&kit, &paths, BulkAction::Move, true).unwrap();
        assert_eq!(outcome.completed.len(), 2);
        assert_eq!(
            outcome.done.moved_folders,
            vec![(PathBuf::from("from/group"), PathBuf::from("dest/group"))]
        );
        assert!(kit.path("dest/a.render_model").exists());
        assert!(kit.path("dest/group/b.render_model").exists());
        assert!(kit.path("dest/group/empty").is_dir());
        assert_eq!(
            std::fs::read(kit.path("dest/group/note.txt")).unwrap(),
            b"note"
        );
        assert_eq!(
            reference_of(
                &TagFile::read(kit.path("outside/uses_a.model")).unwrap(),
                "render model"
            )
            .as_deref(),
            Some("dest\\a")
        );
        assert_eq!(
            reference_of(
                &TagFile::read(kit.path("outside/uses_b.model")).unwrap(),
                "render model"
            )
            .as_deref(),
            Some("dest\\group\\b")
        );
    }
    #[test]
    fn copying_keeps_originals_and_external_references_unchanged() {
        let kit = mixed_kit();
        let outcome = run(
            &kit,
            &[(
                    kit.key("from/a.render_model"),
                    kit.path("from/a.render_model"),
                ),
                (
                    folder_pane_key(Path::new("from/group")),
                    kit.path("from/group"),
                )],
            BulkAction::Copy,
            true,
        )
        .unwrap();
        assert!(outcome.completed.is_empty());
        assert!(kit.path("from/a.render_model").exists());
        assert!(kit.path("from/group/b.render_model").exists());
        assert_eq!(
            reference_of(
                &TagFile::read(kit.path("outside/uses_a.model")).unwrap(),
                "render model"
            )
            .as_deref(),
            Some("from\\a")
        );
    }
    /// A copy into free places reads only what it copies: no step checks the
    /// rest of the kit. Copies that name each other are repointed at each
    /// other; a reference to anything not copied still names the original.
    #[test]
    fn a_free_copy_repoints_only_its_own_tags_and_never_checks_the_kit() {
        let kit = mixed_kit();
        let paths = vec![
            (kit.key("outside/uses_a.model"), kit.path("outside/uses_a.model")),
            (kit.key("outside/uses_b.model"), kit.path("outside/uses_b.model")),
            (kit.key("from/a.render_model"), kit.path("from/a.render_model")),
        ];
        let known = KnownEntries::scanned(kit.entries());
        let (outcome, phases) = run_with(&kit, &paths, BulkAction::Copy, Some(&kit.path("dest")), known, |rx| {
            let mut phases = Vec::new();
            while let Ok(message) = rx.recv() {
                match message {
                    WorkerMessage::FolderRefactorProgress(progress) => phases.push(progress.phase),
                    // Any question would mean the reviewed copy ran.
                    WorkerMessage::FolderMergeReview(request) => {
                        phases.push("review".into());
                        let _ = request.answer.send(None);
                    }
                    _ => {}
                }
            }
            phases
        });
        let outcome = outcome.unwrap();
        assert!(
            !phases.iter().any(|phase| phase == "review" || phase.contains("index") || phase.contains("Verifying")),
            "{phases:?}"
        );
        let reference = |rel: &str| {
            reference_of(&TagFile::read(kit.path(rel)).unwrap(), "render model")
        };
        assert_eq!(reference("dest/uses_a.model").as_deref(), Some("dest\\a"));
        assert_eq!(reference("dest/uses_b.model").as_deref(), Some("from\\group\\b"));
        assert_eq!(reference("outside/uses_a.model").as_deref(), Some("from\\a"));
        assert!(kit.path("from/a.render_model").is_file());
        assert!(
            outcome.done.all_entries.iter().any(|entry| entry.display_path == "dest\\a.render_model"),
            "the browser learns of the copies"
        );
    }
    #[test]
    fn incoming_name_collisions_stop_without_touching_any_source() {
        let kit = mixed_kit();
        kit.write_mcc("other/a", "render_model", |_| {});
        let error = run(
            &kit,
            &[(
                    kit.key("from/a.render_model"),
                    kit.path("from/a.render_model"),
                ),
                (
                    kit.key("other/a.render_model"),
                    kit.path("other/a.render_model"),
                )],
            BulkAction::Move,
            true,
        )
        .err()
        .unwrap();
        assert!(error.contains("same destination name"));
        assert!(kit.path("from/a.render_model").exists());
        assert!(kit.path("other/a.render_model").exists());
        assert!(!kit.path("dest/a.render_model").exists());
    }
    /// The tags a delete reports are the ones it removed: a tag in a selected
    /// folder that the UI's snapshot had not listed yet is removed with the
    /// folder, so it must be reported (and cleaned up after) as well.
    #[test]
    fn a_delete_reports_every_tag_it_removed_not_the_snapshot_selection() {
        let kit = LooseKit::new("bulk-delete-unlisted", "halo3_mcc");
        kit.write_mcc("a/listed", "model", |_| {});
        let known = kit.entries();
        kit.write_mcc("a/unlisted", "model", |_| {});
        // Probe the keys while the files exist: the delete removes them.
        let listed = kit.key("a/listed.model");
        let unlisted = kit.key("a/unlisted.model");
        let paths = vec![(folder_pane_key(Path::new("a")), kit.path("a"))];
        let outcome = run_to_knowing(
            &kit,
            &paths,
            BulkAction::Delete,
            true,
            &kit.path("dest"),
            KnownEntries::scanned(known),
        )
        .unwrap();
        assert!(!kit.path("a/unlisted.model").exists(), "the folder delete removes the unlisted tag");
        assert!(outcome.deleted.contains(&listed), "{:?}", outcome.deleted);
        assert!(
            outcome.deleted.contains(&unlisted),
            "a removed tag the snapshot missed is reported: {:?}",
            outcome.deleted
        );
    }

    #[test]
    fn deleting_duplicate_leaf_names_and_empty_folders_uses_one_recoverable_tree() {
        let kit = LooseKit::new("bulk-delete-shared-names", "halo3_mcc");
        kit.write_mcc("a/shared", "model", |_| {});
        kit.write_mcc("b/shared", "model", |_| {});
        std::fs::create_dir_all(kit.path("empty/nested")).unwrap();
        let paths = vec![
            (kit.key("a/shared.model"), kit.path("a/shared.model")),
            (kit.key("b/shared.model"), kit.path("b/shared.model")),
            (folder_pane_key(Path::new("empty")), kit.path("empty")),
        ];
        let outcome = run(&kit, &paths, BulkAction::Delete, true).unwrap();
        assert_eq!(outcome.deleted.len(), 2);
        assert_eq!(outcome.completed.len(), 3);
        // Pages, previews and thumbnails made from the two tags are told.
        assert!(outcome.done.changes.is_empty(), "only the bulk handler reports deletes");
        assert_eq!(outcome.changes.len(), 2, "{:?}", outcome.changes);
        assert!(outcome.changes.iter().all(|changed| {
            changed.change.cause == ChangeCause::Delete && matches!(changed.change.to, blam_tags::TagVersion::Missing)
        }));
        let batches: Vec<_> = std::fs::read_dir(kit.base.join("recovery"))
            .unwrap()
            .map(|item| item.unwrap().path())
            .collect();
        assert_eq!(batches.len(), 1);
        assert!(batches[0].join("files/a/shared.model").exists());
        assert!(batches[0].join("files/b/shared.model").exists());
        assert!(batches[0].join("files/empty/nested").is_dir());
        assert!(!kit.path("a/shared.model").exists());
        assert!(!kit.path("empty").exists());
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(batches[0].join("recovery-info.json")).unwrap())
                .unwrap();
        assert_eq!(
            manifest["original_relative_paths"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }
    #[test]
    fn the_delete_review_lists_the_selection_and_every_tag_left_with_missing_references() {
        let kit = mixed_kit();
        let paths = vec![
            (
                kit.key("from/a.render_model"),
                kit.path("from/a.render_model"),
            ),
            (
                folder_pane_key(Path::new("from/group")),
                kit.path("from/group"),
            ),
        ];
        let known = KnownEntries::scanned(kit.entries());
        let (result, seen) = run_with(&kit, &paths, BulkAction::Delete, None, known, |rx| {
            let mut seen = None;
            reviews(&rx, |kind| {
                if let review::ReviewKind::Delete {
                    selected,
                    referrers,
                    tags,
                    files,
                    folders,
                    ..
                } = kind
                {
                    let selected: Vec<_> = selected
                        .iter()
                        .map(|(path, icon)| {
                            (
                                path.replace('\\', "/"),
                                matches!(
                                    icon,
                                    crate::app::ui_kit::review_rows::RowIcon::Folder
                                ),
                            )
                        })
                        .collect();
                    let referrers: Vec<_> = referrers
                        .iter()
                        .map(|(path, _)| path.replace('\\', "/"))
                        .collect();
                    seen = Some((selected, referrers, *tags, *files, *folders));
                }
                None
            });
            seen
        });
        assert!(result.is_err(), "cancelling the review deletes nothing");
        let (selected, referrers, tags, files, folders) = seen.expect("a delete review");
        assert_eq!(
            selected,
            vec![
                ("from/a.render_model".to_owned(), false),
                ("from/group".to_owned(), true)
            ]
        );
        assert_eq!(
            referrers,
            vec![
                "outside/uses_a.model".to_owned(),
                "outside/uses_b.model".to_owned()
            ]
        );
        assert_eq!((tags, files, folders), (2, 1, 2));
        assert!(kit.path("from/a.render_model").exists());
    }
    #[test]
    fn the_move_review_lists_the_selection_its_destination_and_every_reference_to_fix() {
        let kit = mixed_kit();
        let paths = vec![
            (
                kit.key("from/a.render_model"),
                kit.path("from/a.render_model"),
            ),
            (
                folder_pane_key(Path::new("from/group")),
                kit.path("from/group"),
            ),
        ];
        let known = KnownEntries::scanned(kit.entries());
        let (result, seen) = run_with(&kit, &paths, BulkAction::Move, Some(&kit.path("dest")), known, |rx| {
            let mut seen = None;
            reviews(&rx, |kind| {
                if let review::ReviewKind::Move {
                    selected,
                    referrers,
                    destination,
                    conflicts,
                    ..
                } = kind
                {
                    let selected: Vec<_> = selected
                        .iter()
                        .map(|(path, icon)| {
                            (
                                path.replace('\\', "/"),
                                matches!(
                                    icon,
                                    crate::app::ui_kit::review_rows::RowIcon::Folder
                                ),
                            )
                        })
                        .collect();
                    let referrers: Vec<_> = referrers
                        .iter()
                        .map(|(path, _)| path.replace('\\', "/"))
                        .collect();
                    seen = Some((selected, referrers, destination.clone(), *conflicts));
                }
                None
            });
            seen
        });
        assert!(result.is_err(), "cancelling the review moves nothing");
        let (selected, referrers, destination, conflicts) = seen.expect("a move review");
        assert_eq!(
            selected,
            vec![
                ("from/a.render_model".to_owned(), false),
                ("from/group".to_owned(), true)
            ]
        );
        assert_eq!(
            referrers,
            vec![
                "outside/uses_a.model".to_owned(),
                "outside/uses_b.model".to_owned()
            ]
        );
        assert_eq!((destination.as_str(), conflicts), ("dest", 0));
        assert!(kit.path("from/a.render_model").exists());
    }
    #[test]
    fn cancelling_a_batch_review_leaves_sources_and_recovery_untouched() {
        let kit = mixed_kit();
        let path = kit.path("from/a.render_model");
        let bytes = std::fs::read(&path).unwrap();
        assert!(
            run(
                &kit,
                &[(kit.key("from/a.render_model"), path.clone())],
                BulkAction::Delete,
                false
            )
            .is_err()
        );
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        assert!(!kit.base.join("recovery").exists());
    }
    #[test]
    fn copying_to_the_same_folder_keeps_both_and_moving_there_does_nothing() {
        let kit = mixed_kit();
        let path = kit.path("from/a.render_model");
        let paths = || vec![(kit.key("from/a.render_model"), path.clone())];
        let before = std::fs::read(&path).unwrap();
        let outcome = run_to(&kit, &paths(), BulkAction::Copy, true, &kit.path("from")).unwrap();
        assert!(outcome.completed.is_empty());
        assert_eq!(
            std::fs::read(kit.path("from/a (1).render_model")).unwrap(),
            before
        );
        let error = run_to(&kit, &paths(), BulkAction::Move, true, &kit.path("from"))
            .err()
            .unwrap();
        assert!(error.contains("already at the destination"));
        assert_eq!(std::fs::read(path).unwrap(), before);
        assert!(!kit.base.join("recovery").exists());
    }
    /// Copy To asks nothing when nothing clashes: the folder was the user's
    /// choice already. Every review is refused here, so any question would
    /// stop the copy.
    #[test]
    fn a_copy_without_clashes_runs_without_a_review() {
        let kit = mixed_kit();
        let path = kit.path("from/a.render_model");
        let destination = kit.path("elsewhere");
        std::fs::create_dir_all(&destination).unwrap();
        let outcome = run_to(
            &kit,
            &[(kit.key("from/a.render_model"), path.clone())],
            BulkAction::Copy,
            false,
            &destination,
        )
        .unwrap();
        assert!(outcome.completed.is_empty());
        assert_eq!(
            std::fs::read(destination.join("a.render_model")).unwrap(),
            std::fs::read(path).unwrap()
        );
    }
    /// A folder copied into a folder that already holds one of its name
    /// merges into it, which takes the reviewed copy rather than the quick
    /// one. With no file clashing it still asks nothing: every review is
    /// refused here, so any question would stop the copy.
    #[test]
    fn a_copy_merging_into_an_existing_folder_without_clashes_runs_without_a_review() {
        let kit = mixed_kit();
        let destination = kit.path("elsewhere");
        let existing = destination.join("group");
        std::fs::create_dir_all(&existing).unwrap();
        std::fs::write(existing.join("other.txt"), b"other").unwrap();
        run_to(
            &kit,
            &[(folder_pane_key(Path::new("from/group")), kit.path("from/group"))],
            BulkAction::Copy,
            false,
            &destination,
        )
        .unwrap();
        assert_eq!(
            std::fs::read(existing.join("b.render_model")).unwrap(),
            std::fs::read(kit.path("from/group/b.render_model")).unwrap()
        );
        assert_eq!(std::fs::read(existing.join("other.txt")).unwrap(), b"other", "the folder's own file stays");
    }
    /// Before the kit's first full scan, the browser knows only the tags of the
    /// folders that are open. The quick copy installs what it is given, plus the
    /// copies, as the kit's whole catalogue, so it must not run on that: the
    /// reviewed copy, which reads the kit itself, does, and every tag is still in
    /// the catalogue afterwards.
    #[test]
    fn a_copy_before_the_first_full_scan_keeps_the_whole_catalogue() {
        let kit = mixed_kit();
        let path = kit.path("from/a.render_model");
        let destination = kit.path("elsewhere");
        std::fs::create_dir_all(&destination).unwrap();
        let open_folder: Vec<TagEntry> = kit
            .entries()
            .into_iter()
            .filter(|entry| entry.key == kit.key("from/a.render_model"))
            .collect();
        assert_eq!(open_folder.len(), 1, "the fixture's partial catalogue");
        let outcome = run_to_knowing(
            &kit,
            &[(kit.key("from/a.render_model"), path)],
            BulkAction::Copy,
            false,
            &destination,
            KnownEntries { entries: open_folder.into(), complete: false },
        )
        .unwrap();
        let keys: Vec<&str> = outcome.done.all_entries.iter().map(|entry| entry.key.as_str()).collect();
        for tag in ["outside/uses_a.model", "outside/uses_b.model", "from/group/b.render_model"] {
            assert!(keys.contains(&kit.key(tag).as_str()), "{tag} fell out of the catalogue: {keys:?}");
        }
    }

    #[test]
    fn ten_new_tabs_require_confirmation_and_already_open_tabs_do_not_count() {
        let kit = LooseKit::new("bulk-open-warning", "halo3_mcc");
        for i in 0..10 {
            kit.write_mcc(&format!("item{i}"), "model", |_| {});
        }
        let mut app = app();
        kit.install(&mut app);
        let ctx = ctx();
        let keys: Vec<_> = (0..10)
            .map(|i| kit.key(&format!("item{i}.model")))
            .collect();
        app.begin_browser_bulk("test".into(), keys.clone(), BulkAction::Open, &ctx);
        let prompt = app
            .dialogs
            .get::<BulkPrompt>()
            .expect("ten new tabs must be reviewed");
        assert!(prompt.message.contains("10 tag tabs"));
        assert!(app.model.kits[0].open_tabs.is_empty());
        let request = prompt.request.clone();
        app.dialogs.close::<BulkPrompt>();
        // An index refresh while the prompt was up moves the generation of
        // the same workspace; Continue still opens them.
        app.model.kits[0].entries_changed();
        app.run_browser_bulk(request, true, &ctx);
        assert_eq!(app.model.kits[0].open_tabs.len(), 10);
        app.begin_browser_bulk("test".into(), keys, BulkAction::Open, &ctx);
        assert!(app.dialogs.get::<BulkPrompt>().is_none());
        assert_eq!(app.model.kits[0].open_tabs.len(), 10);
    }

    /// A selected folder covers what is selected inside it: those go with it.
    #[test]
    fn items_inside_a_selected_folder_go_with_it() {
        let entry = |key: &str, path: &str| TagEntry {
            key: key.into(),
            display_path: path.into(),
            group_tag: u32::from_be_bytes(*b"bipd"),
            group_name: None,
            location: TagEntryLocation::LooseFile(path.into()),
        };
        let entries = [
            entry("brute", "objects\\characters\\brute\\brute.biped"),
            entry("elite", "objects\\characters\\elite\\elite.biped"),
            entry("bruteish", "objects\\characters\\brute_old\\a.biped"),
        ];
        let folder = folder_pane_key(Path::new("objects").join("characters").join("Brute").as_path());
        let keys = vec![folder.clone(), "brute".to_owned(), "elite".to_owned(), "bruteish".to_owned()];
        let (kept, note) = without_covered(&keys, &entries, BulkAction::Move);
        assert_eq!(kept, [folder, "elite".to_owned(), "bruteish".to_owned()]);
        assert_eq!(
            note.as_deref(),
            Some("\u{201c}brute.biped\u{201d} moves with its folder \u{201c}Brute\u{201d}, which is also selected.")
        );
        let (_, note) = without_covered(&keys[1..], &entries, BulkAction::Delete);
        assert!(note.is_none());
    }

    /// Run a bulk Move or Delete of `folders` and `tags` in the script
    /// fixture, answering its review with `go`. Returns the result and the
    /// script rows the review showed.
    fn run_scripts(
        kit: &LooseKit,
        folders: &[&str],
        tags: &[&str],
        destination: Option<&str>,
        go: bool,
    ) -> (
        Result<FolderRefactorFinished, String>,
        Option<crate::app::ui_kit::review_rows::ScriptRows>,
    ) {
        let mut paths: Vec<(String, PathBuf)> = folders
            .iter()
            .map(|folder| (folder_pane_key(Path::new(folder)), kit.path(folder)))
            .collect();
        paths.extend(tags.iter().map(|tag| (kit.key(tag), kit.path(tag))));
        let action = if destination.is_some() { BulkAction::Move } else { BulkAction::Delete };
        let destination = destination.map(|folder| kit.path(folder));
        let known = KnownEntries::scanned(kit.entries());
        let (result, seen) = run_with(kit, &paths, action, destination.as_deref(), known, move |rx| {
            let mut seen = None;
            reviews(&rx, |kind| {
                match kind {
                    review::ReviewKind::Move { scripts, .. }
                    | review::ReviewKind::Delete { scripts, .. } => {
                        seen = Some(scripts.clone());
                    }
                    _ => {}
                }
                go.then_some(review::MergeAnswer { choice: None, apply_remaining: false })
            });
            seen
        });
        (result.map(|outcome| outcome.done), seen)
    }

    #[test]
    fn a_bulk_move_lists_the_script_and_fixes_it_where_the_scenario_now_is() {
        use crate::app::tag_ops::script_fixes::fixture::*;
        let kit = kit("bulk-move-scripts");
        fs::create_dir_all(kit.path("moved")).unwrap();
        // The scenario moves too: its saved copy is fixed where it lands.
        let (result, scripts) = run_scripts(
            &kit,
            &["objects/characters/grunt", "scenarios/solo/03a"],
            &[],
            Some("moved"),
            true,
        );
        let done = result.unwrap();
        let scripts = scripts.expect("a move review");
        assert_eq!(scripts.rows.len(), 1);
        assert_eq!(scripts.rows[0].count, "5 paths");
        assert_eq!(scripts.rows[0].problem, None);
        assert!(scripts.notes[0].starts_with("Scripts are updated"));
        let expected = SCRIPT.replace(OLD, r"moved\grunt\grunt");
        assert_eq!(data_text(&kit), expected);
        assert_eq!(saved_copy(&kit, "moved/03a/03a.scenario"), expected);
        assert!(
            done.status.contains("5 path(s) in 1 script(s)"),
            "{}",
            done.status
        );
    }

    #[test]
    fn a_drop_opens_the_move_review_for_its_folder_without_asking_where() {
        let kit = mixed_kit();
        fs::create_dir_all(kit.path("dest")).unwrap();
        let mut app = app();
        kit.install_indexed(&mut app);
        let key = kit.key("from/a.render_model");
        let generation = app.model.kits[0].generation;
        app.handle_browser_action(
            BrowserAction::DropItems {
                pane: "test".into(),
                keys: vec![key],
                copy: false,
                folder: PathBuf::from("dest"),
            },
            ctx(),
        );
        let merge = app.tag_ops.folder_merge.as_ref().expect("a review");
        let preview = merge
            .items_preview
            .as_ref()
            .expect("the review opens at once");
        assert_eq!(
            preview.action,
            review::ItemsAction::Move {
                destination: "dest".into()
            }
        );
        // Nothing moves until the review is answered; cancelling leaves it.
        merge.control.cancel();
        pump_until(&mut app, "the cancelled move to finish", |app| {
            app.tag_ops.folder_refactor.is_none()
        });
        assert!(kit.path("from/a.render_model").exists());
        assert!(!kit.path("dest/a.render_model").exists());
        assert_eq!(app.model.kits[0].generation, generation);
    }

    #[test]
    fn a_script_that_cannot_be_written_rolls_back_the_whole_bulk_move() {
        use crate::app::tag_ops::script_fixes::fixture::*;
        let kit = kit("bulk-move-scripts-read-only");
        fs::create_dir_all(kit.path("moved")).unwrap();
        let data = data_script(&kit);
        let mut permissions = fs::metadata(&data).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&data, permissions.clone()).unwrap();
        let (result, _) = run_scripts(
            &kit,
            &["objects/characters/grunt", "scenarios/solo/03a"],
            &[],
            Some("moved"),
            true,
        );
        let error = result.err().expect("the read-only script stops the move");
        assert!(error.contains("read-only"), "{error}");
        assert!(
            kit.path("objects/characters/grunt/grunt.biped").exists(),
            "the tags are back"
        );
        assert!(!kit.path("moved/grunt").exists());
        assert_eq!(saved_copy(&kit, SCENARIO), SCRIPT);
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&data, permissions).unwrap();
        assert_eq!(data_text(&kit), SCRIPT);
    }

    #[test]
    fn the_bulk_delete_review_lists_scripts_that_will_lose_their_tags() {
        use crate::app::tag_ops::script_fixes::fixture::*;
        let kit = kit("bulk-delete-scripts");
        let (result, scripts) = run_scripts(
            &kit,
            &[],
            &["objects/characters/grunt/grunt.biped"],
            None,
            false,
        );
        assert!(result.is_err(), "cancelled");
        let scripts = scripts.expect("a delete review");
        assert_eq!(scripts.rows[0].count, "2 paths");
        assert_eq!(scripts.rows[0].problem.as_deref(), Some("· 1 may break"));
        assert!(scripts.notes[0].starts_with("These scripts won't compile"));
        assert_eq!(data_text(&kit), SCRIPT, "deleting never rewrites scripts");
    }

    #[test]
    fn a_failure_that_lands_after_a_reload_still_reaches_the_status_line() {
        let kit = LooseKit::new("bulk-stale-failure", "halo3_mcc");
        let mut app = app();
        kit.install(&mut app);
        let stamp = app.model.kit_stamp();
        app.model.kits[0].entries_changed();
        let error = "Files kept changing while they were read. Nothing was deleted.";
        app.handle_browser_bulk_finished(stamp, Err(error.to_owned()), &ctx());
        assert_eq!(app.model.status, error);
    }
}
