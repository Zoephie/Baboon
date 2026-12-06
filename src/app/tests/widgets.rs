use super::*;
use crate::app::ui_kit::search_field::browser_search_field;
use crate::app::shell::frame::kit_banner::{
    EDITING_KIT_MENU_MIN_WIDTH, EditingKitMenuEntry, draw_kit_banner_tile,
    editing_kit_menu_row_with_read_only, editing_kit_menu_shortcuts,
    editing_kit_title_text_with_style, monitor_commands_for_game, path_rows_at_separators,
    terminal_line_color, terminal_line_is_strong, visible_builtin_editing_kit_shortcuts,
    visible_editing_kit_menu_entries,
};
use crate::app::shell::frame::tab_paint::page_outline_clips;
use crate::app::shell::frame::pane_header::{
    PANE_HEADER_ICON_SIZE, PANE_HEADER_WIDE_BREAKPOINT, pane_header_breadcrumbs,
    pane_header_inline_left_width, pane_header_input_stroke, pane_header_path_parts,
};

// Unit tests for top-level UI helpers.
// It owns test-only characterization and does not participate in runtime application behavior.

/// The sidebar's Tag Test row validates an overridden tool path on the click
/// that would act on it, not on every frame the row is drawn (WP04b-07).
/// The New Tag window's game list is read once, not once a frame (WP09a-03).
/// The welcome screen's recent list resolves a kit's tags folder from the
/// validation the app already ran, so painting the recents costs no directory walks
/// (WP11a-01). Before this it called the checked lookup for every profile on every
/// recent path on every frame: `is_dir`, `canonicalize` and a `read_dir`, and for a
/// root with no `tags` folder a `WalkDir` to depth three plus a
/// `find_first_named_directory` to depth four.
/// The settings kit list borrows: neither the profile list nor the cached kit layouts
/// are copied on a frame the user is not acting on (WP02c-01's allocation part -- the
/// per-frame whole-`GuiPrefs` draft that row also names is left as its own change).
#[test]
fn the_settings_kit_list_copies_nothing_while_it_is_open() {
    use crate::app::prefs::state::CustomEditingKitProfile;

    let mut h = Harness::new();
    for index in 0..3 {
        h.app.model.prefs.custom_editing_kit_profiles.push(CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id: format!("kit-{index}"),
            name: format!("Kit {index}"),
            game: GameId::Halo3,
            root: std::path::PathBuf::from(format!("/kits/{index}")),
            icon: None,
            tags_folder: None,
            data_folder: None,
        });
    }
    h.app.open_settings(Some(SettingsTab::EditingKits));
    h.idle(2);
    assert!(
        h.painted.iter().any(|text| text == "Kit 0"),
        "the kit rows are not being drawn, so the count below proves nothing: {:?}",
        h.painted
    );

    let before = crate::app::kits::editing_kits::kit_layout_clones();
    h.idle(6);
    assert_eq!(
        crate::app::kits::editing_kits::kit_layout_clones(),
        before,
        "six idle frames of the settings window cloned {} kit layouts out of the cache \
         to draw three rows",
        crate::app::kits::editing_kits::kit_layout_clones() - before
    );
}

/// The welcome screen's Start column lists the four ways to open a source,
/// then, under Editing Kits, each kit by name; the Recent column follows it.
/// A kit added to the preferences appears there, so the list is the
/// profiles', not a fixed one.
#[test]
fn the_welcome_start_column_lists_the_openers_then_the_editing_kits() {
    use crate::app::prefs::state::CustomEditingKitProfile;

    let mut h = Harness::new();
    let root = crate::core::test_kits::unique_temp_dir("welcome-start-column");
    std::fs::create_dir_all(root.join("tags")).unwrap();
    h.app.model.prefs.custom_editing_kit_profiles.push(CustomEditingKitProfile {
        recovery: Default::default(),
        read_only: false,
        git_tracked: false,
        id: "welcome-start-kit".to_owned(),
        name: "Welcome Start Kit".to_owned(),
        game: GameId::Halo3,
        root,
        icon: None,
        tags_folder: None,
        data_folder: None,
    });
    h.app.refresh_editing_kit_validation();
    h.idle(2);
    // Each row is looked for after the one before: the menu bar paints its
    // own "Editing Kits" ahead of the welcome card.
    let mut after = 0;
    for text in [
        "Start",
        "Open a tags folder…",
        "Open a single tag…",
        "Open a monolithic cache…",
        "Open a Campaign Evolved container…",
        "Editing Kits",
        "Welcome Start Kit",
        "Recent",
    ] {
        let found = h.painted[after..].iter().position(|painted| painted == text).unwrap_or_else(|| {
            panic!("{text:?} is not painted after {:?}: {:?}", h.painted.get(after.wrapping_sub(1)), h.painted)
        });
        after += found + 1;
    }
}

#[test]
fn the_welcome_screen_does_not_validate_kit_layouts_while_it_paints() {
    use crate::app::prefs::state::CustomEditingKitProfile;

    let mut h = Harness::new();
    let root = crate::core::test_kits::unique_temp_dir("welcome-recent-validation");
    let kit = root.join("H3EK");
    let tags = kit.join("tags");
    std::fs::create_dir_all(&tags).unwrap();
    std::fs::write(tags.join("a.biped"), []).unwrap();
    let profile = CustomEditingKitProfile {
        recovery: Default::default(),
        read_only: false,
        git_tracked: false,
        id: "welcome-h3".to_owned(),
        name: "Halo 3".to_owned(),
        game: GameId::Halo3,
        root: kit,
        icon: None,
        tags_folder: None,
        data_folder: None,
    };
    h.app.model.prefs.custom_editing_kit_profiles.push(profile.clone());
    h.app.model.prefs.recent_folders.push(tags.join("a.biped"));

    h.idle(2);
    assert!(
        h.painted.iter().any(|text| text == "a.biped"),
        "the recent path is not being painted, so the count below proves nothing: {:?}",
        h.painted
    );
    let before = crate::app::kits::editing_kits::layout_validations();
    h.idle(6);
    assert_eq!(
        crate::app::kits::editing_kits::layout_validations(),
        before,
        "six idle frames of the welcome screen walked {} kit layouts on disk to paint \
         an icon it could read from the cache",
        crate::app::kits::editing_kits::layout_validations() - before
    );

    // The counter does count the caller that legitimately walks a kit: the status
    // refresh, which is exactly the work the draw now reads the result of.
    h.app.refresh_editing_kit_validation();
    let after_refresh = crate::app::kits::editing_kits::layout_validations();
    assert!(
        after_refresh > before,
        "nothing validates any more, which would mean the cached lookup reads from \
         thin air"
    );
    // And with a cached layout in hand, painting the same screen walks nothing.
    h.idle(4);
    assert_eq!(
        crate::app::kits::editing_kits::layout_validations(),
        after_refresh,
        "the welcome screen kept walking kit layouts even with the cache filled"
    );

    // The checked lookup is still there for the callers that need a canonicalized
    // answer once -- a command-line launch, and the legacy-preferences import that
    // has to tell two kits sharing one root apart.
    let checked = crate::app::kits::editing_kits::profile_tags_folder_checked(&profile);
    assert_eq!(
        checked.file_name().and_then(|name| name.to_str()),
        Some("tags"),
        "the checked lookup is how a launch names a kit; it still walks the root and \
         answered {checked:?}"
    );
}

#[test]
fn the_new_tag_window_does_not_rescan_definitions_while_it_is_open() {
    let mut h = Harness::new();
    h.app.open_new_tag_dialog();
    h.idle(2);
    assert!(
        h.app
            .dialogs
            .get::<crate::app::tag_ops::NewTagDialog>()
            .is_some(),
        "the window is not open, so the check below proves nothing"
    );
    let before = crate::app::documents::saving::definition_game_scans();
    h.idle(6);
    assert_eq!(
        crate::app::documents::saving::definition_game_scans(),
        before,
        "six frames of an open, idle New Tag window read the definitions folder {} \
         more times",
        crate::app::documents::saving::definition_game_scans() - before
    );
    assert!(
        !crate::app::documents::saving::available_definition_games().is_empty(),
        "and the list it stopped rebuilding is still the list"
    );
}

#[test]
fn the_sidebar_validates_an_overridden_tool_path_when_it_is_clicked() {
    use crate::app::shell::shortcuts::AppShortcut;

    let kit = crate::app::loose_fixture::LooseKit::new("sidebar-tool-shortcut", "halo3_mcc");
    let mut h = Harness::new();
    kit.install(&mut h.app);
    h.app.model.prefs.double_click_to_open_tags = false;
    h.app.model.prefs.shortcut_overrides.insert(
        "builtin:tag_test".to_owned(),
        AppShortcut {
            id: "builtin:tag_test".to_owned(),
            kit: None,
            name: "Tag Test".to_owned(),
            path: kit.path("no_such_tool.exe"),
        },
    );

    // The section starts collapsed, as it does for a fresh install.
    h.idle(2);
    h.click("Shortcuts", 0);
    assert!(
        h.painted.iter().any(|text| text == "Tag Test"),
        "the row is not being drawn at all, so the check below proves nothing: {:?}",
        h.painted
    );
    let before = crate::core::app_shortcut::validation_probes();
    h.idle(5);
    assert_eq!(
        crate::core::app_shortcut::validation_probes(),
        before,
        "five idle frames asked the file system {} times whether a tool path is an \
         application, for a row that was only being drawn",
        crate::core::app_shortcut::validation_probes() - before
    );

    // The gate is still a gate: the click checks the path, and one that leads
    // nowhere is the only thing standing between this row and a launch.
    h.click("Tag Test", 0);
    assert_eq!(
        crate::core::app_shortcut::validation_probes(),
        before + 1,
        "either the click did not check the path, or every frame of the click \
         sequence checked it again"
    );
}

#[test]
fn editing_kit_read_only_titles_use_a_muted_suffix_without_changing_the_name() {
    let style = foundation_style();
    for read_only in [false, true] {
        let egui::WidgetText::LayoutJob(job) =
            editing_kit_title_text_with_style(&style, "Protected kit", read_only, 14.0, true)
        else {
            panic!("expected styled title");
        };
        assert_eq!(
            job.text,
            if read_only {
                "Protected kit (read-only)"
            } else {
                "Protected kit"
            }
        );
        assert_eq!(job.sections[0].format.color, text_dark());
        if read_only {
            assert_eq!(
                job.sections[1].format.color,
                text_dark().gamma_multiply(0.5)
            );
        }
    }
    let ctx = egui::Context::default();
    ctx.set_global_style(style);
    let output = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            editing_kit_menu_row_with_read_only(ui, "Protected kit", "EK", None, true, true, true);
            draw_kit_banner_tile(ui, "Protected kit", "C:/Kits/Protected", None, true);
        });
    });
    assert_eq!(
        output
            .shapes
            .iter()
            .filter(|shape| matches!(&shape.shape,
        egui::Shape::Text(text) if text.galley.text() == "Protected kit (read-only)"))
            .count(),
        2
    );
}

/// Each stretch of a page outline is stroked once: the clips round the
/// active tab's opening share no area, and together they leave out only
/// the opening.
#[test]
fn the_page_outline_clips_round_a_tab_do_not_overlap() {
    let rect = egui::Rect::from_min_max(egui::pos2(0.0, 20.0), egui::pos2(400.0, 300.0));
    let opening = egui::Rect::from_min_max(egui::pos2(41.0, 18.0), egui::pos2(119.0, 22.0));
    let clips = page_outline_clips(rect, opening);
    for (index, a) in clips.iter().enumerate() {
        for b in &clips[index + 1..] {
            let overlap = a.intersect(*b);
            assert!(
                overlap.width() <= 0.0 || overlap.height() <= 0.0,
                "{a:?} and {b:?} overlap in {overlap:?}, so that stretch is stroked twice"
            );
        }
    }
    let area: f32 = clips.iter().map(|clip| clip.area()).sum();
    let opening_in_rect = opening.intersect(rect);
    assert!((area + opening_in_rect.area() - rect.area()).abs() < 0.01);
}

/// A kit that fails validation is drawn muted, not exactly like a row that
/// can be picked; only the hover used to tell them apart.
#[test]
fn a_disabled_editing_kit_menu_row_paints_muted() {
    let ctx = egui::Context::default();
    ctx.set_global_style(foundation_style());
    for enabled in [true, false] {
        let output = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                editing_kit_menu_row_with_read_only(ui, "Broken kit", "BK", None, false, enabled, false);
            });
        });
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text),
                _ => None,
            })
            .collect();
        let fallback = texts
            .iter()
            .find(|text| text.galley.text() == "BK")
            .expect("the fallback icon text is painted");
        let title = texts
            .iter()
            .find(|text| text.galley.text() == "Broken kit")
            .expect("the title is painted");
        let title_colour = title
            .override_text_color
            .unwrap_or(title.galley.job.sections[0].format.color);
        if enabled {
            assert_eq!(fallback.galley.job.sections[0].format.color, text_dark());
            assert_eq!(title_colour, text_dark());
        } else {
            assert_eq!(fallback.galley.job.sections[0].format.color, text_dark().gamma_multiply(0.5));
            assert_eq!(title_colour, text_dark().gamma_multiply(0.5));
        }
    }
}

#[test]
fn kit_banner_keeps_its_height_and_caps_text_when_narrowed() {
    let title = "An editing kit with a deliberately very long descriptive title";
    let path = r"C:\Editing Kits\A Very Long Kit Name\nested\deep\more\directories\even\more\folders\with\a\particularly\long\final\directory\before\the\tags";
    for width in [140.0, 220.0, 330.0, 600.0] {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut height = 0.0;
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width + 16.0, 200.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.set_width(width);
                    let top = ui.cursor().top();
                    draw_kit_banner_tile(ui, title, path, None, false);
                    height = ui.cursor().top() - top - ui.spacing().item_spacing.y;
                });
            },
        );
        assert!(
            (height - 88.0).abs() < 0.1,
            "banner height at {width}px: {height}"
        );
        let text: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text),
                _ => None,
            })
            .collect();
        let heading = text
            .iter()
            .find(|text| text.galley.job.text == title)
            .unwrap();
        let location = text
            .iter()
            .find(|text| text.galley.job.text.replace('\n', "") == path)
            .unwrap();
        assert_eq!(heading.galley.rows.len(), 1);
        assert!(location.galley.rows.len() <= 3);
        if width == 220.0 {
            assert_eq!(location.galley.rows.len(), 3);
            assert!(location.galley.elided && heading.galley.elided);
        }
    }
}

/// A banner path breaks before a separator, never inside a folder name,
/// unless the folder alone is wider than the row.
#[test]
fn banner_paths_break_before_separators() {
    let by_chars = |text: &str| text.chars().count() as f32;
    let path = r"C:\Program Files (x86)\Steam\steamapps\common\H2R";
    assert_eq!(
        path_rows_at_separators(path, 24.0, by_chars),
        "C:\\Program Files (x86)\n\\Steam\\steamapps\\common\n\\H2R"
    );
    assert_eq!(path_rows_at_separators(path, 200.0, by_chars), path);
    assert_eq!(path_rows_at_separators("/a/b", 1.0, by_chars), "/a\n/b");
}

#[test]
fn shared_browser_buttons_use_standard_point_sizes() {
    for scale in [MIN_UI_SCALE, MAX_UI_SCALE] {
        let ctx = egui::Context::default();
        ctx.set_zoom_factor(scale);
        let mut mode_rect = egui::Rect::NOTHING;
        let mut menu_rect = egui::Rect::NOTHING;

        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(320.0, 100.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        mode_rect = selectable_icon_text_button(
                            ui,
                            ButtonIcon::FolderOpen,
                            "Folders",
                            true,
                        )
                        .rect;
                        menu_rect = icon_menu_button(ui, ButtonIcon::Sort, "Sort", |_| {}).rect;
                    });
                });
            },
        );

        assert_eq!(mode_rect.height(), BUTTON_HEIGHT);
        assert_eq!(menu_rect.size(), ICON_BUTTON_SIZE);
    }
}

#[test]
fn scrolling_dropdown_matches_button_height() {
    let ctx = egui::Context::default();
    ctx.set_global_style(foundation_style());
    let mut dropdown_height = 0.0;
    let _ = crate::app::run_ui_test(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(320.0, 100.0),
            )),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                dropdown_height = combo_box_with_wheel_step(
                    ui,
                    crate::app::ui_kit::ValueComboBox::from_id_salt("button_height_test").selected_text("0. default"),
                    |_| {},
                    |delta| combo_scroll_next_index(0, 1, delta),
                )
                .0
                .response
                .rect
                .height();
            });
        },
    );
    assert_eq!(dropdown_height, BUTTON_HEIGHT);
}

#[test]
fn pane_header_breadcrumbs_accumulate_clickable_folder_paths() {
    let (breadcrumbs, title) = pane_header_path_parts(r"objects\characters\brute\brute.biped");

    assert_eq!(title, "brute.biped");
    assert_eq!(
        breadcrumbs,
        vec![
            ("objects".to_owned(), PathBuf::from("objects")),
            (
                "characters".to_owned(),
                PathBuf::from("objects").join("characters"),
            ),
            (
                "brute".to_owned(),
                PathBuf::from("objects").join("characters").join("brute"),
            ),
        ]
    );
}

#[test]
fn pane_header_two_line_title_is_centered_inside_the_icon_height() {
    let ctx = egui::Context::default();
    let mut icon_rect = egui::Rect::NOTHING;
    let mut title_rect = egui::Rect::NOTHING;
    let breadcrumbs = vec![
        ("objects".to_owned(), PathBuf::from("objects")),
        (
            "characters".to_owned(),
            PathBuf::from("objects").join("characters"),
        ),
        (
            "brute".to_owned(),
            PathBuf::from("objects").join("characters").join("brute"),
        ),
    ];

    let _ = crate::app::run_ui_test(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(500.0, 100.0),
            )),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| {
                    (icon_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(PANE_HEADER_ICON_SIZE), Sense::hover());
                    title_rect = ui
                        .vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            pane_header_breadcrumbs(ui, &breadcrumbs);
                            ui.label(
                                RichText::new("brute.model")
                                    .size(15.0)
                                    .strong()
                                    .color(text_dark()),
                            );
                        })
                        .response
                        .rect;
                });
            });
        },
    );

    assert!(title_rect.height() <= PANE_HEADER_ICON_SIZE);
    assert!((title_rect.center().y - icon_rect.center().y).abs() <= 0.5);
}

#[test]
fn pane_headers_share_the_same_narrow_action_breakpoint() {
    assert_eq!(
        pane_header_inline_left_width(PANE_HEADER_WIDE_BREAKPOINT - 1.0, 205.0),
        None
    );
    assert_eq!(
        pane_header_inline_left_width(PANE_HEADER_WIDE_BREAKPOINT, 205.0),
        Some(375.0)
    );
}

#[test]
fn custom_header_inputs_use_standard_hover_and_focus_strokes() {
    let ctx = egui::Context::default();
    let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            assert_eq!(
                pane_header_input_stroke(ui, false, false),
                Stroke::new(1.0_f32, foundation_input_edge())
            );
            assert_eq!(
                pane_header_input_stroke(ui, true, false),
                ui.visuals().widgets.hovered.bg_stroke
            );
            assert_eq!(
                pane_header_input_stroke(ui, true, true),
                ui.visuals().selection.stroke
            );
        });
    });
}

#[test]
fn editing_kit_menu_uses_each_shortcut_once_in_reverse_engine_order() {
    let games: Vec<&str> = editing_kit_menu_shortcuts()
        .map(|shortcut| shortcut.game.as_str())
        .collect();

    assert_eq!(
        games,
        vec![
            "haloce_evolved",
            "halo2amp_mcc",
            "halo4_mcc",
            "haloreach_mcc",
            "halo3odst_mcc",
            "halo3_mcc",
            "halo2_mcc",
            "haloce_mcc",
        ]
    );
    assert_eq!(
        games
            .iter()
            .map(|game| game_display_name(game))
            .collect::<Vec<_>>(),
        vec![
            "Halo: Campaign Evolved",
            "Halo 2 Anniversary Multiplayer",
            "Halo 4",
            "Halo: Reach",
            "Halo 3: ODST",
            "Halo 3",
            "Halo 2",
            "Halo: Combat Evolved",
        ]
    );
    assert_eq!(
        games.iter().copied().collect::<HashSet<_>>().len(),
        games.len()
    );
    assert_eq!(games.len(), EDITING_KIT_SHORTCUTS.len());
}

#[test]
fn editing_kit_menu_filters_invalid_built_ins_without_reordering_valid_ones() {
    let root = crate::core::test_kits::guarded_temp_dir("visible-kits");
    let h2 = root.join("h2");
    let h4 = root.join("h4");
    let invalid = root.join("h3");
    std::fs::create_dir_all(h2.join("tags")).unwrap();
    std::fs::create_dir_all(h4.join("tags")).unwrap();
    std::fs::create_dir_all(&invalid).unwrap();
    let paths = HashMap::from([
        (GameId::Halo2, h2),
        (GameId::Halo4, h4),
        (GameId::Halo3, invalid),
    ]);

    let validation = EditingKitValidationCache::new(&paths, &[]);
    let games = visible_builtin_editing_kit_shortcuts(&validation)
        .into_iter()
        .map(|shortcut| shortcut.game.as_str())
        .collect::<Vec<_>>();
    assert_eq!(games, vec!["halo4_mcc", "halo2_mcc"]);
}

#[test]
fn shared_menu_entries_put_custom_profiles_first_in_creation_order() {
    let root = crate::core::test_kits::guarded_temp_dir("menu-order");
    let h2 = root.join("h2");
    std::fs::create_dir_all(h2.join("tags")).unwrap();
    let profiles = vec![
        CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id: "one".to_owned(),
            name: "First".to_owned(),
            game: GameId::Halo3,
            root: root.join("temporarily-missing-one"),
            icon: None,
            tags_folder: None,
            data_folder: None,
        },
        CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id: "two".to_owned(),
            name: "Second".to_owned(),
            game: GameId::HaloReach,
            root: root.join("temporarily-missing-two"),
            icon: None,
            tags_folder: None,
            data_folder: None,
        },
    ];
    let paths = HashMap::from([(GameId::Halo2, h2)]);
    let validation = EditingKitValidationCache::new(&paths, &profiles);
    let entries = visible_editing_kit_menu_entries(&profiles, &validation);

    assert!(matches!(
        &entries[0],
        EditingKitMenuEntry::Custom(profile) if profile.id == "one"
    ));
    assert!(matches!(
        &entries[1],
        EditingKitMenuEntry::Custom(profile) if profile.id == "two"
    ));
    assert!(matches!(
        entries[2],
        EditingKitMenuEntry::BuiltIn(shortcut) if shortcut.game == GameId::Halo2
    ));
    assert_eq!(entries.len(), 3);
}

#[test]
fn editing_kit_menu_games_have_distinct_embedded_primary_icons() {
    let mut icons: HashSet<&'static [u8]> = HashSet::new();

    for shortcut in editing_kit_menu_shortcuts() {
        let bytes = get_game_banner_bytes(Some(shortcut.game));
        let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .unwrap_or_else(|error| panic!("{} icon is not a valid PNG: {error}", shortcut.game));
        assert_eq!(
            image.width(),
            image.height(),
            "{} icon is not square",
            shortcut.game
        );
        assert!(
            image.width() >= 200,
            "{} icon is too small for DPI-aware downsampling",
            shortcut.game
        );
        assert!(
            icons.insert(bytes),
            "{} reuses another editing kit's primary icon",
            shortcut.game
        );
    }

    assert_eq!(icons.len(), EDITING_KIT_SHORTCUTS.len());
}

#[test]
fn editing_kit_menu_rows_keep_icons_aligned_and_separators_outside_click_targets() {
    for scale in [MIN_UI_SCALE, MAX_UI_SCALE] {
        let ctx = egui::Context::default();
        ctx.set_zoom_factor(scale);
        let mut first_row = egui::Rect::NOTHING;
        let mut separator = egui::Rect::NOTHING;
        let mut second_row = egui::Rect::NOTHING;

        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(360.0, 160.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.set_min_width(EDITING_KIT_MENU_MIN_WIDTH);
                    first_row =
                        editing_kit_menu_row_with_read_only(ui, "Halo 4", "H4", None, false, true, false)
                            .rect;
                    separator = ui.separator().rect;
                    second_row = editing_kit_menu_row_with_read_only(
                        ui,
                        "Halo 2 Anniversary Multiplayer",
                        "H2A",
                        None,
                        false,
                        true,
                        false,
                    )
                    .rect;
                });
            },
        );

        // Checked against what the rows painted, not the layout's own
        // arithmetic: the fallback icon text and the titles where they
        // landed.
        let painted = |needle: &str| {
            output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == needle => {
                        Some(text.visual_bounding_rect())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{needle} is not painted at {scale}"))
        };
        let (first_icon, second_icon) = (painted("H4"), painted("H2A"));
        let (first_title, second_title) =
            (painted("Halo 4"), painted("Halo 2 Anniversary Multiplayer"));
        assert!(
            (first_icon.center().x - second_icon.center().x).abs() < 1.0,
            "icons {first_icon:?} and {second_icon:?} are not in one column at {scale}"
        );
        assert!(
            (first_title.left() - second_title.left()).abs() < 1.0,
            "titles {first_title:?} and {second_title:?} do not start level at {scale}"
        );
        assert!(first_row.contains(first_icon.center()) && second_row.contains(second_icon.center()));
        assert!(first_icon.right() < first_title.left(), "the icon runs into the title at {scale}");
        assert!(first_row.max.y <= separator.min.y);
        assert!(separator.max.y <= second_row.min.y);
    }
}

#[test]
fn terminal_line_visuals_are_distinct_by_severity() {
    let normal = terminal_line_color(TerminalLineSeverity::Normal);
    assert_eq!(terminal_line_color(TerminalLineSeverity::Summary), normal);
    assert_ne!(terminal_line_color(TerminalLineSeverity::Warning), normal);
    assert_ne!(terminal_line_color(TerminalLineSeverity::Error), normal);
    assert_ne!(terminal_line_color(TerminalLineSeverity::Success), normal);
    assert!(terminal_line_is_strong(TerminalLineSeverity::Summary));
    assert!(terminal_line_is_strong(TerminalLineSeverity::Error));
    assert!(!terminal_line_is_strong(TerminalLineSeverity::Warning));
    assert!(!terminal_line_is_strong(TerminalLineSeverity::Success));
    assert!(!terminal_line_is_strong(TerminalLineSeverity::Normal));
}

#[test]
fn monitor_commands_are_game_specific() {
    assert_eq!(
        monitor_commands_for_game(Some(GameId::Halo2)),
        &[
            "monitor-bitmaps",
            "monitor-bitmaps-data-and-tags",
            "monitor-models",
            "monitor-structures",
        ]
    );
    assert_eq!(
        monitor_commands_for_game(Some(GameId::Halo4)),
        &["monitor-bitmaps", "monitor-strings"]
    );
    assert!(monitor_commands_for_game(Some(GameId::HaloCe)).is_empty());
    assert!(monitor_commands_for_game(None).is_empty());
}

/// A probe the UI asks every frame is answered from memory for a second,
/// then asked again, so a file appearing outside Baboon still shows up.
#[test]
fn a_rechecked_probe_runs_at_most_once_a_second() {
    let ctx = egui::Context::default();
    let probes = std::cell::Cell::new(0);
    let ask = |time: f64| {
        let mut answer = false;
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |_| {
                answer = crate::app::ui_kit::file_cache::recheck_cached(&ctx, "probe", || {
                    probes.set(probes.get() + 1);
                    probes.get() > 1
                });
            },
        );
        answer
    };
    assert!(!ask(10.0));
    assert!(
        !ask(10.5),
        "within the second: the first answer, not asked again"
    );
    assert_eq!(probes.get(), 1);
    assert!(ask(11.5), "after it: asked again, and the new answer used");
    assert_eq!(probes.get(), 2);
}

#[test]
fn browser_search_clear_works_in_sidebar_and_folder_widths() {
for width in [220.0, 720.0] {
    let ctx = egui::Context::default();
    ctx.set_fonts(foundation_fonts());
    ctx.set_global_style(foundation_style());
    let mut filter = "brute".to_owned();
    let frame = |filter: &mut String, events| {
        let mut response = None;
        let _ = crate::app::run_ui_test(&ctx, 
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1000.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                            ui.cursor().min,
                            Vec2::new(width, 100.0),
                        )),
                        |ui| {
                            response = Some(browser_search_field(ui, "test_search", filter, "Search tags"));
                        },
                    );
                });
            },
        );
        response.unwrap()
    };
    let response = frame(&mut filter, Vec::new());
    let pos = egui::pos2(response.rect.right() - 10.0, response.rect.center().y);
    frame(&mut filter, vec![egui::Event::PointerMoved(pos), primary(pos, true)]);
    let cleared = frame(&mut filter, vec![primary(pos, false)]);
    assert!(filter.is_empty());
    assert!(cleared.changed(), "clearing must notify the filter cache");
    assert!(ctx.memory(|memory| memory.focused()).is_some());
    assert!((cleared.rect.width() - response.rect.width()).abs() < 0.1);
}
}

// The welcome screen's UI scale slider, driven with real pointer input.
//
// The slider sets the zoom factor of the window it is drawn in. Applying the
// value while the drag was live rescaled the slider under the pointer, so the
// handle slid away from the cursor and the scale could not be aimed at all.

/// One frame with `events` delivered to it, standing in for the wizard: the
/// slider edits `pending`, and the rule decides when that reaches `live`.
fn frame(
    ctx: &egui::Context,
    pending: &mut f32,
    live: &mut f32,
    events: Vec<egui::Event>,
    pointer: Option<egui::Pos2>,
) -> egui::Rect {
    let mut rect = egui::Rect::NOTHING;
    let mut events = events;
    if let Some(pos) = pointer {
        events.insert(0, egui::Event::PointerMoved(pos));
    }
    let _ = crate::app::run_ui_test(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(600.0, 200.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let response = plain_railed_slider(
                    ui,
                    egui::Slider::new(pending, MIN_UI_SCALE..=MAX_UI_SCALE).show_value(false),
                    true,
                    editor_bg(),
                );
                rect = response.rect;
                if crate::app::shell::first_run::commit_ui_scale_now(&response, *pending, *live) {
                    *live = *pending;
                }
            });
        },
    );
    rect
}

/// The reported interaction: grab the handle, drag it, let go. The window must
/// not be rescaled until the release, however many frames the drag spans.
#[test]
fn the_scale_is_applied_when_the_drag_ends_not_while_it_lasts() {
    let ctx = egui::Context::default();
    let (mut pending, mut live) = (DEFAULT_UI_SCALE, DEFAULT_UI_SCALE);

    // Lay out once to learn where the slider is.
    let rect = frame(&ctx, &mut pending, &mut live, Vec::new(), None);
    assert!(rect.width() > 20.0, "the slider was laid out");

    let start = egui::pos2(rect.center().x, rect.center().y);
    frame(
        &ctx,
        &mut pending,
        &mut live,
        vec![primary(start, true)],
        Some(start),
    );

    // Drag in steps, as a pointer does. Every frame that moves the value is a
    // frame that must not rescale the window.
    let mut moved = false;
    for step in 1..=4 {
        let at = egui::pos2(start.x - step as f32 * 12.0, start.y);
        let before = pending;
        frame(&ctx, &mut pending, &mut live, Vec::new(), Some(at));
        moved |= pending != before;
        assert_eq!(
            live, DEFAULT_UI_SCALE,
            "frame {step} of the drag rescaled the window mid-drag (slider {before} -> {pending})"
        );
    }
    assert!(
        moved,
        "the drag actually moved the slider — otherwise this proves nothing"
    );

    let end = egui::pos2(start.x - 48.0, start.y);
    frame(
        &ctx,
        &mut pending,
        &mut live,
        vec![primary(end, false)],
        Some(end),
    );
    assert_eq!(
        live, pending,
        "releasing applies exactly the scale the user aimed at"
    );
    assert_ne!(live, DEFAULT_UI_SCALE, "and that is not where it started");
}

/// A click that never crosses the drag threshold still has to arrive. Waiting for
/// a drag-stopped event that never comes would leave the slider showing a scale
/// the window never took.
/// Press and release are separate frames: a click lasts tens of milliseconds and
/// the app redraws throughout. (egui moves a slider on the frames *after* the
/// press, so a press and release collapsed into one frame moves nothing at all —
/// that is the synthetic input being unrealistic, not the widget.)
#[test]
fn a_click_on_the_track_is_not_swallowed() {
    let ctx = egui::Context::default();
    let (mut pending, mut live) = (DEFAULT_UI_SCALE, DEFAULT_UI_SCALE);
    let rect = frame(&ctx, &mut pending, &mut live, Vec::new(), None);
    let at = egui::pos2(rect.left() + rect.width() * 0.85, rect.center().y);

    frame(
        &ctx,
        &mut pending,
        &mut live,
        vec![primary(at, true)],
        Some(at),
    );
    frame(
        &ctx,
        &mut pending,
        &mut live,
        vec![primary(at, false)],
        Some(at),
    );

    assert_ne!(pending, DEFAULT_UI_SCALE, "the click moved the slider");
    assert_eq!(live, pending, "and the window followed it");
}
