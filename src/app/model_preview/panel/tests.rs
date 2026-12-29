//! The page's layout, its menus and the section chrome, drawn without a kit
//! and without a renderer.

use blam_tags::game::GameId;
use eframe::egui;
use eframe::egui::Vec2;

use super::games::draws_textures;
use super::view_menu::{
    ModelViewCheckboxIcon, draw_marker_filter_field, draw_model_view_settings_menu, model_view_icon_checkbox,
    object_bounding_sphere,
};
use super::*;
use crate::app::Baboon;
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::model_preview::state::{MIN_MODEL_SETUP_WIDTH, ModelPreviewState, ModelShading};
use crate::app::ui_kit::button_icons::{ButtonIcon, selectable_icon_text_button};
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::app::ui_kit::radio::RadioUi as _;
use crate::app::ui_kit::style::{BUTTON_HEIGHT, foundation_fonts};

/// The cards split the page with nothing over: the animation player along
/// the bottom, the setup's column (its cards and tab strip) as wide as asked
/// within its clamp, and the viewport taking the rest.
#[test]
fn panel_rects_split_the_page_and_clamp_the_sidebar() {
    use crate::app::ui_kit::dock::TAB_RAIL_WIDTH;
    use crate::app::ui_kit::pane_grid::Side;
    let page = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), Vec2::new(1_400.0, 900.0));
    let column_width = |rects: &PanelRects| rects.setup.column(Side::Right).expect("the setup's column").rect.width();
    let rects = test_panel_rects(page, 360.0);
    let right = rects.setup.column(Side::Right).expect("the setup's column");
    assert!(rects.setup.column(Side::Left).is_none(), "every tab starts on the right");
    assert_eq!(right.rect.width(), 360.0 + TAB_RAIL_WIDTH);
    assert_eq!(rects.animation.bottom(), page.bottom());
    assert_eq!(rects.animation.width(), page.width());
    assert_eq!(rects.animation.height(), super::animation::animation_card_height(page.width()));
    let preview = rects.setup.main;
    assert_eq!(preview.left(), page.left());
    assert_eq!(right.rect.right(), page.right());
    assert_eq!(preview.right(), right.handle.left());
    assert_eq!(right.handle.right(), right.rect.left());
    assert_eq!(preview.bottom() + MODEL_PREVIEW_SECTION_GAP, rects.animation.top());
    assert_eq!(preview.width() + right.handle.width() + right.rect.width(), page.width());
    // Too narrow: the column keeps its least width.
    assert_eq!(column_width(&test_panel_rects(page, 10.0)), MIN_MODEL_SETUP_WIDTH + TAB_RAIL_WIDTH);
    // Too wide: the viewport keeps its own.
    assert_eq!(test_panel_rects(page, 5_000.0).setup.main.width(), MIN_MODEL_VIEWPORT_WIDTH);
    assert_eq!(column_width(&test_panel_rects(page, f32::NAN)), MIN_MODEL_SETUP_WIDTH + TAB_RAIL_WIDTH);
}

#[test]
fn section_body_stays_below_header_inside_a_horizontal_row() {
    let context = egui::Context::default();
    context.set_fonts(foundation_fonts());
    let mut header_rect = None;
    let mut body_rect = None;
    let _ = crate::app::run_ui_test(
        &context,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(800.0, 600.0),
            )),
            ..Default::default()
        },
        |context| {
            egui::CentralPanel::default().show(context, |ui| {
                ui.horizontal(|ui| {
                    ui.allocate_ui(Vec2::new(360.0, 0.0), |ui| {
                        draw_model_preview_section(
                            ui,
                            "Model Preview",
                            None,
                            |ui, part| match part {
                                ModelPreviewSectionPart::Header => {
                                    header_rect = Some(ui.max_rect())
                                }
                                ModelPreviewSectionPart::Body => body_rect = Some(ui.max_rect()),
                            },
                        );
                    });
                });
            });
        },
    );

    let header_rect = header_rect.expect("header was drawn");
    let body_rect = body_rect.expect("body was drawn");
    assert!(body_rect.min.y >= header_rect.max.y);
    // The preview viewport now reaches the card edge; the title retains
    // its 8-point header inset.
    assert!((header_rect.min.x - body_rect.min.x - 8.0).abs() < 1.0);
}

fn bitmap_header_control_rows(screen_width: f32, wrap_width: f32) -> (f32, f32) {
    let context = egui::Context::default();
    let mut left_y = 0.0;
    let mut right_y = 0.0;
    let _ = crate::app::run_ui_test(
        &context,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(screen_width, 160.0),
            )),
            ..Default::default()
        },
        |context| {
            egui::CentralPanel::default().show(context, |ui| {
                draw_model_preview_section_with_header_wrap(
                    ui,
                    SectionKind::Bitmap,
                    "Bitmap Preview",
                    Some(1.0),
                    Some(wrap_width),
                    |ui, part| {
                        if part == ModelPreviewSectionPart::Header {
                            left_y = ui.button("Selector").rect.center().y;
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    right_y = ui.button("Actions").rect.center().y;
                                },
                            );
                        }
                    },
                );
            });
        },
    );
    (left_y, right_y)
}

#[test]
fn bitmap_header_moves_actions_to_a_second_row_below_its_wrap_width() {
    let (wide_left, wide_right) = bitmap_header_control_rows(640.0, 400.0);
    assert!((wide_left - wide_right).abs() < 1.0);

    let (narrow_left, narrow_right) = bitmap_header_control_rows(320.0, 400.0);
    assert!(narrow_right > narrow_left + BUTTON_HEIGHT);
}

#[test]
fn model_geometry_uses_the_model_preview_tab_name() {
    assert_eq!(
        preview_panel_title(u32::from_be_bytes(*b"hlmt")),
        "Model Preview"
    );
    assert_eq!(
        preview_panel_title(u32::from_be_bytes(*b"mode")),
        "Model Preview"
    );
    assert_eq!(
        preview_panel_title(u32::from_be_bytes(*b"coll")),
        "Collision Model"
    );
}

/// The games whose materials the preview resolves to textures. Campaign
/// Evolved's and Halo 5's shaders are not read, and a mesh that is no tag has
/// none.
#[test]
fn textured_shading_is_limited_to_supported_editing_kits() {
    for game in GameId::ALL.into_iter().chain([GameId::Halo5]) {
        let plain = matches!(game, GameId::CampaignEvolved | GameId::Halo5 | GameId::HaloCeSpeartest);
        assert_eq!(draws_textures(Some(game)), !plain, "{game:?}");
    }
    assert!(!draws_textures(None));
}

/// A shading choice is a row of the Shading menu itself. egui keeps one popup
/// open at a time, so a choice in a list of its own would close the menu.
/// Game Shaders is one of the choices, and picking it turns the game's shaders
/// on.
#[test]
fn a_shading_choice_is_picked_inside_the_shading_menu() {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    ctx.set_global_style(crate::app::foundation_style());
    let mut state = ModelPreviewState::default();
    let mut prefs = ViewportPrefs::default();
    let target = ModelShading::GameShaders;
    assert_ne!(state.shading(), target);
    let mut time = 0.0;
    type Painted = Vec<(String, egui::Rect)>;
    let mut frame = |events: Vec<egui::Event>, state: &mut ModelPreviewState| -> Painted {
        time += 0.1;
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(800.0, 900.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_model_view_settings_menu(ui, state, &mut prefs, Some(GameId::Halo3), false, false);
                });
            },
        );
        crate::app::painted_texts(&output)
            .into_iter()
            .map(|(text, rect)| (text.trim().to_owned(), rect))
            .collect()
    };
    fn click(
        frame: &mut impl FnMut(Vec<egui::Event>, &mut ModelPreviewState) -> Vec<(String, egui::Rect)>,
        at: egui::Pos2,
        state: &mut ModelPreviewState,
    ) -> Vec<(String, egui::Rect)> {
        for step in 1..=3 {
            frame(
                vec![egui::Event::PointerMoved(
                    at - egui::vec2(0.0, 3.0 - step as f32),
                )],
                state,
            );
        }
        for pressed in [true, false] {
            frame(
                vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
                state,
            );
        }
        frame(Vec::new(), state)
    }
    frame(Vec::new(), &mut state);
    let shown = frame(Vec::new(), &mut state);
    let menu = shown
        .iter()
        .find(|(text, _)| text == "Textured")
        .unwrap_or_else(|| panic!("the Shading button: {shown:?}"))
        .1
        .center();
    let shown = click(&mut frame, menu, &mut state);
    let option = shown
        .iter()
        .find(|(text, _)| text == target.label())
        .unwrap_or_else(|| panic!("the menu lists {:?}: {shown:?}", target.label()))
        .1
        .center();
    click(&mut frame, option, &mut state);
    assert_eq!(state.shading(), target, "the choice was picked");
    assert!(state.game_shaders, "Game Shaders is on");
    assert_eq!(prefs.shading, target, "previews opened later start with it");
}

#[test]
fn marker_filter_field_matches_button_height() {
    let context = egui::Context::default();
    context.set_fonts(foundation_fonts());
    let mut filter = String::new();
    let _ = crate::app::run_ui_test(
        &context,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(320.0, 100.0),
            )),
            ..Default::default()
        },
        |context| {
            egui::CentralPanel::default().show(context, |ui| {
                let available = ui.available_width();
                let response = draw_marker_filter_field(ui, &mut filter);
                assert_eq!(response.rect.height(), BUTTON_HEIGHT);
                assert_eq!(response.rect.width(), available);
            });
        },
    );
}

#[test]
fn icon_checkbox_label_has_no_text_cursor() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let mut checked = false;
    let mut frame = |events, time| {
        crate::app::run_ui_test(
            &ctx,
            crate::app::loose_fixture::screen(events, time),
            |ui| {
                model_view_icon_checkbox(
                    ui,
                    &mut checked,
                    ModelViewCheckboxIcon::Markers,
                    "Markers",
                );
            },
        )
    };
    let first = frame(vec![], 0.0);
    let at = first
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Markers" => {
                Some(egui::Rect::from_min_size(text.pos, text.galley.size()).center())
            }
            _ => None,
        })
        .expect("checkbox label");
    let hover = frame(vec![egui::Event::PointerMoved(at)], 0.1);
    assert_ne!(hover.platform_output.cursor_icon, egui::CursorIcon::Text);
    for (time, pressed) in [(0.2, true), (0.3, false)] {
        frame(
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }],
            time,
        );
    }
    assert!(checked, "clicking the label still toggles its checkbox");
}

#[test]
fn menu_checkbox_glyphs_align_with_option_icons() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let mut checked = false;
    let mut output = None;
    for time in [0.0, 0.1] {
        output = Some(crate::app::run_ui_test(
            &ctx,
            crate::app::loose_fixture::screen(vec![], time),
            |ui| {
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .ui_stack_info(egui::UiStackInfo::new(egui::UiKind::Menu)),
                    |ui| {
                        crate::app::browser::style_list_menu(ui);
                        selectable_icon_text_button(ui, ButtonIcon::FolderOpen, "Folders", true);
                        model_view_icon_checkbox(
                            ui,
                            &mut checked,
                            ModelViewCheckboxIcon::Markers,
                            "Markers",
                        );
                        ui.baboon_checkbox(&mut checked, "Show prefixes");
                        ui.baboon_radio_value(&mut checked, true, "Textured");
                    },
                );
            },
        ));
    }
    let output = output.unwrap();
    let images: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Mesh(mesh) => Some(mesh.calc_bounds()),
            egui::Shape::Circle(circle) => Some(egui::Rect::from_center_size(
                circle.center,
                Vec2::splat(circle.radius * 2.0),
            )),
            egui::Shape::Rect(rect) if rect.brush.is_some() => Some(rect.rect),
            _ => None,
        })
        .filter(|rect| {
            (14.0..=16.1).contains(&rect.width()) && (rect.height() - rect.width()).abs() < 0.1
        })
        .collect();
    let glyph_x = |label| {
        let y = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos.y + text.galley.size().y * 0.5)
                }
                _ => None,
            })
            .expect("row label");
        images
            .iter()
            .filter(|rect| (rect.center().y - y).abs() < 1.0)
            .map(|rect| rect.left())
            .min_by(f32::total_cmp)
            .expect("row glyph")
    };
    assert_eq!(
        glyph_x("Markers"),
        glyph_x("Folders"),
        "icon-checkbox row inset"
    );
    assert_eq!(
        glyph_x("Show prefixes"),
        glyph_x("Folders"),
        "plain checkbox inset"
    );
    assert_eq!(glyph_x("Textured"), glyph_x("Folders"), "radio row inset");
}

/// An object's bounding sphere is its bounding radius about its bounding
/// offset, found under the parent groups' fields; none until the radius is
/// set, and none for a tag that is no object.
#[test]
fn an_objects_bounding_sphere_reads_its_radius_and_offset() {
    let definitions = crate::core::bundled::locate_definitions_root();
    let mut biped = blam_tags::TagFile::new(definitions.join("halo3_mcc/biped.json")).unwrap();
    let game = Some(GameId::Halo3);
    assert_eq!(object_bounding_sphere(&biped, game), None);
    // The parent groups' fields sit in a struct named after each.
    let (radius, offset) = ("unit/object/bounding radius", "unit/object/bounding offset");
    let mut root = biped.root_mut();
    root.field_path_mut(radius)
        .unwrap_or_else(|| panic!("{radius}"))
        .set(blam_tags::TagFieldData::Real(0.75))
        .unwrap();
    root.field_path_mut(offset)
        .unwrap_or_else(|| panic!("{offset}"))
        .set(blam_tags::TagFieldData::RealPoint3d(blam_tags::math::RealPoint3d {
            x: 0.0,
            y: 0.0,
            z: 0.5,
        }))
        .unwrap();
    let sphere = object_bounding_sphere(&biped, game).expect("a sphere");
    assert_eq!(sphere.radius, 0.75);
    assert_eq!(sphere.center, [0.0, 0.0, 0.5]);

    let render = blam_tags::TagFile::new(definitions.join("halo3_mcc/render_model.json")).unwrap();
    assert_eq!(object_bounding_sphere(&render, game), None);
}
