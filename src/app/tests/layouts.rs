use super::*;

/// Click the warning badge a tag on another layout carries on its header
/// icon: its "!" is the only one painted, and the header holds no notice
/// text, which would push the keyword bar along. The layout check runs on a
/// worker, so the badge is waited for rather than given a set number of
/// frames: a busy CI machine can take longer.
pub(super) fn click_layout_badge(h: &mut Harness) {
    frames_until(h, "the layout badge", |h| h.painted.iter().any(|text| text == "!"));
    let marks = h.painted.iter().filter(|text| *text == "!").count();
    assert_eq!(marks, 1, "the layout badge isn't painted once: {:?}", h.painted);
    assert!(!h.painted.iter().any(|text| text.contains(" layout: ")), "{:?}", h.painted);
    h.click("!", 0);
    h.idle(4);
}

/// A tag saved with an older layout carries a badge on its header icon,
/// and the badge opens a window listing what changed. The shipped Reach
/// `sound_mix` predates its "default transmission settings".
#[test]
fn an_older_layout_is_noted_in_the_header_and_explained_on_click() {
    let path = crate::core::test_kits::hrek_tags().join("sound/sound_mix.sound_mix");
    if !path.is_file() {
        eprintln!("skipping: {} not present", path.display());
        return;
    }
    let mut h = Harness::new();
    let display = "sound\\sound_mix.sound_mix";
    let entry = TagEntry {
        key: fixture::entry_key(display),
        display_path: display.to_owned(),
        group_tag: u32::from_be_bytes(*b"snmx"),
        group_name: Some("sound_mix".into()),
        location: TagEntryLocation::LooseFile(display.into()),
    };
    fixture::install_kit_for_game(&mut h.app, vec![entry], "haloreach_mcc");
    fixture::open_document(&mut h.app, display, blam_tags::TagFile::read(&path).unwrap());
    h.idle(4);
    assert!(!h.painted.iter().any(|text| text.contains("default transmission settings")));
    click_layout_badge(&mut h);
    assert!(
        h.painted.iter().any(|text| text.contains("+ default transmission settings")),
        "the window doesn't list the added struct: {:?}",
        h.painted
    );
    // Drawn as the editor draws it, at its defaults: the struct's own
    // fields, sliders among them.
    assert!(
        h.painted.iter().any(|text| text == "cutoff frequency"),
        "the added struct isn't drawn as the editor draws it: {:?}",
        h.painted
    );
}

/// The badge moves nothing in the header: the keyword bar sits where it
/// does for the same tag on the current layout.
#[test]
fn the_layout_badge_leaves_the_header_where_it_was() {
    let path = crate::core::test_kits::hrek_tags().join("sound/sound_mix.sound_mix");
    if !path.is_file() {
        eprintln!("skipping: {} not present", path.display());
        return;
    }
    let keywords_at = |tag: blam_tags::TagFile| {
        let mut h = Harness::new();
        let display = "sound\\sound_mix.sound_mix";
        let entry = TagEntry {
            key: fixture::entry_key(display),
            display_path: display.to_owned(),
            group_tag: u32::from_be_bytes(*b"snmx"),
            group_name: Some("sound_mix".into()),
            location: TagEntryLocation::LooseFile(display.into()),
        };
        fixture::install_kit_for_game(&mut h.app, vec![entry], "haloreach_mcc");
        fixture::open_document(&mut h.app, display, tag);
        h.idle(4);
        let badged = h.painted.iter().any(|text| text == "!");
        let at = h
            .painted_rects
            .iter()
            .find(|(text, _)| text == "Keywords:")
            .map(|(_, rect)| rect.min)
            .expect("the keyword bar is painted");
        (badged, at)
    };
    let (current_badged, current) = keywords_at(fixture::new_tag_for("haloreach_mcc", "sound_mix"));
    let (shipped_badged, shipped) = keywords_at(blam_tags::TagFile::read(&path).unwrap());
    assert!(!current_badged && shipped_badged, "only the shipped tag carries the badge");
    assert_eq!(current, shipped, "the badge moved the keyword bar");
}

/// A field only the tag has is drawn in the window with the tag's own
/// value. Reach's object struct dropped "hud text message index", which
/// shipped crates still carry.
#[test]
fn a_field_the_definitions_dropped_is_drawn_with_the_tags_value() {
    let display = "objects\\cex\\cex_ff_halo\\crates\\cov_man_cannon\\ff_man_cannon_forge_heavy.crate";
    let path = crate::core::test_kits::hrek_tags().join(tag_path::to_relative(display));
    if !path.is_file() {
        eprintln!("skipping: {} not present", path.display());
        return;
    }
    let tag = blam_tags::TagFile::read(&path).unwrap();
    let value = tag
        .root()
        .field_path("object/hud text message index")
        .and_then(|field| field.value())
        .map(|value| format!("{value:?}"))
        .expect("the crate carries its hud text message index");
    let mut h = Harness::new();
    let entry = TagEntry {
        key: fixture::entry_key(display),
        display_path: display.to_owned(),
        group_tag: u32::from_be_bytes(*b"bloc"),
        group_name: Some("crate".into()),
        location: TagEntryLocation::LooseFile(display.into()),
    };
    fixture::install_kit_for_game(&mut h.app, vec![entry], "haloreach_mcc");
    fixture::open_document(&mut h.app, display, tag);
    h.idle(4);
    // The tag's own editor may draw the field too; the window adds one.
    let labels = |h: &Harness| h.painted.iter().filter(|text| *text == "hud text message index").count();
    let before = labels(&h);
    click_layout_badge(&mut h);
    assert!(
        h.painted.iter().any(|text| text.starts_with("− hud text message index")),
        "{:?}",
        h.painted
    );
    assert_eq!(
        labels(&h),
        before + 1,
        "the dropped field ({value}) isn't drawn as the editor draws it: {:?}",
        h.painted
    );
}
