use super::*;

/// Block headers and block-index dropdowns show the game's own editor
/// label (blam-tags `element_label`) with Baboon's `N. ` prefix, not
/// Baboon's content guess. The prefix isn't doubled on the editor's own
/// `"N. <struct>"` fallback, and a Halo 2 entry is found because the
/// labeller passes the tag's group.
#[test]
fn block_labels_come_from_the_games_editor() {
    let defs = crate::core::bundled::locate_definitions_root();
    let names = TagNameIndex::default();
    let h3 = crate::core::test_kits::h3ek_tags();
    let chud = h3.join("ui/chud/globals.chud_globals_definition");
    if chud.exists() {
        let game = Some(GameId::Halo3);
        let tag = crate::core::source::read_tag_at_path(&chud, game, Some(&defs), u32::from_be_bytes(*b"chgd")).unwrap();
        let labeler = BlockLabeler::for_tag(Some(&defs), game, tag.group().tag, Some(tag.root()), &names);
        let skins = tag.root().field_path("skins").unwrap().as_block().unwrap();
        assert_eq!(labeler.label("skins", skins, 1), "1. dervish");
        let jungle = crate::core::source::read_tag_at_path(
            &h3.join("levels/solo/010_jungle/010_jungle.scenario"), game, Some(&defs), u32::from_be_bytes(*b"scnr")).unwrap();
        let labeler = BlockLabeler::for_tag(Some(&defs), game, jungle.group().tag, Some(jungle.root()), &names);
        let pvs = jungle.root().field_path("zone set pvs").unwrap().as_block().unwrap();
        assert_eq!(labeler.label("zone set pvs", pvs, 0), "0. scenario_zone_set_pvs_block");
    } else {
        crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &chud);
    }
    let h2 = crate::core::test_kits::h2ek_tags();
    let delta = h2.join("scenarios/solo/08b_deltacontrol/08b_deltacontrol.scenario");
    if delta.exists() {
        let game = Some(GameId::Halo2);
        let tag = crate::core::source::read_tag_at_path(&delta, game, Some(&defs), u32::from_be_bytes(*b"scnr")).unwrap();
        let labeler = BlockLabeler::for_tag(Some(&defs), game, tag.group().tag, Some(tag.root()), &names);
        let controls = tag.root().field_path("controls").unwrap().as_block().unwrap();
        assert_eq!(labeler.label("controls", controls, 0), "0. s8_hunter_door_switch dcr_holo_switch");
    } else {
        crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &delta);
    }
}

/// "your momma" and "more damn nodes" are Bungie's joke names for structs that only group
/// a few fields (a unit's boarding melee and gun node): their fields show where they sit,
/// with no header.
#[test]
fn joke_named_structs_show_their_fields_without_a_header() {
    let definitions = crate::core::bundled::locate_definitions_root();
    // Halo 2 kits differ in where they keep the brute: `objects/characters/brute` in some,
    // under `covenant` in others.
    for (game, rels) in [
        ("halo2_mcc", &["objects/characters/brute/brute.biped", "objects/characters/covenant/brute/brute.biped"][..]),
        ("halo3_mcc", &["objects/characters/masterchief/masterchief.biped"][..]),
    ] {
        let mut paths = rels.iter().map(|rel| std::path::PathBuf::from(crate::core::test_kits::tag_path(game, rel)));
        let Some(path) = paths.clone().find(|path| path.exists()) else {
            crate::core::test_kits::skip_missing_kit_file(game, &paths.next_back().unwrap());
            continue;
        };
        let group = u32::from_be_bytes(*b"bipd");
        let tag = crate::core::source::read_tag_at_path(&path, GameId::from_id(game), Some(&definitions), group).unwrap();
        let mut sinks = crate::app::editor::state::EditSinks::default();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
        edit.game = GameId::from_id(game);
        edit.group_tag = group;
        let output = crate::app::run_ui_test(&ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 60000.0))),
            ..Default::default()
        }, |ui| {
            crate::app::editor::fields::draw_struct_fields(ui, tag.root(), 0, "", &mut edit);
        });
        let texts = crate::app::painted_texts(&output).into_iter().map(|(text, _)| text).collect::<Vec<_>>();
        for field in ["boarding melee damage", "preferred_gun_node"] {
            assert!(texts.iter().any(|text| text == field), "{game}: {field} shows: {texts:?}");
        }
        for header in ["your momma", "more damn nodes"] {
            assert!(!texts.iter().any(|text| text.eq_ignore_ascii_case(header)), "{game}: no {header} header");
        }
    }
}
