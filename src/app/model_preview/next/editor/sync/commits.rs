//! Capture authored versions while the scenario preview may be out of view.

use super::{
    GameId, QueuedResource, QueuedRevision, ResourceVersion, referenced_resource_documents,
};
use crate::app::Baboon;
use crate::app::editor::shader::OpenDocuments;
use crate::app::model_preview::next::editor::edit::{level_stamp, merged_documents};
use crate::app::model_preview::next::host::{panel::LevelView, state::tab_state};
use crate::core::source::TagSource;

impl Baboon {
    /// Record the version that landed for each open ODST preview affected
    /// by this edit. Call once after installing every document in a batch.
    pub(in crate::app) fn record_scenario_commit(
        &self,
        kit_index: usize,
        changed: impl Fn(&str) -> bool,
    ) {
        let kit = &self.model.kits[kit_index];
        let Some(source) = kit
            .source
            .as_ref()
            .filter(|source| source.game == Some(GameId::Halo3Odst))
        else {
            return;
        };
        let TagSource::LooseFolder { root, .. } = &source.source else {
            return;
        };
        let open = OpenDocuments {
            documents: &kit.parsed_tags,
            root,
        };
        for key in &kit.open_tabs {
            let Some(scenario) = kit
                .parsed_tags
                .get(key)
                .filter(|doc| doc.tag().header.group_tag == u32::from_be_bytes(*b"scnr"))
            else {
                continue;
            };
            let Some(view) = tab_state::<LevelView>(&self.egui_ctx, key) else {
                continue;
            };
            let mut view = view
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let scenario_revision = (scenario.id, scenario.dirty.revision());
            // The commit's kit supplies all documents. The scenario document
            // id is process-unique, so a tab slot for the same key in another
            // kit (or for the previous incarnation of this document) cannot
            // receive its revisions.
            let before_merge = view.live.initial_load.is_some()
                && view
                    .live
                    .loading
                    .is_some_and(|stamp| stamp.0 == scenario.id);
            let (stamp, documents) = if before_merge {
                let documents =
                    referenced_resource_documents(Some(&open), scenario.tag(), GameId::Halo3Odst)
                        .into_iter()
                        .map(|(group, path, doc)| {
                            (
                                doc.key,
                                ResourceVersion {
                                    group,
                                    path,
                                    revision: doc.revision,
                                },
                            )
                        })
                        .collect::<Vec<_>>();
                (scenario_revision, documents)
            } else if let Some(loaded) = view.loaded.as_ref()
                && loaded.level.scenario.game == GameId::Halo3Odst
                && !view.live.document_replaced(scenario_revision)
                && view
                    .live
                    .reflected
                    .is_some_and(|(level, stamp)| level == loaded.id && stamp.0 == scenario.id)
            {
                let merged = merged_documents(Some(&open), Some(loaded));
                let stamp = level_stamp(scenario_revision, &merged);
                let documents = merged
                    .into_iter()
                    .map(|doc| {
                        (
                            doc.key,
                            ResourceVersion {
                                group: doc.group,
                                path: doc.path,
                                revision: doc.revision,
                            },
                        )
                    })
                    .collect();
                (stamp, documents)
            } else {
                continue;
            };
            if !changed(key) && !documents.iter().any(|(key, _)| changed(key)) {
                continue;
            }
            if !before_merge && view.live.latest_revision() == Some(stamp) {
                continue;
            }
            let resources = documents
                .into_iter()
                .map(|(key, version)| QueuedResource {
                    version,
                    tag: kit.parsed_tags[&key].share().0,
                })
                .collect();
            view.live.queued.push_back(QueuedRevision {
                stamp,
                scenario_revision,
                scenario: scenario.share().0,
                resources,
                before_merge,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::{LooseKit, group_tag, reference_of};
    use crate::app::model_preview::next::host::state::with_tab_state;
    use crate::app::search::{FindWithin, SearchCommand};
    use blam_render::main::main_game::{LevelRequest, load_level};
    use blam_tags::{TagFieldData, TagFile, TagReferenceData};
    use std::sync::Arc;

    const ODST: &str = "halo3odst_mcc";
    const EFFECT_RESOURCE: &str = "scenario_effect_scenery_resource";
    const SOUND_RESOURCE: &str = "scenario_sound_scenery_resource";
    const SPLIT_RESOURCES: &str = "scenario resources[0]/new split resources[0]";

    fn add_row(tag: &mut TagFile, path: &str) {
        tag.root_mut()
            .field_path_mut(path)
            .unwrap()
            .as_block_mut()
            .unwrap()
            .add_element();
    }

    fn write_scenario(kit: &LooseKit, resources: &[(&str, &str, &str)]) {
        kit.write_mcc("scene", "scenario", |tag| {
            add_row(tag, "scenario resources");
            add_row(tag, "scenario resources[0]/new split resources");
            for &(field, group, path) in resources {
                tag.root_mut()
                    .field_path_mut(&format!("{SPLIT_RESOURCES}/{field}"))
                    .unwrap()
                    .set(TagFieldData::TagReference(TagReferenceData {
                        group_tag_and_name: Some((group_tag(ODST, group), path.to_owned())),
                    }))
                    .unwrap();
            }
        });
    }

    #[test]
    fn changing_an_unselected_bsp_layers_owner_reaches_the_open_preview() {
        use crate::app::loose_fixture::edit_field;
        use blam_sim::scenario::scenario::{PlacementSource, scenario_load};
        use blam_sim::tag_files::BackendTags;

        const SCENERY: &str = "scenario_scenery_resource";
        const OWNER: &str = "layer identifier/bsp layer reference";
        let kit = LooseKit::new("odst-project-layer", ODST);
        let reference = |tag: &mut TagFile, path: &str, group: &str, name: &str| {
            let value = TagReferenceData {
                group_tag_and_name: Some((group_tag(ODST, group), name.into())),
            };
            tag.root_mut()
                .field_path_mut(path)
                .unwrap()
                .set(TagFieldData::TagReference(value))
                .unwrap();
        };
        kit.write_mcc("scene", "scenario", |tag| {
            add_row(tag, "structure bsps");
            reference(
                tag,
                "structure bsps[0]/structure bsp",
                "scenario_structure_bsp",
                r"map\a",
            );
            add_row(tag, "scenario resources");
            add_row(tag, "scenario resources[0]/new split resources");
            let layers = format!("{SPLIT_RESOURCES}/scenery per-bsp resources");
            add_row(tag, &layers);
            reference(tag, &format!("{layers}[0]/reference"), SCENERY, "layer");
        });
        kit.write_mcc("layer", SCENERY, |tag| {
            reference(tag, OWNER, "scenario_structure_bsp", r"other\a");
            add_row(tag, "scenerys");
        });

        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let scenario_key = kit.open(&mut app, "scene.scenario");
        let layer_key = kit.open(&mut app, &format!("layer.{SCENERY}"));
        let loaded = load_level(LevelRequest {
            host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: kit.root.clone(),
            kit_root: None,
            game: kit.game_id(),
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "scene".into(),
            document: None,
            selection: None,
        })
        .unwrap();
        assert!(loaded.level.scenario.merges.sources.is_empty());
        assert!(loaded.level.scenario.placements.is_empty());
        let view = with_tab_state::<LevelView, _>(&app.egui_ctx, &scenario_key, |v| v.clone());
        let documents = &app.model.kits[0].parsed_tags;
        let scenario = &documents[&scenario_key];
        let revision = (scenario.id, scenario.dirty.revision());
        let open = OpenDocuments {
            documents,
            root: &kit.root,
        };
        let watched = merged_documents(Some(&open), Some(&loaded));
        assert_eq!(watched.len(), 1);
        assert_eq!(
            watched[0].source, None,
            "no editable placement in the inactive file"
        );
        let stamp = level_stamp(revision, &watched);
        {
            let mut v = view.0.lock().unwrap();
            v.live.initial_load_started(
                Some(revision),
                Some(revision),
                Some(&open),
                scenario.tag(),
                kit.game_id(),
            );
            v.live.adopt_loaded(&loaded);
            assert_eq!(v.live.loaded_document(loaded.id), Some(stamp));
            v.loaded = Some(Arc::clone(&loaded));
        }
        edit_field(&mut app, &layer_key, OWNER, r"sbsp:map\a");
        app.undo_current_tag();
        let mut v = view.0.lock().unwrap();
        for expected in [1, 0] {
            let edit = v
                .live
                .pop_revision()
                .expect("capture both owner edit and undo");
            assert_ne!(edit.stamp, stamp);
            let p = edit.provider(BackendTags::documents_only(kit.game_id()), "scene");
            let model = scenario_load(&p, "scene").unwrap();
            assert_eq!(model.merges.sources.len(), expected);
            assert_eq!(model.placements.len(), expected);
            if expected == 1 {
                assert_eq!(model.placements[0].source, PlacementSource::Merged(0));
            }
        }
        assert!(!v.live.has_queued_revisions());
    }

    /// The marker-only resources come after the placement resources. A
    /// replacement can reuse precisely the same index without changing the
    /// level model, and a failed reload still has to show the old markers.
    #[test]
    fn replacing_a_comment_resource_keeps_the_old_markers_until_adoption() {
        use crate::app::model_preview::next::editor::edit::subject_merges;
        use crate::app::model_preview::next::editor::sync::{LiveSync, SyncResponse};
        use blam_sim::scenario::scenario_subjects::SubjectBlockId;

        const COMMENTS: &str = "scenario_comments_resource";
        let kit = LooseKit::new("odst-marker-owners", ODST);
        write_scenario(&kit, &[("comment flag resource", COMMENTS, "old")]);
        for path in ["old", "new"] {
            kit.write_mcc(path, COMMENTS, |tag| add_row(tag, "comments"));
        }
        let load = |document| {
            load_level(LevelRequest {
                host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: kit.root.clone(),
                kit_root: None,
                game: kit.game_id(),
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "scene".into(),
                document,
                selection: None,
            })
            .unwrap()
        };
        let loaded = load(None);
        let tags = loaded.source.tags();
        let mut edited = tags.read_tag("scenario", "scene").unwrap();
        edited
            .root_mut()
            .field_path_mut(&format!("{SPLIT_RESOURCES}/comment flag resource"))
            .unwrap()
            .set(TagFieldData::TagReference(TagReferenceData {
                group_tag_and_name: Some((group_tag(ODST, COMMENTS), "new".to_owned())),
            }))
            .unwrap();
        let next = load(Some(edited.clone()));
        for (level, name) in [(&loaded, "old"), (&next, "new")] {
            assert!(level.level.scenario.merges.sources.is_empty());
            assert_eq!(
                level
                    .subjects
                    .as_ref()
                    .unwrap()
                    .count(SubjectBlockId::Comment),
                1
            );
            assert_eq!(subject_merges(level).sources[0].path, name);
            assert_eq!(
                crate::app::model_preview::next::editor::edit::merge_inputs(level)
                    .collect::<Vec<_>>(),
                [(Some(0), COMMENTS, name)],
            );
        }
        let mut live = LiveSync::default();
        live.load_started(Some((1, 0)));
        live.adopt_loaded(&loaded);
        let sync = live.sync(
            &loaded,
            (1, 1),
            &Default::default(),
            || Some(tags.with_document("scenario", "scene", edited)),
            None,
        );
        assert!(
            matches!(sync, SyncResponse::Reload { ref why } if why.contains("marker resources")),
            "{sync:?}"
        );
        assert!(!live.rows_current());
        assert!(Arc::ptr_eq(
            &live.subjects(&loaded).unwrap(),
            loaded.subjects.as_ref().unwrap()
        ));
        live.begin_reload(loaded.id, (1, 1), None, Default::default());
        live.load_failed(Some(loaded.id));
        assert_eq!(
            live.subjects(&loaded).unwrap().merges.sources[0].path,
            "old"
        );
        live.load_started(Some((1, 1)));
        live.adopt_loaded(&next);
        assert!(live.rows_current());
        assert_eq!(live.subjects(&next).unwrap().merges.sources[0].path, "new");
    }

    /// A repair can change which open resources belong to the queued scenario.
    #[test]
    fn odst_dependency_repair_captures_new_resource_during_initial_load() {
        let kit = LooseKit::new("odst-repair-capture", ODST);
        let broken = r"old\ambient";
        let repaired = r"resources\ambient";
        write_scenario(&kit, &[("effect scenery", EFFECT_RESOURCE, broken)]);
        kit.write_mcc(repaired, EFFECT_RESOURCE, |_| {});

        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let resource_key = kit.open(&mut app, &format!("{repaired}.{EFFECT_RESOURCE}"));
        let scenario_key = kit.open(&mut app, "scene.scenario");
        let view =
            with_tab_state::<LevelView, _>(&app.egui_ctx, &scenario_key, |view| view.clone());
        let documents = &app.model.kits[0].parsed_tags;
        let scenario = &documents[&scenario_key];
        let old_stamp = (scenario.id, scenario.dirty.revision());
        let open = OpenDocuments {
            documents,
            root: &kit.root,
        };
        let baseline = view.0.lock().unwrap().live.initial_load_started(
            Some(old_stamp),
            Some(old_stamp),
            Some(&open),
            scenario.tag(),
            kit.game_id(),
        );
        assert!(
            baseline.is_empty(),
            "the old resource reference must not resolve"
        );

        app.fix_current_tag_dependencies();
        let documents = &app.model.kits[0].parsed_tags;
        let scenario = &documents[&scenario_key];
        let field = format!("{SPLIT_RESOURCES}/effect scenery");
        assert_eq!(
            reference_of(scenario.tag(), &field).as_deref(),
            Some(repaired),
            "{}",
            app.model.status
        );
        let repaired_stamp = (scenario.id, scenario.dirty.revision());
        assert_ne!(repaired_stamp, old_stamp);
        let resource = documents[&resource_key].share().0;
        app.fix_current_tag_dependencies(); // Already valid: no additional commit.

        let mut view = view.0.lock().unwrap();
        let revision = view
            .live
            .pop_revision()
            .expect("repair queued before the preview loaded");
        assert!(revision.before_merge);
        assert_eq!(revision.scenario_revision, repaired_stamp);
        assert_eq!(
            reference_of(&revision.scenario, &field).as_deref(),
            Some(repaired)
        );
        let [snapshot] = revision.resources.as_slice() else {
            panic!("expected the newly referenced resource")
        };
        assert_eq!(snapshot.version.group, EFFECT_RESOURCE);
        assert_eq!(snapshot.version.path, repaired);
        assert!(Arc::ptr_eq(&snapshot.tag, &resource));
        assert!(!view.live.has_queued_revisions());
    }

    /// A hidden preview sees each complete batch in order even if it has not
    /// drawn between the Replace, Undo and Redo.
    #[test]
    fn odst_replace_all_and_linked_history_capture_one_revision_each_while_hidden() {
        let kit = LooseKit::new("odst-replace-capture", ODST);
        let resources = [
            ("effect scenery", EFFECT_RESOURCE, r"resources\effects"),
            (
                "sound scenery resource",
                SOUND_RESOURCE,
                r"resources\sounds",
            ),
        ];
        let field = "names[0]/name";
        let before = ["old_sparks", "old_hum"];
        let after = ["new_sparks", "new_hum"];
        write_scenario(&kit, &resources);
        for ((_, group, path), name) in resources.into_iter().zip(before) {
            kit.write_mcc(path, group, |tag| {
                add_row(tag, "names");
                crate::core::document::apply::apply_field_edit(tag, field, name).unwrap();
            });
        }
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let scenario_key = kit.open(&mut app, "scene.scenario");
        let keys = resources.map(|(_, group, path)| kit.open(&mut app, &format!("{path}.{group}")));
        let loaded = load_level(LevelRequest {
            host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: kit.root.clone(),
            kit_root: None,
            game: kit.game_id(),
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "scene".into(),
            document: None,
            selection: None,
        })
        .unwrap();
        let stamp = |app: &Baboon| {
            let documents = &app.model.kits[0].parsed_tags;
            let scenario = &documents[&scenario_key];
            let open = OpenDocuments {
                documents,
                root: &kit.root,
            };
            let merged = merged_documents(Some(&open), Some(&loaded));
            assert_eq!(merged.len(), 2);
            level_stamp((scenario.id, scenario.dirty.revision()), &merged)
        };
        let ctx = app.egui_ctx.clone();
        let view = with_tab_state::<LevelView, _>(&ctx, &scenario_key, |view| view.clone());
        {
            let mut view = view.0.lock().unwrap();
            view.live.load_started(Some(stamp(&app)));
            view.live.adopt_loaded(&loaded);
            view.loaded = Some(Arc::clone(&loaded));
        }

        app.open_find();
        app.apply_search_command(SearchCommand::FindMode(true), &ctx);
        let mut query = app.search.find.query();
        query.within = FindWithin::OpenTags;
        query.text = "old_".into();
        app.apply_search_command(SearchCommand::FindChanged(query), &ctx);
        app.apply_search_command(SearchCommand::ReplacementChanged("new_".into()), &ctx);
        app.apply_search_command(SearchCommand::FindRunSelection, &ctx);
        assert_eq!(app.search.find.occurrences.len(), 2);
        assert!(
            keys.iter()
                .any(|key| app.model.kits[0].selected_key.as_ref() == Some(key))
        );

        app.apply_search_command(SearchCommand::Replace(true), &ctx);
        assert_eq!(app.model.status, "Replaced 2 occurrences.");
        let replaced_stamp = stamp(&app);
        app.undo_current_tag();
        assert_eq!(app.model.status, "Undo: Replace All");
        let undone_stamp = stamp(&app);
        app.redo_current_tag();
        assert_eq!(app.model.status, "Redo: Replace All");
        let redone_stamp = stamp(&app);

        let mut view = view.0.lock().unwrap();
        for (expected_stamp, expected_names) in [
            (replaced_stamp, after),
            (undone_stamp, before),
            (redone_stamp, after),
        ] {
            let revision = view
                .live
                .pop_revision()
                .expect("one queued revision per coordinated edit");
            assert!(!revision.before_merge);
            assert_eq!(revision.stamp, expected_stamp);
            assert_eq!(revision.resources.len(), 2);
            for ((_, group, path), name) in resources.into_iter().zip(expected_names) {
                let snapshot = revision
                    .resources
                    .iter()
                    .find(|resource| {
                        resource.version.group == group && resource.version.path == path
                    })
                    .expect("each revision captures both resource documents");
                let value = snapshot
                    .tag
                    .root()
                    .field_path(field)
                    .unwrap()
                    .value()
                    .unwrap();
                assert!(
                    matches!(&value, TagFieldData::String(actual) if actual == name),
                    "{path}: {value:?}"
                );
            }
        }
        assert!(
            !view.live.has_queued_revisions(),
            "no intermediate per-document commits"
        );
    }
}
