//! Reference-path normalization and occurrence navigation helpers.

use super::*;
use crate::app::kits::terminal::trim_terminal_lines;

impl Model {
    /// The kit a reference-index build's message belongs to, or `None` when
    /// the kit closed or its source was reloaded since the build started.
    /// An exact generation match is not required: entry refreshes, new tags
    /// and opened references bump the generation during a build that takes
    /// minutes, and dropping the result for those left the kit with no index
    /// and nothing to start another. The edits made meanwhile are recorded
    /// and laid over the result instead.
    pub(in crate::app) fn resolve_reference_build_stamp(&self, stamp: KitStamp) -> Option<usize> {
        let index = self.kit_index(stamp.kit)?;
        let kit = &self.kits[index];
        (kit.generation == stamp.generation
            || kit.index_jobs.references_build_generation == Some(stamp.generation))
            .then_some(index)
    }
}

impl Baboon {
    /// Applies `WorkerMessage::ReverseDependenciesBuilt`, rejecting stale source generations.
    pub(in crate::app) fn handle_reverse_dependencies_built(
        &mut self,
        stamp: KitStamp,
        index: ReverseDependencyIndex,
        missing: usize,
    ) -> bool {
        // A stale build (the source reloaded while it ran) owns none of the
        // kit's build state: the reload reset it, and a newer build may now be
        // running with its own flags and its own record of edits made during
        // it. Clearing those here would drop the newer build's edits from the
        // index it saves.
        let Some(kit_index) = self.model.resolve_reference_build_stamp(stamp) else {
            return true;
        };
        // The build is over whether or not its result is still wanted.
        self.model.kits[kit_index].index_jobs.reference_progress = None;
        self.model.kits[kit_index].index_jobs.building_references = false;
        self.model.kits[kit_index].index_jobs.references_build_generation = None;
        let paired_entry_index_build =
            std::mem::take(&mut self.model.kits[kit_index].index_jobs.references_for_entry_index);
        let changed_during_build = std::mem::take(
            &mut self.model.kits[kit_index]
                .index_jobs
                .references_changed_during_build,
        );
        self.close_indexing_notice_when_idle();
        // The build read every tag before it started returning; a tag saved,
        // refreshed, created or deleted since then was read as it was. Those
        // changes are laid over the result, or replacing the index (and the
        // saved one) with it would undo them, and since the saved tag's
        // fingerprint is current, no refresh would ever bring them back.
        let mut index = index;
        for (key, references) in changed_during_build {
            match references {
                Some(references) => index.set_tag_dependencies(key, references),
                None => index.clear_tag(&key),
            }
        }
        if let Some(source) = self.model.kits[kit_index].source.as_mut() {
            let n = index.len();
            // An incomplete index is used for this session but not saved: saved,
            // it would load back next time as complete.
            if let (0, Some(game), TagSource::LooseFolder { root, .. }) =
                (missing, source.game, &source.source)
            {
                let root = root.clone();
                let to_save = index.clone();
                spawn_background("reverse-dependency index save", move || {
                    if let Err(e) =
                        crate::core::source::save_reverse_dependency_index(game.as_str(), &root, &to_save)
                    {
                        eprintln!("reverse-dependency index save failed: {e}");
                    }
                });
            }
            source.reverse_dependencies = Some(index);
            self.model.set_status(if missing > 0 {
                Status::error(format!(
                    "Reference index built without {missing} tag(s): they could not be read. \
                     Tags referenced only by them may show as unreferenced. Rebuild it to try again."
                ))
            } else if paired_entry_index_build {
                Status::info(format!("Tag and reference indexes complete: {n} tags"))
            } else {
                Status::info(format!("Reference index complete: {n} tags"))
            });
        }
        false
    }

    /// Applies `WorkerMessage::ReferenceIndexProgress`, rejecting stale or inactive builds.
    pub(in crate::app) fn handle_reference_index_progress(
        &mut self,
        stamp: KitStamp,
        processed: usize,
        total: usize,
        ctx: &egui::Context,
    ) -> bool {
        // Drives the global progress bar only; the stamp is checked purely so
        // a closed or reloaded kit's progress stops updating it.
        let Some(kit_index) = self.model.resolve_reference_build_stamp(stamp) else {
            return true;
        };
        if !self.model.kits[kit_index].index_jobs.building_references {
            return true;
        }
        if let Some(progress) = self.model.kits[kit_index].index_jobs.reference_progress.as_mut() {
            progress.processed = processed;
            progress.total = total;
        }
        ctx.request_repaint();
        false
    }

    /// Applies `WorkerMessage::FolderRefactorProgress` to the visible refactor state.
    pub(in crate::app) fn handle_folder_refactor_progress(
        &mut self,
        progress: &FolderRefactorProgress,
    ) -> bool {
        self.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            label: progress.label.clone(),
            phase: progress.phase.clone(),
            progress: progress.progress,
        });
        self.model.info(format!("{}: {}", progress.label, progress.phase));
        false
    }

    /// Applies `WorkerMessage::FolderRefactorFinished` and remaps open state after moves.
    ///
    /// Everything here lands on the kit the refactor was started in. It used to
    /// land on the active kit, so a move that finished after the user switched
    /// workspaces rebuilt the *other* game's browser from these results and
    /// dropped its open documents and unsaved edit buffers along the way.
    pub(in crate::app) fn handle_folder_refactor_finished(
        &mut self,
        stamp: KitStamp,
        result: Result<FolderRefactorFinished, String>,
        ctx: &egui::Context,
    ) -> bool {
        self.tag_ops.folder_refactor = None;
        self.tag_ops.folder_merge = None;
        let done = match result {
            Ok(done) => done,
            Err(error) => {
                // A failure straight out of a review window is easy to miss in
                // the status line, so it gets a window of its own. Cancelling
                // is the user's own doing and needs no notice.
                if !error.contains("cancelled") {
                    self.dialogs.open(crate::app::shell::OperationNotice {
                        title: "File Operation Stopped".to_owned(),
                        message: error.clone(),
                        // A loose-folder refactor that stops may have moved
                        // files, or failed to put them back; the message says
                        // which, and a fixed "nothing changed" would contradict it.
                        failure_note: None,
                    });
                }
                self.model.error(error);
                return false;
            }
        };
        // The kit was closed or reloaded while the job ran: the work on disk is
        // done, but there is no longer anything here to apply it to.
        let Some(kit_index) = self.model.resolve_stamp(stamp) else {
            self.model.info(done.status);
            return false;
        };
        if let Some(source) = self.model.kits[kit_index].source.as_mut() {
            source.entries.clear();
            source.all_entries = done.all_entries.into();
            source.tree = done.tree;
            source.group_tree = crate::core::source::build_group_tree(&source.all_entries);
            source.reverse_dependencies = done.reverse_dependencies;
            // The worker already persisted changed rows. Saving full indexes
            // here would repeat O(all tags) work while blocking the UI.
        }
        if done.moved {
            let moved_folders: Vec<_> = if done.moved_folders.is_empty() {
                done.moved_folder.iter().collect()
            } else {
                done.moved_folders.iter().collect()
            };
            self.remap_favorites_for_folders(
                kit_index,
                &done.old_to_new_keys,
                &moved_folders
                    .iter()
                    .map(|(from, to)| (from.as_path(), to.as_path()))
                    .collect::<Vec<_>>(),
            );
            let kit_id = self.model.kits[kit_index].id;
            for (from, to) in &moved_folders {
                self.views[kit_id].browser.remap_folder_browser_paths(from, to);
            }
            self.kit_and_view(kit_index).remap_tag_keys(&done.old_to_new_keys);
            // Keywords are filed by tag key: they move with the tags, and a
            // folder's with the folder.
            let root = self.model.loaded_tags_root_for(kit_index);
            let keywords = &mut self.model.kits[kit_index].keywords;
            keywords.rekey_tags(
                done.old_to_new_keys
                    .iter()
                    .map(|(old, new)| (old.as_str(), new.as_str())),
            );
            if let Some(root) = root {
                for (from, to) in &moved_folders {
                    keywords.rekey_folder(
                        &crate::core::tag_key::folder_entry_key(&root, &tag_path::relative_tag_path(from)),
                        &crate::core::tag_key::folder_entry_key(&root, &tag_path::relative_tag_path(to)),
                    );
                }
            }
            keywords.save_if_dirty();
        }
        let kit = &mut self.model.kits[kit_index];
        let view = &mut self.views[kit.id];
        // Keep the last rendered documents until replacement reads finish.
        // Clearing them first collapses every pane to a one-line placeholder,
        // clamps its scroll offset, and never starts a new load.
        let parsed = std::mem::take(&mut kit.parsed_tags);
        kit.parsed_tags = parsed.into_iter().map(|(key, document)| {
            let key = done.old_to_new_keys.get(&key).cloned().unwrap_or(key);
            (key, document)
        }).filter(|(key, _)| kit.open_tabs.contains(key)).collect();
        kit.loading_tags.clear();
        kit.tag_load_epoch = kit.tag_load_epoch.wrapping_add(1);
        view.caches.bitmap_previews.clear();
        view.caches.model_previews.clear();
        view.edit_buffers.clear();
        view.find_filter_applied.clear();
        kit.generation = kit.generation.wrapping_add(1);
        // Every tree and search result names paths that just moved.
        view.browser.filter_cache = FilterCache::default();
        for pane in view.browser.folder_browsers.values_mut() {
            pane.cached_generation = u64::MAX;
            pane.cached_source_len = usize::MAX;
            pane.tree = TagTree::default();
            pane.group_tree = TagTree::default();
            pane.group_tree_for = None;
            pane.filter_cache = FilterCache::default();
            pane.date_cache = FolderDateCache::default();
        }
        let open_tags: Vec<_> = kit
            .open_tabs
            .iter()
            .filter(|key| {
                kit.source
                    .as_ref()
                    .is_some_and(|source| source.entry_for_key(key).is_some())
            })
            .cloned()
            .collect();
        for key in open_tags {
            self.load_tag_in(kit_index, key, &ctx.clone(), true);
        }
        self.kit_tools.terminal
            .lines
            .extend(done.lines.into_iter().map(TerminalLineEntry::new));
        trim_terminal_lines(&mut self.kit_tools.terminal.lines);
        self.kit_tools.terminal.scroll_to_bottom = true;
        self.model.info(done.status);
        false
    }
}

pub(in crate::app) fn normalize_ref(rel_path: &str) -> String {
    crate::core::source::normalize_dependency_path(rel_path)
}

/// `field_path` as the editor spells it: an inherited wrapper (`object`,
/// `unit`, `item`, `device`, ...) without the `#ordinal` a schema path gives
/// it. The editor draws those wrappers without ordinals, and its scroll target
/// and glow compare paths exactly, so a reference path built from the schema
/// (`unit#0/object#0/model`) found no field to scroll to or light up.
pub(in crate::app) fn editor_field_path(field_path: &str) -> String {
    field_path
        .split('/')
        .map(|segment| {
            let (name, index) = match segment.strip_suffix(']').and_then(|s| s.rsplit_once('[')) {
                Some((name, _)) => (name, &segment[name.len()..]),
                None => (segment, ""),
            };
            match name.rsplit_once('#') {
                Some((base, _)) if is_inherited_parent_name(base) => format!("{base}{index}"),
                _ => segment.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub(in crate::app) fn ancestor_block_indices(field_path: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut acc = String::new();
    for segment in field_path.split('/') {
        let (name, index) = match segment.strip_suffix(']').and_then(|s| s.rsplit_once('[')) {
            Some((name, idx)) => (name, idx.parse::<usize>().ok()),
            None => (segment, None),
        };
        // Foundation omits ordinals from inherited Unit/Object wrapper IDs.
        // Reference-jump paths can still arrive with those schema ordinals, so
        // normalize them at this shared navigation boundary as well as accepting
        // the canonical plain-wrapper paths produced by Find.
        let name = name
            .rsplit_once('#')
            .filter(|(base, _)| is_inherited_parent_name(base))
            .map_or(name, |(base, _)| base);
        let node_path = if acc.is_empty() {
            name.to_owned()
        } else {
            format!("{acc}/{name}")
        };
        match index {
            Some(index) => {
                out.push((node_path.clone(), index));
                acc = format!("{node_path}[{index}]");
            }
            None => acc = node_path,
        }
    }
    out
}

pub(in crate::app) fn occurrence_label(field_path: &str) -> String {
    field_path
        .split('/')
        .map(|segment| match segment.split_once('[') {
            Some((name, rest)) => {
                format!("{}[{rest}", clean_field_name(strip_ordinal_token(name)))
            }
            None => clean_field_name(strip_ordinal_token(segment)),
        })
        .collect::<Vec<_>>()
        .join(" › ")
}

/// Drop a trailing `#ordinal` positional token from a path segment's name
/// part, leaving the display name (`Mapping#5` → `Mapping`).
fn strip_ordinal_token(name: &str) -> &str {
    name.split('#').next().unwrap_or(name)
}

pub(in crate::app) fn dependency_entry_reference_path(
    entry: &TagEntry,
    names: &TagNameIndex,
) -> Option<String> {
    reference_path_without_group_extension(&entry.display_path, entry.group_tag, names)
}

/// The file extension of `group_tag`: the definitions' name for it first
/// (covers every group, e.g. collision_model/physics_model), then the
/// built-in table.
pub(in crate::app) fn group_extension(names: &TagNameIndex, group_tag: u32) -> Option<&str> {
    names
        .name_for(group_tag)
        .or_else(|| group_tag_to_extension(group_tag))
}

/// `rel` without a trailing `.ext`, in any case: a reference that already
/// carries its extension would otherwise get a second one appended.
pub(in crate::app) fn strip_extension_ci<'a>(rel: &'a str, ext: &str) -> &'a str {
    if ext.is_empty() {
        return rel;
    }
    let Some(dot) = rel.len().checked_sub(ext.len() + 1) else {
        return rel;
    };
    match rel.get(dot..) {
        Some(tail) if tail.starts_with('.') && tail[1..].eq_ignore_ascii_case(ext) => &rel[..dot],
        _ => rel,
    }
}

pub(in crate::app) fn normalized_reference_lookup_path(
    path: &str,
    group_tag: u32,
    names: &TagNameIndex,
) -> String {
    let path = sanitize_ref_path(path);
    match group_extension(names, group_tag) {
        Some(extension) => normalize_ref(strip_extension_ci(&path, extension)),
        None => normalize_ref(&path),
    }
}

pub(in crate::app) fn container_entry_for_reference<'a>(
    entries: &'a [TagEntry],
    group_tag: u32,
    rel_path: &str,
    names: &TagNameIndex,
) -> Option<&'a TagEntry> {
    let target = normalized_reference_lookup_path(rel_path, group_tag, names);
    entries.iter().find(|entry| {
        // A tag created this session is a legitimate reference target — it is
        // addressed by the same logical path a saved one is, and "Open
        // referenced tag" reported it missing while it was excluded here.
        matches!(
            &entry.location,
            TagEntryLocation::Container { .. } | TagEntryLocation::NewContainer { .. }
        ) && entry.group_tag == group_tag
            && normalized_reference_lookup_path(&entry.display_path, entry.group_tag, names)
                == target
    })
}

pub(in crate::app) fn reference_path_without_group_extension(
    path: &str,
    group_tag: u32,
    names: &TagNameIndex,
) -> Option<String> {
    if let Some(extension) = group_extension(names, group_tag) {
        let stripped = strip_extension_ci(path, extension);
        if stripped.len() != path.len() {
            return Some(stripped.to_owned());
        }
    }
    Some(tag_path::without_extension(path).to_owned())
}

pub(in crate::app) fn dependency_leaf_key(rel_path: &str) -> String {
    tag_path::name(rel_path).to_ascii_lowercase()
}

pub(in crate::app) fn dependency_target_exists(tags_root: &Path, rel_path: &str, extension: &str) -> bool {
    resolve_tag_path(tags_root, rel_path, extension).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::browser::{BrowserAction, BrowserSearchScope, folder_pane_key};

    /// A build that lost tags to a crashed reader says so, rather than
    /// reporting a complete index.
    #[test]
    fn an_incomplete_reference_index_is_reported_as_such() {
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            source: TagSource::SingleFile {
                path: PathBuf::from("a.model"),
            },
            names: TagNameIndex::default(),
            game: None,
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new().into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        });
        let stamp = app.model.kit_stamp();

        app.handle_reverse_dependencies_built(stamp, ReverseDependencyIndex::default(), 3);

        assert!(app.model.status.text().contains("without 3 tag"), "{}", app.model.status);
    }

    /// A build from before a reload must not touch the newer build's state:
    /// its running flag and the edits recorded while it runs.
    #[test]
    fn a_stale_reference_build_leaves_the_newer_builds_state_alone() {
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            source: TagSource::SingleFile {
                path: PathBuf::from("a.model"),
            },
            names: TagNameIndex::default(),
            game: None,
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new().into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        });
        let stale = app.model.kit_stamp();
        app.model.kits[0].generation += 1;
        let jobs = &mut app.model.kits[0].index_jobs;
        jobs.building_references = true;
        jobs.references_changed_during_build.insert("file:saved.model".to_owned(), None);

        app.handle_reverse_dependencies_built(stale, ReverseDependencyIndex::default(), 0);

        let jobs = &app.model.kits[0].index_jobs;
        assert!(jobs.building_references, "the newer build is still running");
        assert!(jobs.references_changed_during_build.contains_key("file:saved.model"));
    }

    /// A routine generation bump (an entry refresh, a new tag) while the
    /// build runs keeps its result, with the edits made meanwhile laid over.
    #[test]
    fn a_reference_build_survives_an_unrelated_generation_bump() {
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            source: TagSource::SingleFile {
                path: PathBuf::from("a.model"),
            },
            names: TagNameIndex::default(),
            game: None,
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new().into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        });
        let stamp = app.model.kit_stamp();
        let jobs = &mut app.model.kits[0].index_jobs;
        jobs.building_references = true;
        jobs.references_build_generation = Some(stamp.generation);
        // An entry refresh lands mid-build and records a tag it saw go.
        app.model.kits[0].generation = app.model.kits[0].generation.wrapping_add(1);
        app.model.kits[0]
            .index_jobs
            .references_changed_during_build
            .insert("file:gone.model".to_owned(), None);
        let mut built = ReverseDependencyIndex::default();
        built.set_tag_dependencies("file:kept.model".to_owned(), Vec::new());
        built.set_tag_dependencies("file:gone.model".to_owned(), Vec::new());

        app.handle_reverse_dependencies_built(stamp, built, 0);

        let jobs = &app.model.kits[0].index_jobs;
        assert!(!jobs.building_references);
        let index = app.model.kits[0]
            .source
            .as_ref()
            .and_then(|source| source.reverse_dependencies.as_ref())
            .expect("the build's result is installed");
        assert_eq!(index.len(), 1, "the tag deleted during the build is laid over the result");
    }

    #[test]
    fn a_jump_path_drops_inherited_wrapper_ordinals_as_the_editor_draws_them() {
        assert_eq!(editor_field_path("unit#0/object#0/model"), "unit/object/model");
        assert_eq!(
            editor_field_path("unit#0/object#0/attachments#3[2]/type"),
            "unit/object/attachments#3[2]/type",
            "only inherited wrappers lose their ordinals"
        );
        assert_eq!(editor_field_path("weapon[2]/melee/damage sound"), "weapon[2]/melee/damage sound");
    }

    #[test]
    fn ancestor_block_indices_splits_indexed_path() {
        // Nested blocks: each pair's path is the drawn `path_prefix` (parent
        // indices kept, own index dropped).
        assert_eq!(
            ancestor_block_indices("custom references[3]/sounds[1]/melee sound"),
            vec![
                ("custom references".to_owned(), 3),
                ("custom references[3]/sounds".to_owned(), 1),
            ],
        );
        // A plain struct segment between blocks carries no selection.
        assert_eq!(
            ancestor_block_indices("weapon[2]/melee/damage sound"),
            vec![("weapon".to_owned(), 2)],
        );
        // A top-level (unindexed) reference field has no ancestor blocks.
        assert_eq!(
            ancestor_block_indices("havok cleanup resources"),
            Vec::<(String, usize)>::new(),
        );
        assert_eq!(
            ancestor_block_indices("custom references#5[3]/sounds#2[1]/melee sound#4"),
            vec![
                ("custom references#5".to_owned(), 3),
                ("custom references#5[3]/sounds#2".to_owned(), 1),
            ],
        );
        // Foundation renders inherited wrappers without ordinals, so selector
        // IDs beneath Unit/Object must preserve those plain wrapper segments.
        assert_eq!(
            ancestor_block_indices("unit/object/functions#25[2]/import name#3"),
            vec![("unit/object/functions#25".to_owned(), 2)],
        );
        // Reference-jump paths may retain schema ordinals on inherited wrappers;
        // normalize those to the same selector ID as canonical Find paths.
        assert_eq!(
            ancestor_block_indices("unit#0/object#0/functions#25[2]/import name#3"),
            vec![("unit/object/functions#25".to_owned(), 2)],
        );
    }

    #[test]
    fn occurrence_label_keeps_indices_and_cleans_names() {
        assert_eq!(
            occurrence_label("custom references[3]/melee sound"),
            "custom references[3] › melee sound",
        );
        assert_eq!(
            occurrence_label("havok cleanup resources"),
            "havok cleanup resources"
        );
        assert_eq!(
            occurrence_label("custom references#5[3]/melee sound#4"),
            "custom references[3] › melee sound",
        );
    }

    #[test]
    fn normalize_ref_matches_dependency_key_form() {
        assert_eq!(
            normalize_ref("Sound\\Materials\\Hard\\Human_Weap_Melee"),
            normalize_ref("sound\\materials\\hard\\human_weap_melee"),
        );
    }

    /// A folder renamed while docked browsers show it, or folders inside
    /// it: the panes follow with their view choices, the tags' keywords move
    /// with them, and another workspace's keywords are left alone.
    #[test]
    fn folder_rename_preserves_views_and_keywords_in_the_originating_workspace() {
        let mut app = Baboon::for_test();
        let root = PathBuf::from("C:/test-tags");
        app.install_loaded_source(LoadedSourceData {
            label: "test".into(),
            source: TagSource::LooseFolder {
                root: root.clone(),
                game: None,
                definitions_root: locate_definitions_root(),
            },
            names: TagNameIndex::default(),
            game: None,
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new().into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: true,
            chosen_kit_layout: None,
        });
        for path in [
            "objects/brute",
            "objects/brute/bitmaps",
            "objects/brute_other",
        ] {
            app.handle_browser_action(
                BrowserAction::OpenFolderBrowser {
                    rel_path: path.into(),
                    label: path.rsplit('/').next().unwrap().into(),
                    open_in_new_tab: true,
                },
                egui::Context::default(),
            );
        }
        let pane_key = folder_pane_key(Path::new("objects/brute"));
        let kit0 = app.model.kits[0].id;
        let pane = app.views[kit0].browser.folder_browsers.get_mut(&pane_key).unwrap();
        pane.assets_view = true;
        pane.asset_bitmaps = false;
        pane.filter = "armor".into();
        pane.search_scope = BrowserSearchScope {
            tags: true,
            folders: false,
            keywords: true,
        };
        let old_key = format!("file:{}", root.join("objects/brute/armor.bitmap").display());
        let new_key = format!("file:{}", root.join("objects/elite/armor.bitmap").display());
        app.model.kits[0].keywords.add(&old_key, "wip");
        let folder_key = |path: &str| {
            crate::core::tag_key::folder_entry_key(&root, &tag_path::relative_tag_path(Path::new(path)))
        };
        app.model.kits[0].keywords.add(&folder_key("objects/brute"), "covenant");
        app.model.kits[0].keywords.add(&folder_key("objects/brute/bitmaps"), "textures");
        app.model.kits[0].keywords.add(&folder_key("objects/brute_other"), "other");
        app.kit_and_view(0).open_tag_pane(&old_key);
        let stamp = app.model.kit_stamp();
        app.add_kit();
        app.model.kits[1].keywords.add(&old_key, "other kit");
        app.handle_folder_refactor_finished(
            stamp,
            Ok(FolderRefactorFinished {
                status: "Renamed".into(),
                lines: Vec::new(),
                tree: TagTree::default(),
                all_entries: Vec::new(),
                reverse_dependencies: None,
                old_to_new_keys: HashMap::from([(old_key.clone(), new_key.clone())]),
                moved: true,
                moved_folder: Some(("objects/brute".into(), "objects/elite".into())),
                moved_folders: Vec::new(),
            }),
            &egui::Context::default(),
        );
        assert_eq!(app.model.active, 1);
        let kit = &app.model.kits[0];
        let view = &app.views[kit0];
        let pane = &view.browser.folder_browsers[&pane_key];
        assert_eq!(pane.rel_path, Path::new("objects/elite"));
        assert_eq!(pane.label, "elite");
        assert!(pane.assets_view && !pane.asset_bitmaps);
        assert_eq!(pane.filter, "armor");
        assert!(pane.search_scope.keywords);
        assert_eq!(pane.cached_generation, u64::MAX);
        assert!(kit.open_tabs.contains(&pane_key));
        assert!(kit.open_tabs.contains(&new_key));
        assert_eq!(kit.keywords.keywords(&new_key), &["wip"]);
        assert!(kit.keywords.keywords(&old_key).is_empty());
        // The folder's keywords, and its folders', follow it; a sibling
        // whose name only starts the same keeps its own.
        assert_eq!(kit.keywords.keywords(&folder_key("objects/elite")), &["covenant"]);
        assert_eq!(kit.keywords.keywords(&folder_key("objects/elite/bitmaps")), &["textures"]);
        assert!(kit.keywords.keywords(&folder_key("objects/brute")).is_empty());
        assert_eq!(kit.keywords.keywords(&folder_key("objects/brute_other")), &["other"]);
        assert_eq!(
            view.browser.folder_browsers[&folder_pane_key(Path::new("objects/brute/bitmaps"))].rel_path,
            Path::new("objects/elite/bitmaps")
        );
        assert_eq!(
            view.browser.folder_browsers[&folder_pane_key(Path::new("objects/brute_other"))].rel_path,
            Path::new("objects/brute_other")
        );
        assert_eq!(app.model.kits[1].keywords.keywords(&old_key), &["other kit"]);
    }
}
