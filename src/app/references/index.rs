//! Reference-path normalization and occurrence navigation helpers.

use super::*;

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
) -> String {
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
) -> String {
    if let Some(extension) = group_extension(names, group_tag) {
        let stripped = strip_extension_ci(path, extension);
        if stripped.len() != path.len() {
            return stripped.to_owned();
        }
    }
    tag_path::without_extension(path).to_owned()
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
}
