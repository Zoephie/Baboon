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
        let game = GameId::from_id("halo3_mcc");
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
        let game = GameId::from_id("halo2_mcc");
        let tag = crate::core::source::read_tag_at_path(&delta, game, Some(&defs), u32::from_be_bytes(*b"scnr")).unwrap();
        let labeler = BlockLabeler::for_tag(Some(&defs), game, tag.group().tag, Some(tag.root()), &names);
        let controls = tag.root().field_path("controls").unwrap().as_block().unwrap();
        assert_eq!(labeler.label("controls", controls, 0), "0. s8_hunter_door_switch dcr_holo_switch");
    } else {
        crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &delta);
    }
}
