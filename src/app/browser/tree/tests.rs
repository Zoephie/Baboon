use super::*;
// The tree's own ExtractKind, over the browser state's one the globs bring in.
use super::folder_menu::ExtractKind;
use crate::app::browser::BrowserSort;
use crate::app::browser::{collect_bitmap_keys, tag_json_relative_path};
use crate::core::source::{TagEntry, TagEntryLocation, TagTree};
use eframe::egui;
use std::time::Instant;

/// Every piece of text a frame painted, in paint order.
pub(super) fn painted_texts(output: &egui::FullOutput) -> Vec<String> {
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

/// A 64-byte tag file header naming `group`, enough for a folder scan to
/// list the file as that group's tag.
fn tag_header(group: [u8; 4]) -> [u8; 64] {
    let mut header = [0u8; 64];
    header[48..52].copy_from_slice(&group);
    header[60..64].copy_from_slice(b"BLAM");
    header
}

/// A path with mixed separators is shown with this system's alone.
#[test]
fn displayed_paths_use_the_platform_separator() {
    let shown = native_display_path(r"C:\kit/tags\objects/example.model");
    #[cfg(windows)]
    assert_eq!(shown, r"C:\kit\tags\objects\example.model");
    #[cfg(not(windows))]
    assert_eq!(shown, "C:/kit/tags/objects/example.model");
}

/// A reveal finds its ancestors and its target folder whatever their
/// letter case, as the current-folder highlight does.
#[test]
fn a_reveal_matches_folders_without_case() {
    let remaining = ["Objects".to_owned()];
    let reveal = Reveal { key: "Weapons", remaining: &remaining, folder: true };
    assert!(reveal.matches_node("objects"));
    assert!(!reveal.matches_node("levels"));
    let target = Reveal { key: "Weapons", remaining: &[], folder: true };
    assert!(target.is_target_folder("weapons"));
}

/// A second Collapse All does not cancel the first for folders that
/// were closed (so not drawn) when the first was made.
#[test]
fn a_later_collapse_all_keeps_an_earlier_one_pending() {
    let ctx = egui::Context::default();
    let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        begin_open_requests(ui, None);
        let objects = search_node_key(Path::new("objects"));
        let levels = search_node_key(Path::new("levels"));
        push_open_request(ui, objects, false);
        push_open_request(ui, levels, false);
        let inside = std::path::PathBuf::from("objects").join("props");
        let request = open_request_for(ui, &inside).expect("the first request still holds objects");
        assert!(!request.open);
        assert!(open_request_for(ui, Path::new("scenery")).is_none());
    });
}

fn named_entry(group: [u8; 4], name: &str) -> TagEntry {
    TagEntry { group_name: Some(name.to_owned()), ..unnamed_entry_of(group) }
}

/// A tag with no group name is not offered Reimport on its FOURCC alone:
/// `mode` is Halo CE's model as well as Halo 3's render model.
#[test]
fn reimport_needs_the_group_name() {
    assert!(!supports_tag_reimport(&unnamed_entry_of(*b"mode")));
    assert!(!supports_tag_reimport(&named_entry(*b"mode", "model")));
}

/// The single-tag Extract menu goes by the same predicates as the folder
/// counts: a bitmap known by its extension alone is counted in its
/// folder's "Extract Bitmaps (n)", so it gets its own item too.
#[test]
fn a_tag_known_by_its_extension_enables_the_extract_menu_its_folder_counts() {
    let mut bitmap = unnamed_entry_of([0; 4]);
    bitmap.display_path = r"scenery\rock\rock_diffuse.bitmap".to_owned();
    assert!(is_bitmap_tag(&bitmap));
    assert!(supports_tag_extract_menu(&bitmap, None));
    let mut include = unnamed_entry_of([0; 4]);
    include.group_name = Some("hlsl_include".to_owned());
    assert!(supports_tag_extract_menu(&include, None));
    let mut neither = unnamed_entry_of([0; 4]);
    neither.display_path = r"scenery\rock\rock.effect".to_owned();
    assert!(!supports_tag_extract_menu(&neither, None));
}

/// Extract animations and Extract import info are offered only on tags
/// the extractors accept: never a render model for animations, never
/// Halo CE geometry for import info.
#[test]
fn extract_items_are_offered_only_where_they_can_succeed() {
    let reach = Some(GameId::HaloReach);
    assert!(supports_animation_extraction(&named_entry(*b"jmad", "model_animation_graph"), reach));
    assert!(supports_animation_extraction(&named_entry(*b"hlmt", "model"), reach));
    assert!(!supports_animation_extraction(&named_entry(*b"mode", "render_model"), reach));
    assert!(!supports_animation_extraction(&named_entry(*b"mode", "model"), Some(GameId::HaloCe)));
    // The extractor follows an object's model to its graph, so objects
    // are offered it; a non-object without a graph is not.
    assert!(supports_animation_extraction(&named_entry(*b"bipd", "biped"), reach));
    assert!(supports_animation_extraction(&named_entry(*b"weap", "weapon"), reach));
    assert!(!supports_animation_extraction(&named_entry(*b"effe", "effect"), reach));
    assert!(supports_tag_import_info_extraction(&named_entry(*b"mode", "render_model")));
    assert!(supports_tag_import_info_extraction(&named_entry(*b"phmo", "physics_model")));
    assert!(!supports_tag_import_info_extraction(&named_entry(*b"mod2", "gbxmodel")));
    assert!(!supports_tag_import_info_extraction(&named_entry(*b"mode", "model")));
    assert!(!supports_tag_import_info_extraction(&named_entry(*b"coll", "model_collision_geometry")));
}

/// A folder block's layout key changes with the source generation, so a
/// rebuilt tree that lands at the same addresses with the same counts
/// does not reuse a height cached for the old one.
#[test]
fn a_folder_layout_key_changes_with_the_source_generation() {
    let node = crate::core::source::TagTreeNode::default();
    let entries: Vec<TagEntry> = Vec::new();
    let ctx = egui::Context::default();
    let mut hashes = Vec::new();
    for generation in [1, 1, 2] {
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            note_tree_generation(ui, generation);
            hashes.push(
                FolderLayoutKey {
                    node: &node,
                    entries: &entries,
                    filter: "",
                    opening: 0,
                    folders_before_tags: false,
                    groups_mode: false,
                }
                .hash(ui),
            );
        });
    }
    assert_eq!(hashes[0], hashes[1], "the same tree keeps its key");
    assert_ne!(hashes[1], hashes[2], "a rebuild gets a new key");
}

/// A row too narrow for even its name shows the name alone: a `…\`
/// prefix would take room from the part that has to stay readable. A
/// wide row still leads with the path.
#[test]
fn a_name_wider_than_its_row_gets_no_path_prefix() {
    let ctx = egui::Context::default();
    let mut narrow = String::new();
    let mut wide = String::new();
    let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        let font = egui::FontId::proportional(14.0);
        let name = "an_extremely_long_tag_name_that_cannot_fit";
        narrow = path_and_name_job(ui, Some("objects\\props"), name, font.clone(), Color32::WHITE, 20.0).text;
        wide = path_and_name_job(ui, Some("objects\\props"), name, font, Color32::WHITE, 4000.0).text;
    });
    assert_eq!(narrow, "an_extremely_long_tag_name_that_cannot_fit");
    assert_eq!(wide, "objects\\props\\an_extremely_long_tag_name_that_cannot_fit");
}
use super::{
    Reveal, TREE_ROW_TOPS, TREE_ROWS_LAID_OUT, TREE_SKIPS_ROWS, draw_tree, draw_tree_lazy,
};

fn test_opening(default_open: bool, force_open: bool) -> HeaderOpening<'static> {
    HeaderOpening { default_open, force_open, path: Path::new(""), search: None }
}


fn extract_labels(
    complete: bool,
    scanning: bool,
    entries: &[TagEntry],
    keys: ExtractKeyLists,
) -> Vec<String> {
    let keys = ExtractableKeys {
        container: keys.0,
        bitmap: keys.1,
        sound: keys.2,
        material_shader: keys.3,
        hlsl_include: keys.4,
    };
    let ctx = egui::Context::default();
    let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            set_browser_loose_source(ui, true);
            set_browser_entries_scanning(ui, scanning);
            set_operation_entries(ui, KitId(1), 1, entries, false, complete);
            let mut source = Extractables::Collected { entries, keys: keys.clone() };
            let counts = source.counts();
            folder_extract_contents(
                ui,
                &mut source,
                &counts,
                "Selected Items",
                false,
            );
        });
    });
    painted_texts(&output)
}

/// One entry of the fixture below, loose on disk.
fn fixture_entry(path: &str, group_tag: u32) -> TagEntry {
    TagEntry {
        key: format!("file:{path}"),
        display_path: path.to_owned(),
        group_tag,
        group_name: None,
        location: TagEntryLocation::LooseFile(PathBuf::from(format!("/ek/tags/{path}"))),
    }
}

/// The Extract menu's fixture: a folder with direct children and a nested one, a
/// container copy, a bitmap outside the folder, sounds of both kinds, a material shader
/// and an HLSL include.
fn extract_fixture() -> Vec<TagEntry> {
    let bitm = u32::from_be_bytes(*b"bitm");
    let snd = u32::from_be_bytes(*b"snd!");
    let mut entries = vec![
        fixture_entry(r"ui\a.bitmap", bitm),
        fixture_entry(r"ui\nested\b.bitmap", bitm),
        fixture_entry(r"ui\sound\dialog\s.sound", snd),
        fixture_entry(r"ui\sfx.sound", snd),
        fixture_entry(r"ui\m.material_shader", u32::from_be_bytes(*b"msdf")),
        fixture_entry(r"ui\i.hlsl", u32::from_be_bytes(*b"hlsl")),
        fixture_entry(r"other\c.bitmap", bitm),
    ];
    entries[0].group_name = Some("bitmap".to_owned());
    entries.push(TagEntry {
        location: TagEntryLocation::Container {
            container: 0,
            rel_path: r"tags\ui\a-bitm.ubulk".to_owned(),
        },
        ..fixture_entry(r"ui\a.bitmap", bitm)
    });
    entries
}

/// The Extract submenu lists counts, so drawing it should not build a single key: the
/// keys are for whichever one item is clicked. A loose source's menu used to collect all
/// five lists -- a `String` clone per match -- on every frame the *folder's* menu was
/// open, whether or not Extract was ever reached, and in Groups mode it cloned every
/// whole entry of the group before filtering (the audit's WP04c-01).
#[test]
fn an_open_extract_menu_builds_no_keys_until_an_item_is_clicked() {
    let entries = extract_fixture();
    let scan = ExtractScan {
        entries: &entries,
        folder: Path::new("ui"),
        group: None,
        include_container_tags: true,
    };
    let clones = || extract_key_clones();
    let splits = || crate::core::source::folder_splits();

    // What the one-call collector found, which is what the submenu has to ship.
    let reference = scan.all_keys();
    let before = clones();
    let counts = scan.counts();
    assert_eq!(
        clones(),
        before,
        "counting the folder built {} keys for a submenu that shows numbers",
        clones() - before
    );
    assert_eq!(counts.container, reference.container.len());
    assert_eq!(counts.bitmap, reference.bitmap.len());
    assert_eq!(counts.sound, reference.sound.len());
    assert_eq!(counts.material_shader, reference.material_shader.len());
    assert_eq!(counts.hlsl_include, reference.hlsl_include.len());
    assert!(
        counts.localized_sounds && counts.shared_sounds,
        "the fixture holds a dialogue sound and a shared one: {:?} {:?}",
        counts.localized_sounds,
        counts.shared_sounds
    );

    // Twenty frames of the submenu: one folder split each, and no keys.
    let (before_splits, before_clones) = (splits(), clones());
    for _ in 0..20 {
        scan.counts();
    }
    assert_eq!(
        splits() - before_splits,
        20,
        "twenty passes split the folder path {} times",
        splits() - before_splits
    );
    assert_eq!(clones(), before_clones, "a counting pass built keys");

    // A click builds exactly the one kind it ships.
    for kind in ExtractKind::ALL {
        let before = clones();
        let keys = scan.keys(kind);
        let reference = match kind {
            ExtractKind::ContainerTags => &reference.container,
            ExtractKind::Bitmaps => &reference.bitmap,
            ExtractKind::Sounds => &reference.sound,
            ExtractKind::MaterialShaders => &reference.material_shader,
            ExtractKind::HlslIncludes => &reference.hlsl_include,
        };
        assert_eq!(&keys, reference, "{kind:?} ships what the collector found");
        assert_eq!(
            clones() - before,
            keys.len(),
            "collecting {kind:?} built {} keys to hand out {}",
            clones() - before,
            keys.len()
        );
    }
}

/// Groups mode compares a node's type label per catalogue entry: the same entries as
/// comparing built labels, without building one, and without copying the entries.
#[test]
fn a_groups_mode_extract_menu_compares_labels_without_building_them() {
    let mut entries = extract_fixture();
    entries.push(fixture_entry(r"ui\rifle.weapon", u32::from_be_bytes(*b"wpn ")));
    let label = crate::core::source::group_tree_label(&entries[0]);
    let scan = ExtractScan {
        entries: &entries,
        folder: Path::new(""),
        group: Some(&label),
        include_container_tags: false,
    };
    let expected: Vec<String> = entries
        .iter()
        .filter(|entry| crate::core::source::group_tree_label(entry) == label)
        .filter(|entry| is_bitmap_tag(entry))
        .map(|entry| entry.key.clone())
        .collect();
    assert!(
        !expected.is_empty(),
        "the fixture holds an entry in the group the node names"
    );

    let labels = crate::core::source::group_label_builds();
    let clones = extract_key_clones();
    let counts = scan.counts();
    assert_eq!(
        crate::core::source::group_label_builds(),
        labels,
        "counting a group's entries built {} labels to compare against the one it is \
         looking for",
        crate::core::source::group_label_builds() - labels
    );
    assert_eq!(extract_key_clones(), clones, "counting built keys");
    let keys = scan.keys(ExtractKind::Bitmaps);
    assert_eq!(keys, expected, "the group's bitmaps, matched in place");
    assert_eq!(counts.bitmap, expected.len(), "and counted the same way");
    // The weapon in the same folder is not in this group, and says so.
    assert_eq!(counts.sound, 0, "the group is the node's own");
}

/// Drawing a folder's Extract *button*, with its submenu closed -- which is every frame
/// the folder's own menu is open -- must not touch the catalogue at all.
#[test]
fn a_closed_extract_submenu_walks_no_entries() {
    let entries = extract_fixture();
    let node = TagTreeNode {
        label: "ui".to_owned(),
        rel_path: PathBuf::from("ui"),
        ..TagTreeNode::default()
    };
    let ctx = egui::Context::default();
    let (before_clone, before_split) = (extract_key_clones(), crate::core::source::folder_splits());
    let before_label = crate::core::source::group_label_builds();
    let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            set_browser_loose_source(ui, true);
            set_browser_entries_scanning(ui, false);
            set_operation_entries(ui, KitId(1), 1, &entries, false, true);
            folder_extract_menu_button(ui, &node, &entries, true, false);
        });
    });
    let texts = painted_texts(&output);
    assert!(
        texts.iter().any(|text| text.trim() == "Extract"),
        "the Extract button was not painted, so the counts below prove nothing: {texts:?}"
    );
    assert_eq!(
        extract_key_clones() - before_clone,
        0,
        "one frame with the folder menu open built {} catalogue keys",
        extract_key_clones() - before_clone
    );
    assert_eq!(
        crate::core::source::folder_splits() - before_split,
        0,
        "and split the folder path {} times: the catalogue was scanned although Extract \
         was never opened",
        crate::core::source::folder_splits() - before_split
    );
    assert_eq!(crate::core::source::group_label_builds() - before_label, 0);

    // The counters do move once the submenu draws and an item is clicked.
    let scan = ExtractScan {
        entries: &entries,
        folder: Path::new("ui"),
        group: None,
        include_container_tags: true,
    };
    let before = extract_key_clones();
    let keys = scan.keys(ExtractKind::Bitmaps);
    assert!(
        !keys.is_empty() && extract_key_clones() - before == keys.len(),
        "the key counter does not count the click it is meant to count"
    );
    let before = crate::core::source::folder_splits();
    scan.counts();
    assert_eq!(crate::core::source::folder_splits() - before, 1);
}

#[test]
fn extract_menu_loads_before_showing_partial_or_empty_results() {
    let keys = (vec![], vec!["partial".into()], vec![], vec![], vec![]);
    assert_eq!(extract_labels(false, false, &[], keys), ["Load Folder"]);
    let keys = (vec![], vec![], vec![], vec![], vec![]);
    assert_eq!(
        extract_labels(false, true, &[], keys.clone()),
        ["Load Folder", "Loading..."]
    );
    assert_eq!(
        extract_labels(true, false, &[], keys),
        ["No Extractable Tags"]
    );
}

#[test]
fn single_and_multi_folder_extract_include_unopened_descendants_once() {
    let entry = |path: &str| TagEntry {
        key: format!("file:{path}"),
        display_path: path.into(),
        group_tag: u32::from_be_bytes(*b"bitm"),
        group_name: None,
        location: TagEntryLocation::LooseFile(path.into()),
    };
    let entries = vec![
        entry(r"ui\a.bitmap"),
        entry(r"ui\nested\b.bitmap"),
        entry(r"other\c.bitmap"),
    ];
    let single = collect_loaded_extractable_keys(&entries, Path::new("ui"), false);
    let selected = selection_entries(
        &[
            folder_pane_key(Path::new("ui")),
            folder_pane_key(Path::new(r"ui\nested")),
        ],
        &entries,
    );
    let multi = (
        vec![],
        export_keys(BulkAction::Bitmaps, &selected),
        vec![],
        vec![],
        vec![],
    );
    assert_eq!(single.1.len(), 2);
    assert_eq!(single, multi);
    let labels = extract_labels(true, false, &entries, single);
    assert!(labels.contains(&"Extract Bitmaps... (2)".to_owned()));
    assert!(
        !labels
            .iter()
            .any(|label| label == "Load Folder" || label.contains("Sounds"))
    );
}

#[test]
fn only_the_current_tab_close_command_has_a_close_icon() {
    assert_eq!(context_menu_icon("Close Tab"),Some(ButtonIcon::CloseTab));
    assert_eq!(context_menu_icon("Close All"),None);
    assert_eq!(context_menu_icon("Close All Other Tabs"),None);
}

#[test]
fn favorite_precedes_import_and_extract_without_duplicate_dividers() {
    for open_in_new_tab in [false, true] {
        let ctx = egui::Context::default();
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                style_tag_context_menu(ui);
                loose_folder_primary_menu_items(
                    ui,
                    Path::new("objects/brute"),
                    "brute",
                    Some(false),
                    open_in_new_tab,
                    |ui| {
                        context_menu_button(ui, "Extract >");
                        None
                    },
                );
                context_menu_button(ui, "Copy Folder Path");
            });
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((text.galley.job.text.as_str(), text.pos.y)),
                _ => None,
            })
            .collect();
        let y = |label| labels.iter().find(|(text, _)| *text == label).unwrap().1;
        assert!(y("Add to Favorites") < y("Port tags here..."));
        assert!(y("Port tags here...") < y("Extract >"));
        let separators: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::LineSegment { points, .. } if points[0].y == points[1].y => {
                    Some(points[0].y)
                }
                _ => None,
            })
            .collect();
        assert_eq!(separators.len(), 3, "one divider between each section");
        assert!(
            separators
                .iter()
                .any(|s| *s > y("Add to Favorites") && *s < y("Port tags here..."))
        );
        assert!(
            !separators
                .iter()
                .any(|s| *s > y("Port tags here...") && *s < y("Extract >"))
        );
    }
}

#[test]
fn folder_primary_buttons_fill_the_row_and_dispatch_from_both_menus() {
    for header in [false, true] {
        for (index, label) in ["Rename", "Move", "Copy To", "Delete"].into_iter().enumerate() {
            let ctx = egui::Context::default();
            let row_width = std::cell::Cell::new(0.0);
            let frame = |events| {
                let mut action = None;
                let output = crate::app::run_ui_test(&ctx, 
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            style_tag_context_menu(ui);
                            ui.set_width(CONTEXT_MENU_WIDTH);
                            row_width.set(ui.available_width());
                            action = if header {
                                loose_folder_transfer_menu_items(
                                    ui,
                                    Path::new("objects/brute"),
                                    "brute",
                                )
                            } else {
                                loose_folder_primary_menu_items(
                                    ui,
                                    Path::new("objects/brute"),
                                    "brute",
                                    Some(false),
                                    true,
                                    |_| None,
                                )
                            };
                        });
                    },
                );
                (output, action)
            };
            let (output, _) = frame(Vec::new());
            let buttons: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.rect.height() > 40.0 && rect.rect.height() < 70.0 =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(buttons.len(), 4);
            for button in &buttons {
                assert!((button.width() - (row_width.get() - 12.0) / 4.0).abs() < 1.0);
                assert_eq!(button.top(), buttons[0].top());
            }
            assert!((buttons[3].right() - buttons[0].left() - row_width.get()).abs() < 1.0);
            let pos = buttons[index].center();
            frame(vec![egui::Event::PointerMoved(pos)]);
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![event(true)]);
            let (_, action) = frame(vec![event(false)]);
            assert!(
                match (label, action) {
                    ("Rename", Some(BrowserAction::RenameLooseFolder { rel_path, .. }))
                    | ("Move", Some(BrowserAction::MoveLooseFolder { rel_path, .. }))
                    | ("Copy To", Some(BrowserAction::CopyLooseFolder { rel_path, .. }))
                    | ("Delete", Some(BrowserAction::DeleteLooseFolder { rel_path })) =>
                        rel_path == Path::new("objects/brute"),
                    _ => false,
                },
                "{label} did not dispatch (header={header})"
            );
        }
    }
}

#[test]
fn group_tree_label_splits_friendly_name_and_fourcc() {
    assert_eq!(group_tree_label_parts("control cntl"), ("control", "cntl"));
    assert_eq!(group_tree_label_parts("bloc"), ("", "bloc"));
}

#[test]
fn folder_header_hover_target_spans_the_available_row() {
    let ctx = egui::Context::default();
    let mut expected = egui::Rect::NOTHING;
    let mut actual = egui::Rect::NOTHING;
    let _ = crate::app::run_ui_test(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(360.0, 100.0),
            )),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                expected = ui.available_rect_before_wrap();
                actual = show_folder_tree_header(
                    ui,
                    "characters",
                    "characters",
                    text_dark(),
                    test_opening(false, false),
                    false,
                    None,
                    |_| {},
                )
                .rect;
            });
        },
    );

    assert_eq!(actual.left(), expected.left());
    assert_eq!(actual.right(), expected.right());
}

#[test]
fn favorited_folders_paint_their_icons() {
    for scale in [1.0, 1.5, 2.0] {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(scale);
        let mut textures = std::collections::HashMap::new();
        egui_extras::install_image_loaders(&ctx);
        let mut output = None;
        for _ in 0..3 {
            let mut frame = ctx.run_ui(
                egui::RawInput::default(),
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        set_browser_favorite_folders(
                            ui,
                            Some(std::sync::Arc::new(vec![
                                PathBuf::from("objects/brute"),
                                PathBuf::from("objects/floodcombat_brute"),
                            ])),
                        );
                        draw_favorites(
                            ui,
                            &[],
                            &[],
                            None,
                            None,
                            "",
                            false,
                            true,
                            &HashSet::new(),
                            BrowserSearchScope::default(),
                            &std::collections::BTreeMap::new(),
                            Some(GameId::Halo3),
                        );
                    });
                },
            );
            for (id, deltas) in &frame.textures_delta.set {
                for delta in deltas {
                    textures.insert(*id, delta.image.clone());
                }
            }
            frame.textures_delta.clear();
            output = Some(frame);
        }
        let output = output.unwrap();
        let icons: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.calc_bounds())
                }
                egui::Shape::Rect(rect)
                    if rect.fill_texture_id() != egui::TextureId::default() =>
                {
                    let egui::ImageData::Color(image) = &textures[&rect.fill_texture_id()];
                    assert!(
                        image.pixels.iter().any(|pixel| pixel.a() > 0),
                        "folder SVG has visible pixels at scale {scale}"
                    );
                    assert!(shape.clip_rect.contains_rect(rect.rect));
                    assert!((rect.rect.width() - BROWSER_TREE_ICON_SIZE).abs() < 0.01);
                    assert!((rect.rect.height() - BROWSER_TREE_ICON_SIZE).abs() < 0.01);
                    Some(rect.rect)
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            icons.len(),
            3,
            "favorites star and two folder icons: {icons:?}"
        );
        assert_eq!(
            output.shapes.iter().filter(|shape| {
                matches!(
                    &shape.shape,
                    egui::Shape::Rect(rect)
                        if rect.fill_texture_id() != egui::TextureId::default()
                )
            }).count(),
            2,
            "folder icons use the same image widget as the Folder view button"
        );
        for shape in &output.shapes {
            if let egui::Shape::Mesh(mesh) = &shape.shape
                && mesh.texture_id != egui::TextureId::default() {
                    assert!(shape.clip_rect.contains_rect(mesh.calc_bounds()));
                    assert!(mesh.vertices.iter().all(|vertex| vertex.color.a() > 0));
                }
        }
    }
}

#[test]
fn favorites_header_hover_target_spans_the_available_row() {
    let ctx = egui::Context::default();
    let mut expected = egui::Rect::NOTHING;
    let mut actual = egui::Rect::NOTHING;
    let _ = crate::app::run_ui_test(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(360.0, 100.0),
            )),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                expected = ui.available_rect_before_wrap();
                actual = show_favorites_section(ui, |_| {}).rect;
            });
        },
    );

    assert_eq!(actual.left(), expected.left());
    assert_eq!(actual.right(), expected.right());
}

/// Flat view items dropped onto a Tree view folder row in a folder tab or
/// the navigation pane move into that folder; a tree drawn anywhere else
/// (a picker, say) takes nothing.
#[test]
fn a_tree_folder_row_in_a_folder_tab_or_the_navigation_takes_dropped_items() {
    use super::super::drag_move::{
        DraggedItem, DraggedItems, begin_navigation_drops, end_navigation_drops, take_tree_drop,
    };
    let drop_on_row = |folder_pane: bool, navigation: bool| {
        let ctx = egui::Context::default();
        let row = std::cell::Cell::new(egui::Rect::NOTHING);
        let frame = |events: Vec<egui::Event>| {
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(400.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        set_browser_is_folder_pane(ui, folder_pane);
                        set_browser_loose_source(ui, true);
                        set_operation_entries(ui, KitId(1), 1, &[], false, true);
                        ui.data_mut(|data| {
                            data.insert_temp(
                                browser_selection_owner_id().with("drawing"),
                                (KitId(1), "pane".to_owned()),
                            )
                        });
                        if navigation {
                            begin_navigation_drops(ui, KitId(1));
                        }
                        row.set(
                            show_folder_tree_header(
                                ui,
                                "dest",
                                "dest",
                                text_dark(),
                                test_opening(false, false),
                                false,
                                Some(Path::new("objects/dest")),
                                |_| {},
                            )
                            .rect,
                        );
                        end_navigation_drops(ui);
                    });
                },
            );
        };
        frame(Vec::new());
        egui::DragAndDrop::set_payload(
            &ctx,
            DraggedItems {
                kit: KitId(1),
                pane: "pane".into(),
                items: vec![DraggedItem {
                    key: "k".into(),
                    path: r"objects\a.model".into(),
                    folder: false,
                }],
                tag: None,
            },
        );
        let at = row.get().center();
        frame(vec![egui::Event::PointerMoved(at)]);
        frame(vec![egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        // Another kit's tab or navigation leaves it for its owner.
        assert!(take_tree_drop(&ctx, KitId(2)).is_none());
        take_tree_drop(&ctx, KitId(1))
    };
    for (folder_pane, navigation) in [(true, false), (false, true)] {
        match drop_on_row(folder_pane, navigation) {
            Some(BrowserAction::DropItems {
                keys, copy, folder, ..
            }) => {
                assert_eq!(
                    (keys, copy, folder),
                    (vec!["k".to_owned()], false, PathBuf::from("objects/dest"))
                );
            }
            _ => panic!("the folder row took no drop (folder tab: {folder_pane})"),
        }
    }
    assert!(
        drop_on_row(false, false).is_none(),
        "a tree elsewhere takes nothing"
    );
}

#[test]
fn nested_folder_headers_keep_their_own_guides_enabled() {
    let ctx = egui::Context::default();
    let mut nested_guide_enabled = false;
    let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            begin_folder_chevron_collection(ui);
            show_folder_tree_header(ui, "outer", "outer", text_dark(), test_opening(true, true), false, None, |ui| {
                nested_guide_enabled = ui.visuals().indent_has_left_vline;
                show_folder_tree_header(ui, "inner", "inner", text_dark(), test_opening(true, true), false, None, |_| {});
            });
        });
    });

    assert!(nested_guide_enabled);
}

#[test]
fn folder_guide_is_split_instead_of_painted_over() {
    let shapes = guide_segments_around_cutouts(
        10.0,
        0.0,
        40.0,
        &[egui::Rect::from_min_max(
            egui::pos2(5.0, 14.0),
            egui::pos2(15.0, 26.0),
        )],
        Stroke::new(1.0_f32, Color32::WHITE),
    );

    assert_eq!(shapes.len(), 2);
}

#[test]
fn nested_chevron_center_matches_parent_icon_guide() {
    let ctx = egui::Context::default();
    let mut delta = f32::INFINITY;
    let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            let parent_icon_center = ui.spacing().indent
                + ui.spacing().item_spacing.x
                + BROWSER_TREE_ICON_SIZE * 0.5;
            let nested_chevron_center = ui.spacing().indent
                + ui.spacing().indent * 0.5
                + browser_chevron_center_offset(ui);
            delta = nested_chevron_center - (parent_icon_center + BROWSER_GUIDE_ICON_OFFSET);
        });
    });

    assert!(delta.abs() < f32::EPSILON);
}

/// Expanding a folder lazily loads its tags and, when handed the Groups
/// view's tree, rebuilds it from the lazily loaded entries. Handed the tree
/// built from the full index, that cut Groups down to the folders the user
/// had expanded (10 groups of halo2_mcc's 120). The browser now hands it
/// over only when there is no full index; handed nothing, it is left alone.
#[test]
fn expanding_a_lazy_folder_leaves_a_full_index_group_tree_alone() {
    let root = crate::core::test_kits::unique_temp_dir("baboon-lazy-groups");
    std::fs::create_dir_all(root.join("empty_folder")).unwrap();
    let full_index = vec![TagEntry {
        key: "objects/characters/masterchief/masterchief.biped".to_owned(),
        display_path: "objects/characters/masterchief/masterchief.biped".to_owned(),
        group_tag: u32::from_be_bytes(*b"bipd"),
        group_name: None,
        location: TagEntryLocation::LooseFile(
            root.join("objects/characters/masterchief/masterchief.biped"),
        ),
    }];
    let ancestors = vec!["empty_folder".to_owned()];

    let expand = |hand_over: bool| -> usize {
        let mut tree = crate::core::source::build_folder_directory_tree(&root).unwrap();
        let mut entries = Vec::new();
        let mut group_tree = crate::core::source::build_group_tree(&full_index);
        assert_eq!(group_tree.children.len(), 1);
        let ctx = egui::Context::default();
        let mut requests = Vec::new();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                draw_tree_lazy(
                    ui,
                    &tree,
                    &entries,
                    None,
                    "",
                    false,
                    false,
                    &mut requests,
                    // Reveal opens the folder, which loads it.
                    Some(Reveal {
                        key: "unused",
                        remaining: &ancestors,
                        folder: false,
                    }),
                    BrowserSort::default(),
                    true,
                    None,
                    None,
                    None,
                );
            });
        });
        load_lazy_folders(
            &mut tree,
            &mut entries,
            hand_over.then_some(&mut group_tree),
            &root,
            &TagNameIndex::default(),
            &requests,
        );
        assert!(
            tree.children.iter().any(|node| node.entries_loaded),
            "the folder was expanded and loaded"
        );
        group_tree.children.len()
    };

    assert_eq!(
        expand(true),
        0,
        "handed over, it is rebuilt from the lazy entries (the bug's mechanism)"
    );
    assert_eq!(
        expand(false),
        1,
        "not handed over, the full-index tree keeps its groups"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// A folder tab draws the lazy tree too, so a subfolder's menu there offers
/// "Open in new tab" as the indexed tree's does; the sidebar's does not.
#[test]
fn a_folder_tabs_lazy_tree_offers_its_subfolders_in_a_new_tab() {
    let root = crate::core::test_kits::unique_temp_dir("lazy-folder-new-tab");
    std::fs::create_dir_all(root.join("alpha")).unwrap();
    for in_folder_pane in [true, false] {
        let tree = crate::core::source::build_folder_directory_tree(&root).unwrap();
        let entries = Vec::new();
        let ctx = egui::Context::default();
        // Each frame hands back what it painted and where the first row sat.
        let frame = |events: Vec<egui::Event>| {
            let mut requests = Vec::new();
            let mut row = egui::Rect::NOTHING;
            let output = crate::app::run_ui_test(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    set_browser_is_folder_pane(ui, in_folder_pane);
                    row = egui::Rect::from_min_size(
                        ui.cursor().min,
                        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                    );
                    draw_tree_lazy(
                        ui, &tree, &entries, None, "", false, false, &mut requests, None,
                        BrowserSort::default(), true, None, None, None,
                    );
                });
            });
            (output, row)
        };
        let (_, row) = frame(Vec::new());
        let pos = row.center();
        frame(vec![egui::Event::PointerMoved(pos)]);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![button(true)]);
        frame(vec![button(false)]);
        let (output, _) = frame(Vec::new());
        let texts = painted_texts(&output);
        assert!(
            texts.iter().any(|text| text.trim() == "Copy Folder Path"),
            "the folder menu did not open: {texts:?}"
        );
        assert_eq!(
            texts.iter().any(|text| text.trim() == "Open in new tab"),
            in_folder_pane,
            "{texts:?}"
        );
    }
    let _ = std::fs::remove_dir_all(root);
}

/// A folder that fails to load is still reported when a later folder in
/// the same batch loads fine.
#[test]
fn a_failed_folder_load_is_not_hidden_by_a_later_success() {
    let root = crate::core::test_kits::unique_temp_dir("lazy-folder-failure");
    std::fs::create_dir_all(root.join("alpha")).unwrap();
    std::fs::create_dir_all(root.join("zeta")).unwrap();
    let mut tree = crate::core::source::build_folder_directory_tree(&root).unwrap();
    // Gone by the time it is expanded, so reading it fails.
    std::fs::remove_dir_all(root.join("alpha")).unwrap();
    let mut entries = Vec::new();
    let status = load_lazy_folders(
        &mut tree,
        &mut entries,
        None,
        &root,
        &TagNameIndex::default(),
        &[PathBuf::from("alpha"), PathBuf::from("zeta")],
    )
    .expect("a status");
    assert!(status.starts_with("Failed to load folder alpha"), "{status}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn disk_paths_display_with_the_host_separator() {
    let separator = std::path::MAIN_SEPARATOR;
    let expected = ["kit", "tags", "brute.model"].join(&separator.to_string());
    assert_eq!(native_display_path("kit/tags\\brute.model"), expected);
}

/// The Dump label counts what the click would collect.
#[test]
fn the_dump_count_matches_the_keys_a_click_collects() {
    let entries: Vec<TagEntry> = (0..4)
        .map(|index| TagEntry {
            key: format!("k{index}"),
            ..entry(TagEntryLocation::LooseFile(std::path::PathBuf::from("x")))
        })
        .collect();
    let node = TagTreeNode {
        entries: vec![0, 1, 9],
        children: vec![TagTreeNode { entries: vec![2, 3], ..Default::default() }],
        ..Default::default()
    };
    assert_eq!(count_tag_keys(&node, &entries), collect_tag_keys(&node, &entries).len());
    assert_eq!(count_tag_keys(&node, &entries), 4, "an index past the list is not a tag");
}

/// A folder's sorted order is kept between frames, and a rename in
/// place (same rows, new names) sorts it again rather than reusing it.
#[test]
fn a_kept_sort_order_follows_a_rename() {
    let named = |names: &[&str]| -> Vec<TagEntry> {
        names
            .iter()
            .map(|name| TagEntry {
                key: (*name).to_owned(),
                display_path: format!("objects\\{name}.model"),
                group_tag: 0,
                group_name: None,
                location: TagEntryLocation::LooseFile(std::path::PathBuf::from(*name)),
            })
            .collect()
    };
    let ctx = egui::Context::default();
    let indices = vec![0, 1, 2];
    let order = |entries: &[TagEntry]| {
        let mut result = Vec::new();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            result = ordered_indices(ui, &indices, entries, BrowserSort::Name).into_owned();
        });
        result
    };
    let before = named(&["cobra", "alpha", "brute"]);
    assert_eq!(order(&before), [1, 2, 0]);
    assert_eq!(order(&before), [1, 2, 0], "the kept order");
    let renamed = named(&["cobra", "zulu", "brute"]);
    assert_eq!(order(&renamed), [2, 0, 1], "sorted again after the rename");
}

fn entry(location: TagEntryLocation) -> TagEntry {
    TagEntry {
        key: "test".to_owned(),
        display_path: "objects/example.model".to_owned(),
        group_tag: 0,
        group_name: None,
        location,
    }
}

/// The extract scan splits its folder path once, whatever it holds (WP04c-01). The
/// folder context menu shows only counts, and it is redrawn on every frame it is open,
/// so per-entry work in this scan is per-entry work per frame -- and the per-entry work
/// used to include splitting the *same folder* again, plus a lowercased copy of each
/// display path three times over.
#[test]
fn the_extract_scan_splits_its_folder_once() {
    let file = |path: &str, group_tag: u32| TagEntry {
        key: path.to_owned(),
        display_path: path.to_owned(),
        group_tag,
        group_name: None,
        location: TagEntryLocation::LooseFile(std::path::PathBuf::from(format!(
            "/ek/tags/{path}"
        ))),
    };
    let bitmap = u32::from_be_bytes(*b"bitm");
    let mut entries: Vec<TagEntry> = (0..10)
        .map(|index| file(&format!("weapons\\b{index}.bitmap"), bitmap))
        .chain((0..20).map(|index| file(&format!("weapons\\w{index}.weapon"), 0)))
        .collect();
    // Outside the folder, and a container copy of one that is not.
    entries.push(file("characters\\other.bitmap", bitmap));
    entries.push(TagEntry {
        location: TagEntryLocation::Container {
            container: 0,
            rel_path: r"tags\weapons\b0-bitm.ubulk".to_owned(),
        },
        ..file(r"weapons\b0.bitmap", bitmap)
    });

    let folder = std::path::Path::new("weapons");
    let before = crate::core::source::folder_splits();
    let (container, bitmaps, sounds, materials, hlsl) =
        collect_loaded_extractable_keys(&entries, folder, false);
    let splits = crate::core::source::folder_splits() - before;
    assert!(
        splits <= 1,
        "the scan split the folder path {splits} times for {} entries",
        entries.len()
    );
    assert_eq!(
        bitmaps.len(),
        11,
        "every bitmap in the folder -- the ten loose ones and the container copy -- \
         and none of the one outside it"
    );
    assert!(
        container.is_empty() && sounds.is_empty() && materials.is_empty() && hlsl.is_empty(),
        "nothing else was asked for"
    );

    // With container tags wanted, the same scan finds the container copy once --
    // proving the hoisted prefix still tests every entry.
    let (container, ..) = collect_loaded_extractable_keys(&entries, folder, true);
    assert_eq!(container.len(), 1, "the container copy of a folder bitmap");
}

#[test]
fn browser_click_selects_without_opening_and_keeps_the_active_tag_distinct() {
    for pointer_button in [egui::PointerButton::Primary, egui::PointerButton::Secondary] {
    for double_click in [false, true] {
    for ctrl in [false, true] {
        let ctx = egui::Context::default();
        let entry = entry(TagEntryLocation::LooseFile(PathBuf::from("example.model")));
        let mut selection = None;
        let mut row = egui::Rect::NOTHING;
        let mut frame = |events| {
            let mut action = None;
            let mut events: Vec<_> = events;
            events.insert(0, egui::Event::ModifiersChanged(if ctrl { egui::Modifiers::CTRL } else { egui::Modifiers::NONE }));
            let output = crate::app::run_ui_test(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    set_browser_selected_tag(ui, selection.clone());
                    row = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), ui.spacing().interact_size.y));
                    action = draw_entry(ui, &entry, Some("another-active-tag"), false, double_click, None, None, false, None);
                    selection = browser_selected_tag(ui);
                });
            });
            (output, action, row, selection.clone())
        };
        let (_, _, row, _) = frame(Vec::new());
        let pos = row.center();
        frame(vec![egui::Event::PointerMoved(pos)]);
        let button = |pressed| egui::Event::PointerButton {
            pos, button: pointer_button, pressed, modifiers: if ctrl { egui::Modifiers::CTRL } else { egui::Modifiers::NONE },
        };
        frame(vec![button(true)]);
        let (output, action, _, selected) = frame(vec![button(false)]);
        assert_eq!(selected.as_deref(), Some(entry.key.as_str()));
        assert_eq!(matches!(action, Some(BrowserAction::Select(_))), !ctrl && !double_click && pointer_button == egui::PointerButton::Primary);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.stroke == ctx.global_style().visuals.selection.stroke
                && rect.stroke_kind == egui::StrokeKind::Inside)));
        if double_click && pointer_button == egui::PointerButton::Primary {
            frame(vec![button(true)]);
            let (_, action, _, _) = frame(vec![button(false)]);
            assert_eq!(matches!(action, Some(BrowserAction::Select(_))), !ctrl, "modifier clicks only select");
        }
        // Selection survives leaving the row and the editor's active tag stays separate.
        let (_, action, _, selected) = frame(vec![egui::Event::PointerGone]);
        assert_eq!(selected.as_deref(), Some(entry.key.as_str()));
        assert!(action.is_none());
    }
    }
    }
}

#[test]
fn browser_long_names_elide_inside_the_row_and_active_fill_is_half_opacity() {
    let ctx = egui::Context::default();
    let mut entry = entry(TagEntryLocation::LooseFile(PathBuf::from("long.model")));
    entry.display_path = format!("objects/{}.model", "long_tag_name_".repeat(20));
    let output = crate::app::run_ui_test(&ctx, egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(166.0, 200.0))),
        ..Default::default()
    }, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.set_max_width(150.0);
            set_browser_selected_tag(ui, None);
            draw_entry(ui, &entry, Some(&entry.key), false, true, None, None, false, None);
        });
    });
    let text = output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.job.text.contains("long_tag_name") => Some(text),
        _ => None,
    }).expect("tag name was painted");
    assert!(text.galley.elided);
    assert!(text.galley.size().x <= 150.0 - 16.0 - 5.0 - 4.0);
    assert_eq!(text.galley.rows.len(), 1);
    let fill = ctx.global_style().visuals.selection.bg_fill.gamma_multiply(0.5);
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == fill)));
}

#[test]
fn loaded_extractables_include_direct_files_and_descendants_only() {
    let loose_entry = |path: &str, group_tag: u32| TagEntry {
        key: path.to_owned(),
        display_path: path.to_owned(),
        group_tag,
        group_name: None,
        location: TagEntryLocation::LooseFile(tag_path::to_relative(path)),
    };
    let entries = vec![
        loose_entry("sound\\direct.sound", u32::from_be_bytes(*b"snd!")),
        loose_entry(
            "sound\\characters\\nested.sound",
            u32::from_be_bytes(*b"snd!"),
        ),
        loose_entry("sound\\direct.bitmap", u32::from_be_bytes(*b"bitm")),
        loose_entry("other\\unrelated.sound", u32::from_be_bytes(*b"snd!")),
    ];

    let (_, bitmaps, sounds, shaders, includes) =
        collect_loaded_extractable_keys(&entries, Path::new("sound"), false);

    assert_eq!(bitmaps, vec!["sound\\direct.bitmap"]);
    assert_eq!(
        sounds,
        vec!["sound\\direct.sound", "sound\\characters\\nested.sound"]
    );
    assert!(shaders.is_empty());
    assert!(includes.is_empty());
}

/// Only a hovered bitmap row asks for its preview thumbnail. Every bitmap
/// row laid out used to, so expanding a folder read and decoded all of its
/// bitmaps in the background, and repainted until they were done.
#[test]
fn only_a_hovered_bitmap_row_requests_its_thumbnail() {
    let entries: Vec<TagEntry> = (0..20)
        .map(|index| TagEntry {
            key: format!("file:bitmaps/b{index:02}.bitmap"),
            display_path: format!("b{index:02}.bitmap"),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".to_owned()),
            location: TagEntryLocation::LooseFile(PathBuf::from(format!("b{index:02}.bitmap"))),
        })
        .collect();
    let tree = crate::core::source::build_tree(&entries);
    let ctx = egui::Context::default();
    let requests_with_pointer_at = |pointer: Option<egui::Pos2>| {
        let mut requested = 0;
        // Twice: hover is decided from the previous frame's layout.
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(300.0, 900.0),
                )),
                events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
                ..Default::default()
            };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let requests = crate::app::browser::begin_bitmap_hovers(
                        ui,
                        std::sync::Arc::new(std::sync::Mutex::new(Default::default())),
                    );
                    draw_tree(
                        ui,
                        &tree,
                        &entries,
                        None,
                        "",
                        FolderOpening::Remembered(None),
                        false,
                        false,
                        false,
                        None,
                        BrowserSort::Natural,
                        false,
                        None,
                        false,
                        None,
                    );
                    requested = requests.lock().unwrap().len();
                });
            });
        }
        requested
    };

    assert_eq!(requests_with_pointer_at(Some(egui::pos2(290.0, 890.0))), 0);
    assert_eq!(requests_with_pointer_at(Some(egui::pos2(60.0, 20.0))), 1);
}

/// A folder stays open when "Show prefixes" changes its label. Its open
/// state was keyed on the label, which gains a `[folder]` prefix.
#[test]
fn a_folder_stays_open_when_prefixes_are_shown() {
    let ctx = egui::Context::default();
    let body_drawn = |label: &str, open_first: bool| {
        let mut drawn = false;
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                if open_first {
                    let id = ui.make_persistent_id("objects");
                    let mut state =
                        egui::collapsing_header::CollapsingState::load_with_default_open(
                            ui.ctx(),
                            id,
                            false,
                        );
                    state.set_open(true);
                    state.store(ui.ctx());
                }
                show_folder_tree_header(
                    ui,
                    "objects",
                    label,
                    text_dark(),
                    test_opening(false, false),
                    false,
                    None,
                    |_| {
                        drawn = true;
                    },
                );
            });
        });
        drawn
    };

    assert!(body_drawn("objects", true), "opened");
    assert!(
        body_drawn("[folder] objects", false),
        "still open with the prefix shown"
    );
}

/// Draw one browser tree and report how much vertical space it left unused.
fn unused_height_after_tree(is_container: bool, groups_mode: bool) -> f32 {
    let entries = vec![entry(TagEntryLocation::Container {
        container: 0,
        rel_path: "Tags/objects/example-hlmt.ubulk".to_owned(),
    })];
    let tree = crate::core::source::build_tree(&entries);
    let ctx = egui::Context::default();
    let mut left = 0.0;
    let _ = crate::app::run_ui_test(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(300.0, 600.0),
            )),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                draw_tree(
                    ui,
                    &tree,
                    &entries,
                    None,
                    "",
                    FolderOpening::Remembered(None),
                    false,
                    false,
                    groups_mode,
                    None,
                    BrowserSort::Natural,
                    false,
                    None,
                    is_container,
                    None,
                );
                left = ui.available_size_before_wrap().y;
            });
        },
    );
    left
}

/// The container root has no tree node — a real node's `rel_path` is never
/// empty — so the only way to author into it is a gesture on the browser's
/// empty space. If that space stops being claimed, `folder_rel: None`
/// becomes unreachable again and root-level New Tag / New Folder silently
/// disappear, with nothing failing to say so.
#[test]
fn a_container_browser_claims_its_empty_space_so_the_root_is_reachable() {
    assert!(
        unused_height_after_tree(true, false) < 1.0,
        "a container tree must leave no unclaimed space below it"
    );
    // A loose folder has no container root to author into, and Groups mode
    // node paths are group labels rather than folders.
    assert!(unused_height_after_tree(false, false) > 100.0);
    assert!(unused_height_after_tree(true, true) > 100.0);
}

/// A tree the folder pane has already filtered is drawn with an empty
/// query, so the query no longer opens its folders; `FolderOpening::AllOpen`
/// does. Measured by height: an open folder lays out its tags.
#[test]
fn a_prefiltered_tree_opens_its_folders_when_asked() {
    let entries: Vec<TagEntry> = (0..6)
        .map(|index| TagEntry {
            key: format!("file:objects/weapons/rifle_{index}.weapon"),
            display_path: format!(r"objects\weapons\rifle_{index}.weapon"),
            group_tag: u32::from_be_bytes(*b"weap"),
            group_name: Some("weapon".to_owned()),
            location: TagEntryLocation::LooseFile(PathBuf::from(format!(
                "objects/weapons/rifle_{index}.weapon"
            ))),
        })
        .collect();
    let tree = crate::core::source::build_tree(&entries);
    let height = |expand_folders: bool| {
        let ctx = egui::Context::default();
        let mut height = 0.0;
        let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let top = ui.cursor().top();
                draw_tree(
                    ui,
                    &tree,
                    &entries,
                    None,
                    "",
                    if expand_folders { FolderOpening::AllOpen } else { FolderOpening::Remembered(None) },
                    false,
                    false,
                    false,
                    None,
                    BrowserSort::Natural,
                    false,
                    None,
                    false,
                    None,
                );
                height = ui.cursor().top() - top;
            });
        });
        height
    };
    let (closed, open) = (height(false), height(true));
    assert!(
        open > closed + 5.0 * 16.0,
        "expanded {open} vs collapsed {closed}: the folders did not open"
    );
}

/// The path popup waits for the pointer to rest, as egui's own tooltips
/// do, then follows the pointer from row to row without waiting again,
/// and a click hides it until the pointer moves.
#[test]
fn the_path_popup_waits_for_the_pointer_to_rest() {
    let ctx = egui::Context::default();
    let rows = std::cell::Cell::new([egui::Rect::NOTHING; 2]);
    let mut time = 0.0;
    let mut frame = |dt: f64, events: Vec<egui::Event>| -> Vec<String> {
        time += dt;
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(600.0, 400.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mut rects = [egui::Rect::NOTHING; 2];
                    for (index, rect) in rects.iter_mut().enumerate() {
                        let (row, response) = ui.allocate_exact_size(
                            Vec2::new(240.0, 20.0),
                            Sense::click_and_drag(),
                        );
                        *rect = row;
                        hover_tooltip_beside_pointer(ui, &response, || format!("path/{index}"));
                    }
                    rows.set(rects);
                });
            },
        );
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with("path/") => {
                    Some(text.galley.text().to_owned())
                }
                _ => None,
            })
            .collect()
    };
    frame(0.0, Vec::new());
    let [first, second] = rows.get().map(|row| row.center());
    let delay = f64::from(egui::Style::default().interaction.tooltip_delay);
    // egui counts the pointer as moving only once it has a few positions
    // behind it, as a real mouse does: slide in from the empty space to
    // the right of the rows rather than jumping onto one.
    for x in [500.0, 430.0, 360.0, 290.0] {
        frame(
            0.01,
            vec![egui::Event::PointerMoved(egui::pos2(x, first.y))],
        );
    }
    assert!(
        frame(0.01, vec![egui::Event::PointerMoved(first)]).is_empty(),
        "the popup showed the moment the pointer arrived"
    );
    assert!(
        frame(delay * 0.5, Vec::new()).is_empty(),
        "the popup showed before the pointer had rested"
    );
    assert_eq!(frame(delay * 0.6, Vec::new()), ["path/0"]);
    assert_eq!(
        frame(0.01, vec![egui::Event::PointerMoved(second)]),
        ["path/1"],
        "moving to the next row while a popup is up should not wait again"
    );
    let button = |pressed| egui::Event::PointerButton {
        pos: second,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(0.01, vec![button(true)]);
    assert!(
        frame(0.01, vec![button(false)]).is_empty(),
        "a click should hide the popup"
    );
    assert!(
        frame(delay * 2.0, Vec::new()).is_empty(),
        "resting after a click should not bring the popup back"
    );
}

/// Control for the regression test below: the same pointer script against
/// a bare egui drag source, no Baboon code. Proves the synthetic events
/// can start a drag at all, so the test below indicts `draw_entry` rather
/// than the script.
#[test]
fn control_a_bare_drag_source_sets_its_payload() {
    let ctx = egui::Context::default();
    let mut source_rect = egui::Rect::NOTHING;
    let frame = |events: Vec<egui::Event>, source_rect: &mut egui::Rect| {
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(600.0, 400.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(240.0, 20.0), Sense::click_and_drag());
                    *source_rect = rect;
                    // The non-blocking tooltip the real rows use. Under
                    // egui 0.29 a raw `on_hover_text` here broke them: its
                    // tooltip owned the pointer's hit-test once shown, so
                    // the press never reached the row and no drag started.
                    hover_tooltip_beside_pointer(ui, &response, || "objects/example.bitmap".to_owned());
                    response.dnd_set_drag_payload(DraggedTagRef {
                        group_tag: 0,
                        input: String::new(),
                        rel_path: "control".to_owned(),
                        file_path: None,
                        kit: None,
                    });
                });
            },
        );
    };
    frame(Vec::new(), &mut source_rect);
    let start = source_rect.center();
    frame(vec![egui::Event::PointerMoved(start)], &mut source_rect);
    frame(
        vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut source_rect,
    );
    frame(
        vec![egui::Event::PointerMoved(start + Vec2::new(0.0, 40.0))],
        &mut source_rect,
    );
    frame(
        vec![egui::Event::PointerMoved(start + Vec2::new(0.0, 80.0))],
        &mut source_rect,
    );
    assert!(
        egui::DragAndDrop::has_any_payload(&ctx),
        "even a bare egui drag source set no payload — the event script is wrong",
    );
}

/// Regression (user report: dragging textures into shader image fields
/// stopped working): a browser row dragged onto a shader-style drop cell
/// must deliver its `DraggedTagRef`. Drives the real drag source —
/// `draw_entry` — with real pointer events, into the same
/// TextEdit-then-hover-interact structure the shader bitmap cell uses.
#[test]
fn a_dragged_row_delivers_its_payload_to_a_reference_cell() {
    let bitm = TagEntry {
        key: "objects/example.bitmap".to_owned(),
        display_path: "objects/example.bitmap".to_owned(),
        group_tag: u32::from_be_bytes(*b"bitm"),
        group_name: Some("bitmap".to_owned()),
        location: TagEntryLocation::LooseFile(PathBuf::from(
            "C:/kit/tags/objects/example.bitmap",
        )),
    };
    let ctx = egui::Context::default();
    let mut row_rect = egui::Rect::NOTHING;
    let mut target_rect = egui::Rect::NOTHING;
    let mut hover_seen = false;
    let mut dropped: Option<String> = None;

    let frame = |events: Vec<egui::Event>,
                 row_rect: &mut egui::Rect,
                 target_rect: &mut egui::Rect,
                 hover_seen: &mut bool,
                 dropped: &mut Option<String>| {
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(600.0, 400.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let row_top = ui.cursor().min;
                    draw_entry(ui, &bitm, None, false, false, None, None, true, None);
                    *row_rect = egui::Rect::from_min_size(
                        row_top,
                        Vec2::new(240.0, ui.spacing().interact_size.y),
                    );
                    ui.add_space(120.0);
                    // The shader bitmap cell's structure: a TextEdit in the
                    // cell rect, then a hover interact over the same rect
                    // asking for the payload.
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(220.0, 22.0), Sense::hover());
                    *target_rect = rect;
                    let mut text = String::new();
                    ui.put(
                        rect,
                        crate::app::ui_kit::singleline_text_edit(&mut text)
                            .hint_text(placeholder_text("(no reference)")),
                    );
                    let drop =
                        ui.interact(rect, ui.make_persistent_id("test_drop"), Sense::hover());
                    if drop.dnd_hover_payload::<DraggedTagRef>().is_some() {
                        *hover_seen = true;
                    }
                    if let Some(payload) = drop.dnd_release_payload::<DraggedTagRef>() {
                        *dropped = Some(payload.rel_path.clone());
                    }
                });
            },
        );
    };

    // Lay out once to learn the rects, then press on the row, drag past
    // egui's drag threshold, cross onto the cell, and release there.
    frame(
        Vec::new(),
        &mut row_rect,
        &mut target_rect,
        &mut hover_seen,
        &mut dropped,
    );
    let start = row_rect.center();
    let end = target_rect.center();
    frame(
        vec![egui::Event::PointerMoved(start)],
        &mut row_rect,
        &mut target_rect,
        &mut hover_seen,
        &mut dropped,
    );
    frame(
        vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut row_rect,
        &mut target_rect,
        &mut hover_seen,
        &mut dropped,
    );
    frame(
        vec![egui::Event::PointerMoved(start + Vec2::new(0.0, 40.0))],
        &mut row_rect,
        &mut target_rect,
        &mut hover_seen,
        &mut dropped,
    );
    frame(
        vec![egui::Event::PointerMoved(end)],
        &mut row_rect,
        &mut target_rect,
        &mut hover_seen,
        &mut dropped,
    );
    assert!(
        egui::DragAndDrop::has_any_payload(&ctx),
        "the row never set a drag payload — the drag itself is not starting",
    );
    frame(
        vec![egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        &mut row_rect,
        &mut target_rect,
        &mut hover_seen,
        &mut dropped,
    );

    assert!(
        hover_seen,
        "the drop cell never saw the drag payload while hovered",
    );
    assert_eq!(
        dropped.as_deref(),
        Some(entry_rel_path(&bitm).as_str()),
        "releasing over the cell must deliver the dragged bitmap's path",
    );
}

/// The value a drop writes must be one the edit applier accepts. The
/// shader bitmap cell appends `.bitmap` to the payload's rel_path, and
/// structural cells use the payload's `GROUP:path` input form — the bare
/// rel_path is refused ("expected <path>.<group> or GROUP:<path>"), which
/// is exactly the error users hit dropping a bitmap onto base_map.
#[test]
fn drop_payload_forms_survive_the_reference_parser() {
    use crate::app::editor::parse_tag_reference;
    let bitm = TagEntry {
        key: "objects/example.bitmap".to_owned(),
        display_path: "objects/example.bitmap".to_owned(),
        group_tag: u32::from_be_bytes(*b"bitm"),
        group_name: Some("bitmap".to_owned()),
        location: TagEntryLocation::LooseFile(PathBuf::from(
            "C:/kit/tags/objects/example.bitmap",
        )),
    };
    let expected = Some((u32::from_be_bytes(*b"bitm"), "objects\\example".to_owned()));

    let bare = entry_rel_path(&bitm);
    assert!(
        parse_tag_reference(&bare).is_err(),
        "a bare rel_path is not a valid reference, so no drop site may push it",
    );
    let suffixed = format!("{bare}.bitmap");
    assert_eq!(
        parse_tag_reference(&suffixed)
            .expect("suffixed form parses")
            .group_tag_and_name,
        expected,
        "the shader bitmap cell's dropped value",
    );
    assert_eq!(
        parse_tag_reference(&entry_reference_input(&bitm))
            .expect("GROUP:path form parses")
            .group_tag_and_name,
        expected,
        "the structural cell's dropped value",
    );
}

#[test]
fn duplicate_menu_is_limited_to_writable_on_disk_entries() {
    assert!(supports_duplicate_menu(&entry(
        TagEntryLocation::LooseFile(PathBuf::from("objects/example.model"))
    )));
    assert!(supports_duplicate_menu(&entry(
        TagEntryLocation::Container {
            container: 0,
            rel_path: "Tags/objects/example-hlmt.ubulk".to_owned(),
        }
    )));
    assert!(!supports_duplicate_menu(&entry(
        TagEntryLocation::Monolithic {
            name: "objects/example".to_owned(),
            group_tag: 0,
        }
    )));
    assert!(!supports_duplicate_menu(&entry(
        TagEntryLocation::NewContainer {
            template: NewContainerTemplate::Donor {
                container: 0,
                rel_path: "Tags/template-hlmt.uasset".to_owned(),
            },
            package: "/Game/Tags/example-hlmt".to_owned(),
            group_tag: 0,
        }
    )));
}

#[test]
fn delete_menu_is_offered_for_loose_tags_and_recorded_container_copies_only() {
    let recorded =
        HashSet::from(["ublock:pakchunk240-WinGDK:Tags/copy-biped.ubulk".to_owned()]);
    let copy = TagEntry {
        key: "ublock:pakchunk240-WinGDK:Tags/copy-biped.ubulk".to_owned(),
        ..entry(TagEntryLocation::Container {
            container: 0,
            rel_path: "Tags/copy-biped.ubulk".to_owned(),
        })
    };
    let shipped = entry(TagEntryLocation::Container {
        container: 0,
        rel_path: "Tags/shipped-biped.ubulk".to_owned(),
    });

    assert!(supports_delete_menu(
        &entry(TagEntryLocation::LooseFile(PathBuf::from(
            "objects/example.model"
        ))),
        Some(&recorded)
    ));
    assert!(supports_delete_menu(&copy, Some(&recorded)));
    // A tag the game shipped is byte-for-byte as legitimate as a copy, so
    // the ledger is the only thing that may enable this.
    assert!(!supports_delete_menu(&shipped, Some(&recorded)));
    assert!(!supports_delete_menu(&copy, None));
    assert!(!supports_delete_menu(
        &entry(TagEntryLocation::Monolithic {
            name: "objects/example".to_owned(),
            group_tag: 0,
        }),
        Some(&recorded)
    ));
    assert!(!supports_delete_menu(
        &entry(TagEntryLocation::NewContainer {
            template: NewContainerTemplate::Donor {
                container: 0,
                rel_path: "Tags/template-hlmt.uasset".to_owned(),
            },
            package: "/Game/Tags/example-hlmt".to_owned(),
            group_tag: 0,
        }),
        Some(&recorded)
    ));
}

#[test]
fn delete_context_button_uses_the_garbage_icon() {
    assert_eq!(context_menu_icon("Delete"), Some(ButtonIcon::Garbage));
    assert_eq!(context_menu_icon("Edit Shortcut..."), Some(ButtonIcon::Edit));
    assert_eq!(context_menu_icon("Remove Shortcut"), Some(ButtonIcon::Garbage));
}

#[test]
fn duplicate_context_button_uses_duplicate_asset_icon() {
    assert_eq!(context_menu_icon("Duplicate"), Some(ButtonIcon::Duplicate));
}

#[test]
fn reimport_context_button_uses_import_icon() {
    assert_eq!(context_menu_icon("Reimport"), Some(ButtonIcon::Import));
}

#[test]
fn folder_context_commands_have_matching_icons() {
    assert_eq!(context_menu_icon("Rename"), Some(ButtonIcon::Rename));
    assert_eq!(context_menu_icon("Copy To"), Some(ButtonIcon::Copy));
    assert_eq!(context_menu_icon("Move to..."), Some(ButtonIcon::Move));
    assert_eq!(context_menu_icon("Copy to..."), Some(ButtonIcon::Copy));
    assert_eq!(
        context_menu_icon("Copy Folder Path"),
        Some(ButtonIcon::CopyPath)
    );
    assert_eq!(
        context_menu_icon("Import tags here..."),
        Some(ButtonIcon::Import)
    );
    assert_eq!(context_menu_icon("Port tags here..."), Some(ButtonIcon::Port));
    assert_eq!(context_menu_icon("Port to Another Kit..."), Some(ButtonIcon::Port));
    assert_eq!(
        context_menu_icon("New folder here..."),
        Some(ButtonIcon::FolderClosed)
    );
    assert_eq!(
        context_menu_icon("Dump folder to JSON... (12)"),
        Some(ButtonIcon::Json)
    );
    assert_eq!(
        context_menu_icon("Extract loaded HLSL includes... (3)"),
        Some(ButtonIcon::Export)
    );
}

#[test]
fn reimport_menu_matches_the_reference_field_tag_types() {
    let loose = TagEntryLocation::LooseFile(PathBuf::from(
        "objects/characters/example/example.render_model",
    ));
    for group_name in [
        "render_model",
        "collision_model",
        "physics_model",
        "model_animation_graph",
    ] {
        let candidate = TagEntry {
            group_name: Some(group_name.to_owned()),
            ..entry(loose.clone())
        };
        assert!(supports_tag_reimport(&candidate), "{group_name}");
    }

    let bitmap = TagEntry {
        group_name: Some("bitmap".to_owned()),
        ..entry(loose)
    };
    assert!(!supports_tag_reimport(&bitmap));
}

/// The count that decides whether a folder offers the cache import at all.
///
/// Recursive, and monolithic-only: a workspace can hold a mix after a
/// browser rebuild, and offering "import 40 tags" on a folder holding 3
/// cache tags and 37 loose ones would promise a run that converts 3.
#[test]
fn a_folder_counts_only_the_cache_tags_beneath_it() {
    let entries = vec![
        entry(TagEntryLocation::Monolithic {
            name: r"objects\weapons\rifle\assault_rifle".to_owned(),
            group_tag: u32::from_be_bytes(*b"weap"),
        }),
        entry(TagEntryLocation::Monolithic {
            name: r"objects\weapons\rifle\scope\scope".to_owned(),
            group_tag: u32::from_be_bytes(*b"weap"),
        }),
        entry(TagEntryLocation::LooseFile(PathBuf::from(
            "D:/HREK/tags/objects/weapons/rifle/assault_rifle.weapon",
        ))),
    ];
    let node = |rel: &str, entries: Vec<usize>| crate::core::source::TagTreeNode {
        label: rel.rsplit('/').next().unwrap_or(rel).to_owned(),
        rel_path: PathBuf::from(rel),
        children: Vec::new(),
        children_loaded: true,
        entries,
        entries_loaded: true,
        pending: false,
    };
    let mut tree = node("objects/weapons/rifle", vec![0, 2]);
    assert_eq!(
        count_cache_tags(&tree, &entries),
        1,
        "the loose tag was counted"
    );
    tree.children
        .push(node("objects/weapons/rifle/scope", vec![1]));
    assert_eq!(
        count_cache_tags(&tree, &entries),
        2,
        "a subfolder's tags were not counted"
    );
}

/// A search draws a pruned node holding only the matching tags. The menu's
/// counts and the dumped keys come from every tag under the folder's path
/// instead, the scope Extract and the cache import act on, so one menu
/// cannot offer "(1)" for an import that opens for two.
#[test]
fn a_searched_folders_menu_counts_the_whole_folder_not_the_matches() {
    let cache = |name: &str| TagEntry {
        key: name.to_owned(),
        display_path: format!("{name}.weapon"),
        ..entry(TagEntryLocation::Monolithic {
            name: name.to_owned(),
            group_tag: u32::from_be_bytes(*b"weap"),
        })
    };
    let catalog = vec![
        cache(r"objects\weapons\rifle\assault_rifle"),
        cache(r"objects\weapons\rifle\scope\scope"),
        cache(r"objects\weapons\pistol\magnum"),
    ];
    // What a search for "assault" draws: the rifle folder with one match.
    let pruned = crate::core::source::TagTreeNode {
        label: "rifle".to_owned(),
        // Built from the file system path, as a tree node's is.
        rel_path: PathBuf::from("objects/weapons/rifle"),
        children: Vec::new(),
        children_loaded: true,
        entries: vec![0],
        entries_loaded: true,
        pending: false,
    };
    let scope = FolderMenuScope::new(&pruned, &catalog, Some(&catalog), false);
    assert_eq!(scope.tag_count(), 2, "the dump counted only the matches");
    assert_eq!(
        scope.tag_keys(),
        vec![
            r"objects\weapons\rifle\assault_rifle".to_owned(),
            r"objects\weapons\rifle\scope\scope".to_owned(),
        ]
    );
    let prefix = folder_display_path(&pruned);
    let dialog = catalog
        .iter()
        .filter(|entry| crate::app::import::conversion::cache_entry_is_under(entry, &prefix))
        .count();
    assert_eq!(scope.cache_tag_count(), dialog, "the import label is not the dialog's count");
    assert_eq!(dialog, 2);
    // Groups mode keeps the node: its path is a type label, not a folder.
    let grouped = FolderMenuScope::new(&pruned, &catalog, Some(&catalog), true);
    assert_eq!(grouped.tag_count(), 1);
}

/// The tail chosen from segment widths is the one laying out every
/// candidate in turn would choose, even where joining changes the width
/// (here a separator is wider beside some segments than alone).
#[test]
fn the_shown_path_tail_is_the_first_that_truly_fits() {
    let segments = ["objects", "characters", "elite"];
    // Widths per character, with a joined string a little wider than
    // its parts, as kerning can make it.
    let measure = |text: &str| text.chars().count() as f32 + if text.len() > 12 { 0.5 } else { 0.0 };
    let by_layout = |room: f32| {
        (0..segments.len())
            .map(|skip| {
                let rest = segments[skip..].join("\\");
                if skip == 0 { format!("{rest}\\") } else { format!("…\\{rest}\\") }
            })
            .chain(std::iter::once("…\\".to_owned()))
            .find(|text| measure(text) <= room)
    };
    for room in 0..40 {
        let room = room as f32;
        assert_eq!(shown_path_suffix(&segments, room, measure), by_layout(room), "room {room}");
    }
}

#[test]
fn sound_tags_are_extractable_and_collected_recursively() {
    let sound = |key: &str| TagEntry {
        key: key.to_owned(),
        display_path: format!("{key}.sound"),
        group_tag: u32::from_be_bytes(*b"snd!"),
        group_name: Some("sound".to_owned()),
        location: TagEntryLocation::LooseFile(PathBuf::from(format!(
            "C:/kit/tags/{key}.sound"
        ))),
    };
    let entries = vec![
        sound("sound/a"),
        entry(TagEntryLocation::LooseFile(PathBuf::from(
            "C:/kit/tags/objects/not_sound.model",
        ))),
        sound("sound/sub/b"),
    ];
    let node = |rel: &str, indices: Vec<usize>| crate::core::source::TagTreeNode {
        label: rel.rsplit('/').next().unwrap_or(rel).to_owned(),
        rel_path: PathBuf::from(rel),
        children: Vec::new(),
        children_loaded: true,
        entries: indices,
        entries_loaded: true,
        pending: false,
    };
    let mut root = node("sound", vec![0, 1]);
    root.children.push(node("sound/sub", vec![2]));

    assert!(supports_tag_extract_menu(
        &crate::app::browser::unnamed_entry_of(*b"snd!"),
        None,
    ));
    assert_eq!(
        collect_sound_keys(&root, &entries),
        vec!["sound/a".to_owned(), "sound/sub/b".to_owned()]
    );
}

#[test]
fn sound_menu_distinguishes_dialogue_from_shared_sfx_paths() {
    assert!(sound_may_have_languages(r"sound\dialog\combat\brute.sound"));
    assert!(!sound_may_have_languages(r"sound\visual_fx\explosion.sound"));
}

#[test]
fn folder_bitmap_collector_finds_nested_bitmap_entries() {
    let entries = vec![
        TagEntry {
            key: "bitmap".into(),
            display_path: "objects/test/diffuse.bitmap".into(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".into()),
            location: TagEntryLocation::LooseFile(PathBuf::from("diffuse.bitmap")),
        },
        TagEntry {
            key: "model".into(),
            display_path: "objects/test/object.model".into(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: Some("model".into()),
            location: TagEntryLocation::LooseFile(PathBuf::from("object.model")),
        },
    ];
    let node = TagTreeNode {
        label: "objects".into(),
        rel_path: PathBuf::from("objects"),
        entries: vec![],
        children: vec![TagTreeNode {
            label: "test".into(),
            rel_path: PathBuf::from("objects/test"),
            entries: vec![0, 1],
            children: vec![],
            children_loaded: true,
            entries_loaded: true,
            ..Default::default()
        }],
        children_loaded: true,
        entries_loaded: true,
        ..Default::default()
    };

    assert_eq!(collect_bitmap_keys(&node, &entries), vec!["bitmap"]);
}

#[test]
fn folder_json_path_preserves_tag_extension_under_source_tree() {
    // Display paths are tag paths, separated by `\` on every host.
    let entry = TagEntry {
        key: "model".into(),
        display_path: "objects\\test\\spartans.model".into(),
        group_tag: u32::from_be_bytes(*b"hlmt"),
        group_name: Some("model".into()),
        location: TagEntryLocation::LooseFile(PathBuf::from("spartans.model")),
    };

    assert_eq!(
        tag_json_relative_path(&entry),
        ["objects", "test", "spartans.model.json"].iter().collect::<PathBuf>()
    );
}

#[test]
fn a_tags_output_folder_nests_by_its_tag_path_on_every_host() {
    let entry = TagEntry {
        key: "x".into(),
        display_path: "objects\\test\\x.bitmap".into(),
        group_tag: u32::from_be_bytes(*b"bitm"),
        group_name: Some("bitmap".into()),
        location: TagEntryLocation::LooseFile(PathBuf::from("x.bitmap")),
    };
    assert_eq!(
        crate::app::browser::tag_display_parent(&entry),
        ["objects", "test"].iter().collect::<PathBuf>()
    );
    let top = TagEntry { display_path: "x.bitmap".into(), ..entry };
    assert_eq!(crate::app::browser::tag_display_parent(&top), PathBuf::new());
}

// The browser tree lays out only the rows it can show.
//
// Tag rows below or above the clip rect are reserved as one block of space,
// and a folder that was wholly off screen is reserved at the height it had
// when last drawn. Neither may move a row: every test here compares what the
// viewport shows against the same frames drawn with skipping turned off,
// which lays out every row as the tree always did.

/// 40 top folders × 10 subfolders × 150 tags: 60,000 tags, 440 folders.
fn synthetic_entries() -> Vec<TagEntry> {
    let mut entries = Vec::new();
    for top in 0..40 {
        for sub in 0..10 {
            for tag in 0..150 {
                let path = format!("folder_{top:02}/sub_{sub:02}/tag_{tag:03}.biped");
                entries.push(TagEntry {
                    key: format!("file:{path}"),
                    display_path: format!(r"folder_{top:02}\sub_{sub:02}\tag_{tag:03}.biped"),
                    group_tag: u32::from_be_bytes(*b"bipd"),
                    group_name: Some("biped".to_owned()),
                    location: TagEntryLocation::LooseFile(path.into()),
                });
            }
        }
    }
    entries
}

struct Frame {
    /// The rows the viewport shows, as (label or key, top).
    visible: Vec<(String, f32)>,
    /// Every row laid out, visible or not.
    laid_out: usize,
    content_height: f32,
    /// The tops of the rows filled as the current tag or folder.
    current_rows: Vec<f32>,
}

/// One browser, drawn frame by frame, with skipping on or off.
struct Browser {
    ctx: egui::Context,
    tree: TagTree,
    entries: Vec<TagEntry>,
    /// A loose folder drawn through the lazy tree, which loads each folder's
    /// tags the first time it opens. `None` draws `tree` from `entries`.
    lazy_root: Option<std::path::PathBuf>,
    skips: bool,
    time: f64,
    /// Where the previous frame put each row, for aiming a click.
    last: Vec<(String, f32)>,
    content_height: f32,
    /// The offset the last frame was drawn at. A frame given no offset
    /// holds it, rather than leaving the scroll area free to move while a
    /// click is aimed at where a row was.
    offset: f32,
    /// The current tag or folder, as the panel names it.
    selected: Option<String>,
    free_scroll: bool,
}

impl Browser {
    fn new(skips: bool) -> Self {
        let entries = synthetic_entries();
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        Self {
            ctx,
            tree: crate::core::source::build_tree(&entries),
            entries,
            lazy_root: None,
            skips,
            time: 0.0,
            last: Vec::new(),
            content_height: 0.0,
            offset: 0.0,
            selected: None,
            free_scroll: false,
        }
    }

    fn frame(
        &mut self,
        offset: Option<f32>,
        filter: &str,
        events: Vec<egui::Event>,
        reveal: Option<Reveal<'_>>,
    ) -> Frame {
        self.time += 1.0 / 60.0;
        // A reveal scrolls the area itself, so its frames are left free.
        let offset = match (offset, reveal) {
            (Some(offset), _) => Some(self.resolve(offset)),
            (None, None) if !self.free_scroll => Some(self.offset),
            (None, None) => None,
            (None, Some(_)) => None,
        };
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 800.0),
            )),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        TREE_SKIPS_ROWS.with(|skips| skips.set(self.skips));
        TREE_ROWS_LAID_OUT.with(|count| count.set(0));
        TREE_ROW_TOPS.with(|tops| tops.borrow_mut().clear());
        let mut viewport = egui::Rect::NOTHING;
        let mut content_height = 0.0;
        let mut shown_offset = 0.0;
        let (tree, entries, lazy_root) = (&mut self.tree, &mut self.entries, &self.lazy_root);
        let selected = self.selected.as_deref();
        let names = crate::core::format::TagNameIndex::default();
        let mut load_requests = Vec::new();
        let output = crate::app::run_ui_test(&self.ctx, input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let mut area = crate::app::ScrollArea::vertical();
                if let Some(offset) = offset {
                    area = area.vertical_scroll_offset(offset);
                }
                let output = area.show(ui, |ui| {
                    if lazy_root.is_some() {
                        draw_tree_lazy(
                            ui,
                            tree,
                            entries,
                            selected,
                            filter,
                            false,
                            false,
                            &mut load_requests,
                            reveal,
                            BrowserSort::Natural,
                            true,
                            None,
                            None,
                            None,
                        );
                        return;
                    }
                    draw_tree(
                        ui,
                        tree,
                        entries,
                        selected,
                        filter,
                        FolderOpening::AllOpen,
                        false,
                        false,
                        false,
                        reveal,
                        BrowserSort::Natural,
                        true,
                        None,
                        false,
                        None,
                    );
                });
                viewport = output.inner_rect;
                shown_offset = output.state.clamped_offset().y;
                content_height = output.content_size.y;
            });
        });
        // What the frame asked to load, loaded once it has drawn, as the
        // browser's command does.
        if let Some(root) = lazy_root {
            super::load_lazy_folders(tree, entries, None, root, &names, &load_requests);
        }
        TREE_SKIPS_ROWS.with(|skips| skips.set(true));
        let tops = TREE_ROW_TOPS.with(|tops| std::mem::take(&mut *tops.borrow_mut()));
        let row_height = self.ctx.global_style().spacing.interact_size.y;
        let visible = tops
            .iter()
            .filter(|(_, top)| top + row_height > viewport.top() && *top < viewport.bottom())
            .cloned()
            .collect();
        self.last = tops;
        self.content_height = content_height;
        self.offset = offset.unwrap_or(shown_offset);
        let current_fill = self.ctx.global_style().visuals.selection.bg_fill.gamma_multiply(0.5);
        let current_rows = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect) if rect.fill == current_fill => Some(rect.rect.top()),
                _ => None,
            })
            .collect();
        Frame {
            visible,
            laid_out: TREE_ROWS_LAID_OUT.with(|count| count.get()),
            content_height,
            current_rows,
        }
    }

    /// The lazy tree over `root`, every folder closed and unloaded.
    fn lazy(root: &std::path::Path, skips: bool) -> Self {
        let mut browser = Self::new(skips);
        browser.entries.clear();
        browser.tree = crate::core::source::build_folder_directory_tree(root).unwrap();
        browser.lazy_root = Some(root.to_path_buf());
        browser
    }

    fn scrolled(&mut self, offset: f32) -> Frame {
        self.frame(Some(offset), "", Vec::new(), None)
    }

    /// `END` resolved against the last frame's content height.
    fn resolve(&self, offset: f32) -> f32 {
        if offset == END {
            (self.content_height - 790.0).max(0.0)
        } else {
            offset
        }
    }

    /// Press and release on the first row labelled `label`. Returns the
    /// release frame, the one the click lands on.
    fn click_row(&mut self, label: &str) -> Frame {
        let (_, top) = self
            .last
            .iter()
            .find(|(name, _)| name == label)
            .cloned()
            .unwrap_or_else(|| panic!("no `{label}` row was laid out"));
        let pos = egui::pos2(120.0, top + 6.0);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(
            None,
            "",
            vec![egui::Event::PointerMoved(pos), button(true)],
            None,
        );
        self.frame(None, "", vec![button(false)], None)
    }
}

fn assert_same_view(skipping: &Frame, full: &Frame, context: &str) {
    assert!(
        !full.visible.is_empty(),
        "{context}: the viewport showed nothing"
    );
    assert_eq!(
        skipping.content_height, full.content_height,
        "{context}: skipping changed the tree's total height"
    );
    assert_eq!(
        skipping.visible, full.visible,
        "{context}: skipping moved or dropped a visible row"
    );
}

/// `END` is the last screenful, whatever the content height is.
const END: f32 = f32::MAX;
const OFFSETS: [f32; 6] = [0.0, 1234.5, 90_000.0, 250_000.0, 500_000.0, END];

#[test]
fn skipping_rows_shows_what_laying_out_every_row_shows() {
    let mut skipping = Browser::new(true);
    let mut full = Browser::new(false);
    for offset in OFFSETS.into_iter().chain(OFFSETS.into_iter().rev()) {
        // Twice: the first frame at an offset may still lay out folders it
        // has no height for; the second must use them.
        for pass in 0..2 {
            let context = format!("offset {offset}, frame {pass}");
            assert_same_view(&skipping.scrolled(offset), &full.scrolled(offset), &context);
        }
    }
}

/// 60,440 rows, of which about 40 fit in the viewport. Laid out, every one
/// cost 18 ms a frame in a release build.
#[test]
fn an_expanded_tree_lays_out_only_the_rows_it_shows() {
    let mut browser = Browser::new(true);
    for offset in OFFSETS {
        browser.scrolled(offset);
        let start = Instant::now();
        let frame = browser.scrolled(offset);
        let elapsed = start.elapsed();
        eprintln!(
            "offset {offset}: {} rows laid out, {} visible, in {elapsed:?}",
            frame.laid_out,
            frame.visible.len()
        );
        assert!(
            frame.laid_out <= frame.visible.len() + 16,
            "offset {offset}: laid out {} rows to show {}",
            frame.laid_out,
            frame.visible.len()
        );
    }
}

/// A new query changes every folder's height, so a height cached under the
/// old one must not be reused.
#[test]
fn a_new_filter_does_not_reuse_heights_from_the_old_one() {
    let mut skipping = Browser::new(true);
    let mut full = Browser::new(false);
    for offset in OFFSETS {
        skipping.scrolled(offset);
    }
    for offset in [0.0, 5_000.0, END] {
        for pass in 0..2 {
            let context = format!("filtered, offset {offset}, frame {pass}");
            assert_same_view(
                &skipping.frame(Some(offset), "tag_01", Vec::new(), None),
                &full.frame(Some(offset), "tag_01", Vec::new(), None),
                &context,
            );
        }
    }
}

/// A folder collapsed and then scrolled away mid-animation: the heights its
/// ancestors had while it shrank are not the heights they end with, so none
/// of them may be cached.
#[test]
fn a_folder_scrolled_away_mid_animation_is_measured_again() {
    let mut skipping = Browser::new(true);
    let mut full = Browser::new(false);
    for browser in [&mut skipping, &mut full] {
        browser.scrolled(0.0);
        browser.click_row("sub_00");
        // One frame into the close animation, then scroll far past it.
        browser.frame(None, "", Vec::new(), None);
        browser.scrolled(200_000.0);
        // Let the animation finish while the folder is off screen.
        browser.time += 1.0;
    }
    for offset in [200_000.0, 0.0, 200_000.0, END] {
        assert_same_view(
            &skipping.scrolled(offset),
            &full.scrolled(offset),
            &format!("after the collapse, offset {offset}"),
        );
    }
}

/// Clicking a tag must not end the tree's draw early. When the rows after
/// the clicked one went undrawn for that frame, the content came up short,
/// the scroll area clamped its offset to fit, and the browser jumped until
/// the clicked row sat at the bottom of the viewport.
#[test]
fn clicking_a_tag_draws_the_rest_of_the_tree() {
    for skips in [true, false] {
        let mut browser = Browser::new(skips);
        browser.scrolled(90_000.0);
        let before = browser.scrolled(90_000.0);
        let (label, _) = before.visible[before.visible.len() / 2].clone();
        assert!(label.starts_with("file:"), "aimed at `{label}`, not a tag");
        let clicked = browser.click_row(&label);
        let context = format!("skips {skips}, clicking `{label}`");
        assert_eq!(
            clicked.content_height, before.content_height,
            "{context}: the tree came up short on the click frame"
        );
        assert_eq!(clicked.visible, before.visible, "{context}: rows moved");
    }
}

/// Revealing a tag scrolls to it even when its row lies in a run that was
/// reserved rather than laid out.
#[test]
fn revealing_a_skipped_tag_scrolls_it_into_view() {
    let mut browser = Browser::new(true);
    browser.scrolled(0.0);
    let key = "file:folder_30/sub_05/tag_100.biped";
    let ancestors = vec!["folder_30".to_owned(), "sub_05".to_owned()];
    let reveal = Reveal {
        key,
        remaining: &ancestors,
        folder: false,
    };
    let mut shown = false;
    for _ in 0..4 {
        let frame = browser.frame(None, "", Vec::new(), Some(reveal));
        shown = frame.visible.iter().any(|(name, _)| name == key);
    }
    assert!(shown, "the revealed tag never came into view");
}

/// The row of the current tag, or of the folder a folder tab shows, is
/// filled as selected; with no tab open, no row is.
#[test]
fn the_current_tag_or_folder_is_highlighted() {
    let mut browser = Browser::new(true);
    let mut current = |selected: Option<String>, row: &str| {
        browser.selected = selected;
        let frame = browser.scrolled(0.0);
        let top = browser.last.iter().find(|(name, _)| name == row).map(|(_, top)| *top);
        (frame.current_rows, top)
    };
    let tag = "file:folder_00/sub_00/tag_003.biped";
    let (rows, top) = current(Some(tag.to_owned()), tag);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!((rows[0] - top.unwrap()).abs() < 2.0, "{rows:?} is not the tag's row at {top:?}");

    let folder = folder_pane_key(std::path::Path::new("folder_00/sub_00"));
    let (rows, top) = current(Some(folder), "sub_00");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!((rows[0] - top.unwrap()).abs() < 2.0, "{rows:?} is not the folder's row at {top:?}");

    let (rows, _) = current(None, tag);
    assert!(rows.is_empty(), "a row is highlighted with no tab open: {rows:?}");
}

/// A folder tab's reveal opens the folders above it and scrolls its row
/// into view.
#[test]
fn revealing_a_folder_brings_its_row_into_view() {
    let mut browser = Browser::new(true);
    browser.scrolled(0.0);
    set_reveal_align(&browser.ctx, Some(egui::Align::Center));
    let ancestors = vec!["folder_30".to_owned()];
    let reveal = Reveal {
        key: "sub_05",
        remaining: &ancestors,
        folder: true,
    };
    let mut shown = false;
    for _ in 0..4 {
        let frame = browser.frame(None, "", Vec::new(), Some(reveal));
        // Folder rows are named by label alone; the first tag under it
        // says which `sub_05` came into view.
        shown = frame.visible.iter().any(|(name, _)| name == "file:folder_30/sub_05/tag_000.biped");
    }
    assert!(shown, "the revealed folder never came into view");
}

/// The reveal that follows the current tab scrolls no further than it
/// must, so a click on a row already in view leaves the tree where it is;
/// an explicit "Reveal in browser" centres its row.
#[test]
fn following_the_current_tab_leaves_a_row_in_view_where_it_is() {
    let key = "file:folder_00/sub_00/tag_020.biped";
    let ancestors = vec!["folder_00".to_owned(), "sub_00".to_owned()];
    let reveal = Reveal {
        key,
        remaining: &ancestors,
        folder: false,
    };
    let offset_after = |align| {
        let mut browser = Browser::new(true);
        let frame = browser.scrolled(0.0);
        assert!(frame.visible.iter().any(|(name, _)| name == key), "{key} starts in view");
        set_reveal_align(&browser.ctx, align);
        for _ in 0..4 {
            browser.frame(None, "", Vec::new(), Some(reveal));
        }
        browser.offset
    };
    assert_eq!(offset_after(None), 0.0, "following the tab moved a row that was in view");
    assert!(offset_after(Some(egui::Align::Center)) > 0.0, "an explicit reveal centres its row");
}

/// Revealing a tag in a folder the user collapsed, while that folder is off
/// screen: the reveal opens it, so it must be drawn, not reserved at the
/// height it had closed.
#[test]
fn revealing_into_a_collapsed_off_screen_folder_opens_it() {
    let mut browser = Browser::new(true);
    browser.scrolled(0.0);
    let offset = browser
        .last
        .iter()
        .find(|(name, _)| name == "folder_30")
        .map(|(_, top)| *top)
        .expect("folder_30 was laid out on the first frame");
    browser.scrolled(offset);
    browser.click_row("folder_30");
    browser.time += 1.0;
    let collapsed = browser.scrolled(0.0);
    assert!(
        !collapsed
            .visible
            .iter()
            .any(|(name, _)| name == "folder_30"),
        "folder_30 should be off screen before the reveal"
    );

    let key = "file:folder_30/sub_05/tag_100.biped";
    let ancestors = vec!["folder_30".to_owned(), "sub_05".to_owned()];
    let reveal = Reveal {
        key,
        remaining: &ancestors,
        folder: false,
    };
    let mut shown = false;
    for _ in 0..4 {
        let frame = browser.frame(None, "", Vec::new(), Some(reveal));
        shown = frame.visible.iter().any(|(name, _)| name == key);
    }
    assert!(shown, "the revealed tag never came into view");
}

/// The lazy tree (a loose folder with no index) skips the same way. Its
/// folders open closed and load on first open, so each is clicked open,
/// bottom up so the rows above keep their places.
#[test]
fn the_lazy_tree_skips_rows_without_moving_any() {
    let root = crate::core::test_kits::unique_temp_dir("baboon-lazy-virtualization");
    let header = tag_header(*b"bipd");
    for folder in 0..25 {
        let dir = root.join(format!("folder_{folder:02}"));
        std::fs::create_dir_all(&dir).unwrap();
        for tag in 0..80 {
            std::fs::write(dir.join(format!("tag_{tag:03}.biped")), header).unwrap();
        }
    }

    let mut skipping = Browser::lazy(&root, true);
    let mut full = Browser::lazy(&root, false);
    for browser in [&mut skipping, &mut full] {
        browser.scrolled(0.0);
        for folder in (0..25).rev() {
            browser.click_row(&format!("folder_{folder:02}"));
        }
        browser.time += 1.0;
        // A folder loads once the frame that drew it open is over, so the
        // last one clicked fills on the frame after that.
        browser.scrolled(0.0);
        browser.scrolled(0.0);
    }
    full.scrolled(END);
    let opened = full.scrolled(END);
    assert!(
        opened
            .visible
            .iter()
            // Keys are platform paths: `\` on Windows.
            .any(|(name, _)| name.replace('\\', "/").ends_with("folder_24/tag_079.biped")),
        "the last folder did not open: {:?}",
        opened.visible.last()
    );
    for offset in [0.0, 1234.5, 20_000.0, 35_000.0, END, 20_000.0, 0.0] {
        for pass in 0..2 {
            let context = format!("lazy, offset {offset}, frame {pass}");
            assert_same_view(&skipping.scrolled(offset), &full.scrolled(offset), &context);
        }
    }
    let frame = skipping.scrolled(20_000.0);
    assert!(
        frame.laid_out <= frame.visible.len() + 16,
        "laid out {} rows to show {}",
        frame.laid_out,
        frame.visible.len()
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Tags removed from folders far above the viewport — a delete, or a
/// refresh that found fewer — rebuild the tree. Heights cached for the old
/// tree must not reserve space for rows that are gone.
#[test]
fn a_rebuilt_tree_does_not_reuse_heights_from_the_old_one() {
    let mut skipping = Browser::new(true);
    let mut full = Browser::new(false);
    for offset in OFFSETS {
        skipping.scrolled(offset);
    }
    for browser in [&mut skipping, &mut full] {
        browser
            .entries
            .retain(|entry| !entry.display_path.starts_with(r"folder_02\sub_03\tag_1"));
        browser.tree = crate::core::source::build_tree(&browser.entries);
    }
    for offset in [500_000.0, END] {
        for pass in 0..2 {
            let context = format!("rebuilt, offset {offset}, frame {pass}");
            assert_same_view(&skipping.scrolled(offset), &full.scrolled(offset), &context);
        }
    }
}

#[test]
fn deleting_a_visible_tag_keeps_the_tree_scroll_position() {
    let mut browser = Browser::new(true);
    browser.scrolled(0.0);
    browser.scrolled(90_000.0);
    let before = browser.scrolled(90_000.0);
    let key = before.visible.iter().find(|(name, _)| name.starts_with("file:")).unwrap().0.clone();
    let offset = browser.offset;
    browser.entries.retain(|entry| entry.key != key);
    browser.tree = crate::core::source::build_tree(&browser.entries);
    browser.free_scroll = true;
    for _ in 0..4 {
        browser.frame(None, "", Vec::new(), None);
        assert!((browser.offset - offset).abs() <= 24.0, "deletion moved the scroll offset from {offset} to {}", browser.offset);
    }
}

#[test]
fn deleting_a_visible_loose_tag_keeps_the_lazy_tree_scroll_position() {
    let root = crate::core::test_kits::unique_temp_dir("baboon-delete-scroll");
    let dir = root.join("objects");
    std::fs::create_dir_all(&dir).unwrap();
    let header = tag_header(*b"bipd");
    for tag in 0..100 {
        std::fs::write(dir.join(format!("tag_{tag:03}.biped")), header).unwrap();
    }
    let mut browser = Browser::lazy(&root, true);
    browser.scrolled(0.0);
    browser.click_row("objects");
    browser.time += 1.0;
    browser.scrolled(0.0);
    browser.scrolled(0.0);
    let before = browser.scrolled(900.0);
    let key = before.visible.iter().find(|(name, _)| browser.entries.iter().any(|entry| entry.key == *name)).unwrap().0.clone();
    let entry = browser.entries.iter().find(|entry| entry.key == key).unwrap();
    let TagEntryLocation::LooseFile(path) = &entry.location else { panic!("loose tag"); };
    std::fs::remove_file(path).unwrap();
    let mut source = crate::core::source::LoadedSourceData {
        label: "delete scroll".into(),
        source: TagSource::LooseFolder { root: root.clone(), game: None, definitions_root: Default::default() },
        names: Default::default(), game: None,
        entries: std::mem::take(&mut browser.entries).into(),
        tree: std::mem::take(&mut browser.tree),
        group_tree: Default::default(), all_entries: Vec::new(),
        reverse_dependencies: None, initial_tag: None,
        key_hints: Default::default(), complete_scan: false, chosen_kit_layout: None,
    };
    assert!(source.remove_entry(&key, &[]));
    browser.entries = source.entries.to_vec();
    browser.tree = source.tree;
    browser.free_scroll = true;
    let offset = browser.offset;
    let mut offsets = Vec::new();
    for _ in 0..4 {
        browser.frame(None, "", Vec::new(), None);
        offsets.push(browser.offset);
    }
    let _ = std::fs::remove_dir_all(&root);
    assert!(offsets.iter().all(|after| (after - offset).abs() <= 24.0), "deletion moved the scroll offset from {offset} to {offsets:?}");
}
