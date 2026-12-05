use super::*;

#[test]
fn material_damage_section_uses_named_sections_and_tracks_block_edits() {
    assert_model_damage_section_references(false);
}

#[test]
fn target_damage_section_uses_named_sections_and_tracks_block_edits() {
    assert_model_damage_section_references(true);
}

fn assert_model_damage_section_references(is_target: bool) {
    use crate::core::document::apply::{apply_field_edit, apply_one_block_op_with_targets};
    use crate::core::document::ops::{BlockOp, BlockOpKind};
    for game in ["halo2_mcc", "halo3_mcc", "halo3odst_mcc", "haloreach_mcc", "halo4_mcc", "halo2amp_mcc", "haloce_evolved"] {
        let targets = blam_tags::index_targets::IndexTargets::load(crate::core::bundled::locate_definitions_root().join(game)).unwrap();
        let mut tag = TagFile::new(crate::app::test_definition_path(&format!("{game}/model.json"))).unwrap();
        let modern = tag.root().field_path("model materials").is_some();
        let references = match (is_target, modern) {
            (true, true) => "model targets",
            (true, false) => "targets",
            (false, true) => "model materials",
            (false, false) => "materials",
        };
        let sections = if modern { "damage info/damage sections" } else { "new damage info[0]/damage sections" };
        let op = |tag: &mut TagFile, path: &str, kind| {
            apply_one_block_op_with_targets(tag, &BlockOp { path: path.into(), kind }, &targets).unwrap();
        };
        if !modern { op(&mut tag, "new damage info", BlockOpKind::Add); }
        op(&mut tag, references, BlockOpKind::Add);
        for (index, name) in ["body", "shield"].iter().enumerate() {
            op(&mut tag, sections, BlockOpKind::Add);
            apply_field_edit(&mut tag, &format!("{sections}[{index}]/name"), name).unwrap();
        }
        let holder_path = format!("{references}[0]");
        let field_path = format!("{holder_path}/damage section");
        apply_field_edit(&mut tag, &field_path, "1").unwrap();
        let bytes = tag.write_to_bytes().unwrap();
        for mut tag in [tag, TagFile::read_from_bytes(&bytes).unwrap()] {
            let root = tag.root();
            let holder = root.descend(&holder_path).unwrap();
            let field = holder.field_path("damage section").unwrap();
            let target = block_index_target_options(&holder, &field, Some(root), &holder_path, &targets)
                .unwrap_or_else(|| panic!("{game}: {references} damage section needs a named picker"));
            assert_eq!(target.len, 2, "{game}");
            let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
            assert!(labels[0].contains("body") && labels[1].contains("shield"), "{game}: {labels:?}");
            let value = |tag: &TagFile| match tag.root().field_path(&field_path).unwrap().value().unwrap() {
                TagFieldData::CustomShortBlockIndex(v) | TagFieldData::ShortBlockIndex(v) => v,
                other => panic!("unexpected index: {other:?}"),
            };
            op(&mut tag, sections, BlockOpKind::Insert(0));
            assert_eq!(value(&tag), 2, "{game}");
            op(&mut tag, sections, BlockOpKind::Reorder { order: vec![2, 0, 1] });
            assert_eq!(value(&tag), 0, "{game}");
            op(&mut tag, sections, BlockOpKind::Delete(0));
            assert_eq!(value(&tag), -1, "{game}");
        }
    }
}

#[test]
fn installed_models_resolve_material_and_target_damage_section_pickers() {
    let definitions = crate::core::bundled::locate_definitions_root();
    for (game, rel) in [
        ("halo2_mcc", "objects/characters/brute/brute.model"),
        ("halo3_mcc", "objects/characters/masterchief/masterchief.model"),
        ("halo3odst_mcc", "objects/characters/brute/brute.model"),
        ("haloreach_mcc", "objects/characters/spartan_jorge/spartan_jorge.model"),
        ("halo2amp_mcc", "objects/characters/storm_masterchief/storm_masterchief.model"),
    ] {
        let targets = blam_tags::index_targets::IndexTargets::load(definitions.join(game)).unwrap();
        let path = std::path::PathBuf::from(crate::core::test_kits::tag_path(game, rel));
        if !path.exists() { crate::core::test_kits::skip_missing_kit_file(game, &path); continue; }
        let tag = crate::core::source::read_tag_at_path(&path, GameId::from_id(game), Some(&definitions), u32::from_be_bytes(*b"hlmt")).unwrap();
        let root = tag.root();
        let modern = root.field_path("model materials").is_some();
        for holder_path in if modern {
            ["model materials[0]", "model targets[0]"]
        } else {
            ["materials[0]", "targets[0]"]
        } {
            let holder = root.descend(holder_path).expect("model has materials and targets");
            let field = holder.field_path("damage section").unwrap();
            let target = block_index_target_options(&holder, &field, Some(root), holder_path, &targets)
                .unwrap_or_else(|| panic!("{game}: {holder_path} must resolve damage sections"));
            let sections = root.field_path(&target.path).unwrap().as_block().unwrap();
            assert!(target.len > 0, "{game}");
            let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
            eprintln!("{game}: {} -> {labels:?}", target.path);
            for (index, label) in labels.iter().enumerate() {
                let name = sections.element(index).unwrap().read_string_id("name").unwrap();
                assert!(!name.is_empty());
                assert!(label.contains(&name), "{game}: {label:?} should identify {name:?}");
            }
        }
    }
}

#[test]
fn indirect_damage_section_uses_named_sections_and_tracks_block_edits() {
    use crate::core::document::apply::{apply_field_edit, apply_one_block_op_with_targets};
    use crate::core::document::ops::{BlockOp, BlockOpKind};
    for game in ["halo2_mcc", "halo3_mcc", "halo3odst_mcc"] {
        let targets = blam_tags::index_targets::IndexTargets::load(crate::core::bundled::locate_definitions_root().join(game)).unwrap();
        let mut tag = TagFile::new(crate::app::test_definition_path(&format!("{game}/model.json"))).unwrap();
        let op = |tag: &mut TagFile, path: &str, kind| {
            apply_one_block_op_with_targets(tag, &BlockOp { path: path.into(), kind }, &targets).unwrap();
        };
        op(&mut tag, "new damage info", BlockOpKind::Add);
        let sections = "new damage info[0]/damage sections";
        for name in ["body", "shield"] {
            op(&mut tag, sections, BlockOpKind::Add);
            let index = tag.root().field_path(sections).unwrap().as_block().unwrap().len() - 1;
            apply_field_edit(&mut tag, &format!("{sections}[{index}]/name"), name).unwrap();
        }
        let field_path = "new damage info[0]/indirect damage section";
        apply_field_edit(&mut tag, field_path, "1").unwrap();
        // Embedded layouts retain custom index types, too. The picker
        // must work without changing those types or serializing metadata.
        let bytes = tag.write_to_bytes().unwrap();
        for mut tag in [tag, TagFile::read_from_bytes(&bytes).unwrap()] {
            let root = tag.root();
            let holder = root.descend("new damage info[0]").unwrap();
            let field = holder.field_path("indirect damage section").unwrap();
            assert_eq!(field.field_type(), blam_tags::TagFieldType::CustomShortBlockIndex);
            let target = block_index_target_options(&holder, &field, Some(root), "new damage info[0]", &targets)
                .unwrap_or_else(|| panic!("{game}: indirect damage section needs a named picker"));
            assert_eq!(target.len, 2);
            assert_eq!(root.field_path(&target.path).unwrap().as_block().unwrap().definition().name(), "global_damage_section_block");
            let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
            assert!(labels[0].contains("body") && labels[1].contains("shield"), "{game}: {labels:?}");
            op(&mut tag, sections, BlockOpKind::Insert(0));
            assert!(matches!(tag.root().field_path(field_path).unwrap().value(), Some(TagFieldData::CustomShortBlockIndex(2))));
            op(&mut tag, sections, BlockOpKind::Reorder { order: vec![2, 0, 1] });
            assert!(matches!(tag.root().field_path(field_path).unwrap().value(), Some(TagFieldData::CustomShortBlockIndex(0))));
            op(&mut tag, sections, BlockOpKind::Delete(0));
            assert!(matches!(tag.root().field_path(field_path).unwrap().value(), Some(TagFieldData::CustomShortBlockIndex(-1))));
        }
    }
}

#[test]
fn installed_models_resolve_their_indirect_damage_section_picker() {
    let definitions = crate::core::bundled::locate_definitions_root();
    for (game, rel) in [
        ("halo2_mcc", "objects/characters/brute/brute.model"),
        ("halo3_mcc", "objects/characters/masterchief/masterchief.model"),
        ("halo3odst_mcc", "objects/characters/brute/brute.model"),
    ] {
        let targets = blam_tags::index_targets::IndexTargets::load(definitions.join(game)).unwrap();
        let path = std::path::PathBuf::from(crate::core::test_kits::tag_path(game, rel));
        if !path.exists() { crate::core::test_kits::skip_missing_kit_file(game, &path); continue; }
        let tag = crate::core::source::read_tag_at_path(&path, GameId::from_id(game), Some(&definitions), u32::from_be_bytes(*b"hlmt")).unwrap();
        let root = tag.root();
        let holder = root.descend("new damage info[0]").unwrap();
        let field = holder.field_path("indirect damage section").unwrap();
        eprintln!("{game}: {} / {}", holder.name(), field.name());
        let target = block_index_target_options(&holder, &field, Some(root), "new damage info[0]", &targets)
            .unwrap_or_else(|| panic!("{game}: saved model must resolve damage sections"));
        let sections = holder.field_path("damage sections").unwrap().as_block().unwrap();
        assert_eq!(target.len, sections.len());
        assert!(target.len > 0);
        let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
        eprintln!("{game}: {labels:?}");
        for (index, label) in labels.iter().enumerate() {
            let name = sections.element(index).unwrap().read_string_id("name").unwrap();
            assert!(!name.is_empty());
            assert!(label.contains(&name), "{game}: {label:?} should identify {name:?}");
        }
    }
}

#[test]
fn block_index_target_uses_the_renderers_exact_widget_path() {
    let tag = TagFile::new(crate::app::test_definition_path(
        "haloreach_mcc/test_tag.json",
    ))
    .unwrap();
    let root = tag.root();
    let index = root
        .fields_all()
        .find(|field| field.name() == "short block index")
        .unwrap();
    let target = block_index_target_options(&root, &index, Some(root), "", &Default::default())
        .unwrap()
        .path;

    assert!(target.contains('#'), "target should carry an exact ordinal");
    assert!(
        root.field_path(&target).is_some(),
        "target path should resolve exactly"
    );
}

/// Reproduction probe for "a tag added to the scenario vehicle palette does
/// not appear in the vehicles block's dropdown until save + reopen".
/// Runs the same add-then-set-reference flow on every editing kit present.
#[test]
fn palette_addition_reaches_the_block_index_dropdown() {
    let cases = [
        ("halo3_mcc", "levels/multi/riverworld/riverworld.scenario"),
        ("haloreach_mcc", "levels/multi/35_island/35_island.scenario"),
        (
            "halo2_mcc",
            "scenarios/solo/05a_deltaapproach/05a_deltaapproach.scenario",
        ),
        ("haloce_mcc", "levels/d40/d40.scenario"),
    ];
    let defs_root = crate::core::bundled::locate_definitions_root();
    let defs = defs_root.as_path();
    let names = crate::core::format::TagNameIndex::default();
    let group = u32::from_be_bytes(*b"scnr");
    let mut failures = Vec::new();

    for (game, rel) in cases {
        let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(game, "")).join(rel);
        if !tag_path.exists() {
            crate::core::test_kits::skip_missing_kit_file(game, &tag_path);
            continue;
        }
        let Ok(mut tag) =
            crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
        else {
            eprintln!("skip {game}: could not read scenario");
            continue;
        };
        // The rules the app resolves with, not an empty table that
        // leaves every annotated field to its declared fallback.
        let targets = blam_tags::index_targets::IndexTargets::load(defs.join(game)).unwrap();

        // The dropdown a `vehicles` element's block-index field would show.
        let options = |tag: &blam_tags::TagFile| -> Option<Vec<String>> {
            let root = tag.root();
            for field in root.fields_all() {
                if let Some(block) = field.as_block()
                    && field.name() == "vehicles"
                    && let Some(element) = block.element(0)
                {
                    for sub in element.fields_all() {
                        if sub.definition().block_index_target().is_some()
                            && let Some(target) = block_index_target_options(
                                &element,
                                &sub,
                                Some(root),
                                "vehicles[0]", &targets)
                            && target.path.contains("palette")
                        {
                            return Some(block_index_target_labels(
                                Some(root),
                                &target,
                                &names,
                            ));
                        }
                    }
                }
            }
            None
        };
        let palette_len = |tag: &blam_tags::TagFile| -> Option<usize> {
            tag.root().fields_all().find_map(|field| {
                (field.name() == "vehicle palette")
                    .then(|| field.as_block().map(|block| block.len()))
                    .flatten()
            })
        };

        let Some(before) = options(&tag) else {
            eprintln!("skip {game}: no vehicles block-index field resolved");
            continue;
        };
        let before_len = palette_len(&tag).unwrap_or(0);
        let mut dirty = Dirty::default();
        let status = crate::core::document::apply::apply_block_ops(
            &mut tag,
            vec![BlockOp {
                path: "vehicle palette".to_owned(),
                kind: BlockOpKind::Add,
            }],
            &mut dirty,
        );
        let after_len = palette_len(&tag).unwrap_or(0);
        let after = options(&tag).unwrap_or_default();
        eprintln!(
            "{game}: palette {before_len} -> {after_len}, dropdown {} -> {} ({status:?})",
            before.len(),
            after.len()
        );
        if after_len != before_len + 1 {
            failures.push(format!("{game}: palette did not grow"));
            continue;
        }
        if after.len() != before.len() + 1 {
            failures.push(format!(
                "{game}: dropdown stayed at {} option(s) after the palette grew to {after_len}",
                after.len()
            ));
            continue;
        }
        // And the label follows the reference the user then sets.
        let edit = PendingFieldEdit {
            path: format!("vehicle palette[{before_len}]/name"),
            input: "objects/vehicles/warthog/warthog.vehicle".to_owned(),
        };
        let applied =
            crate::core::document::apply::apply_pending_edits(&mut tag, vec![edit], &mut dirty, GameId::from_id(game));
        let labelled = options(&tag).unwrap_or_default();
        let last = labelled.last().cloned().unwrap_or_default();
        eprintln!("{game}: new label {last:?} ({:?})", applied.status);
        if !last.contains("warthog") {
            failures.push(format!(
                "{game}: label did not pick up the reference: {last:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Every block-index field in a tag, at every depth, with the struct path
/// the app itself would render it under (`name#ordinal` segments) -- so the
/// ancestor walk in `block_index_target_options` is exercised through
/// `root.descend`, not just the root-level shortcut.
fn collect_block_index_fields(
    st: &blam_tags::TagStruct<'_>,
    path: &str,
    out: &mut Vec<String>,
    depth: usize,
) {
    if depth > 6 || out.len() > 400 {
        return;
    }
    for field in st.fields_all() {
        let field_path = crate::core::document::value::append_field_path_for(path, &field);
        if field.definition().block_index_target().is_some() {
            out.push(path.to_owned());
        }
        if let Some(block) = field.as_block()
            && !block.is_empty()
            && let Some(element) = block.element(0)
        {
            let element_path = format!("{field_path}[0]");
            collect_block_index_fields(&element, &element_path, out, depth + 1);
        }
    }
}

/// The general form of Crisp's report: for a block-index field anywhere in
/// a tag, adding an element to the block it targets must be offered by the
/// dropdown immediately, with no save and reopen.
#[test]
fn adding_to_a_targeted_block_reaches_its_dropdown_at_every_depth() {
    let defs_root = crate::core::bundled::locate_definitions_root();
    let defs = defs_root.as_path();
    let cases = [
        (
            "halo3_mcc",
            "levels/multi/riverworld/riverworld.scenario",
            *b"scnr",
        ),
        (
            "haloreach_mcc",
            "levels/multi/35_island/35_island.scenario",
            *b"scnr",
        ),
    ];
    let mut failures = Vec::new();
    let mut checked = 0usize;

    for (game, rel, group_bytes) in cases {
        let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(game, "")).join(rel);
        if !tag_path.exists() {
            crate::core::test_kits::skip_missing_kit_file(game, &tag_path);
            continue;
        }
        let group = u32::from_be_bytes(group_bytes);
        let Ok(tag) = crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
        else {
            eprintln!("skip {game}: unreadable");
            continue;
        };
        // The rules the app resolves with (see the palette test).
        let targets = blam_tags::index_targets::IndexTargets::load(defs.join(game)).unwrap();
        let mut struct_paths = Vec::new();
        collect_block_index_fields(&tag.root(), "", &mut struct_paths, 0);
        struct_paths.sort();
        struct_paths.dedup();
        eprintln!(
            "{game}: {} struct(s) holding block-index fields",
            struct_paths.len()
        );

        for struct_path in struct_paths.iter().take(40) {
            // Re-read per case: each one mutates the tag.
            let Ok(mut tag) =
                crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
            else {
                continue;
            };
            let resolve = |tag: &blam_tags::TagFile| -> Option<(String, usize)> {
                let root = tag.root();
                let st = if struct_path.is_empty() {
                    root
                } else {
                    root.descend(struct_path)?
                };
                for field in st.fields_all() {
                    if field.definition().block_index_target().is_some()
                        && let Some(target) =
                            block_index_target_options(&st, &field, Some(root), struct_path, &targets)
                    {
                        return Some((target.path, target.len));
                    }
                }
                None
            };
            let Some((target, before)) = resolve(&tag) else {
                continue;
            };
            let mut dirty = Dirty::default();
            let status = crate::core::document::apply::apply_block_ops(
                &mut tag,
                vec![BlockOp {
                    path: target.clone(),
                    kind: BlockOpKind::Add,
                }],
                &mut dirty,
            );
            if status.as_deref().is_some_and(|s| s.contains("failed")) {
                eprintln!("  {struct_path:?} -> {target:?}: add failed: {status:?}");
                continue;
            }
            let after = resolve(&tag).map(|(_, n)| n).unwrap_or(0);
            checked += 1;
            if after != before + 1 {
                failures.push(format!(
                    "{game} {struct_path:?} -> target {target:?}: {before} option(s) before, \
                     {after} after adding an element (expected {})",
                    before + 1
                ));
            }
        }
    }
    eprintln!("checked {checked} block-index field(s)");
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A closed block-index dropdown builds the label it shows, not one per
/// element of its target block. Every block-index field on screen used to
/// build all of them every frame, so a frame's labels grew with the size
/// of every block an index pointed into.
#[test]
fn closed_block_index_dropdowns_do_not_label_every_target_element() {
    let mut tag = TagFile::new(crate::app::test_definition_path(
        "haloreach_mcc/test_tag.json",
    ))
    .unwrap();
    let target = {
        let root = tag.root();
        let index = root
            .fields_all()
            .find(|field| field.name() == "short block index")
            .unwrap();
        block_index_target_options(&root, &index, Some(root), "", &Default::default())
            .expect("the test tag's block index resolves")
            .path
    };
    let grow = |tag: &mut TagFile, by: usize| {
        for _ in 0..by {
            crate::core::document::apply::apply_block_ops(
                tag,
                vec![BlockOp {
                    path: target.clone(),
                    kind: BlockOpKind::Add,
                }],
                &mut Dirty::default(),
            );
        }
    };
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let definitions_root = crate::core::bundled::locate_definitions_root();
    let labels_for_one_frame = |tag: &TagFile| {
        DROPDOWN_LABELS_BUILT.with(|count| count.set(0));
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            // With the tag's root, as the app draws it: the block-index
            // row labels through the labeller only when it has one.
            let mut sinks = crate::app::editor::state::EditSinks::default();
            let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
            edit.root = Some(tag.root());
            edit.group_tag = tag.header.group_tag;
            edit.game = Some(GameId::HaloReach);
            edit.definitions_root = Some(definitions_root.as_path());
            edit.editable = true;
            edit.expert_mode = true;
            egui::CentralPanel::default().show(ui, |ui| {
                draw_fields_with_docs(
                    ui,
                    &tag.root(),
                    FieldScope { depth: 0, path_prefix: "" },
                    &mut edit,
                    None,
                );
            });
        });
        DROPDOWN_LABELS_BUILT.with(std::cell::Cell::get)
    };

    grow(&mut tag, 8);
    crate::core::document::apply::apply_field_edit(&mut tag, "short block index", "2").unwrap();
    let small = labels_for_one_frame(&tag);
    grow(&mut tag, 32);
    let large = labels_for_one_frame(&tag);

    assert!(small > 0, "the closed dropdown labels its own value, so the counter is live");
    assert_eq!(
        small, large,
        "a frame built {small} labels over 8 target elements and {large} over 40"
    );
}

#[test]
fn a_block_index_past_its_block_shows_its_number_not_none() {
    assert_eq!(unresolved_block_index_text(-1), "<none>");
    assert_eq!(unresolved_block_index_text(7), "7. (out of range)");
}
