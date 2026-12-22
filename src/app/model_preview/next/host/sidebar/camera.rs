//! Camera: Sapien's camera controls, every one reachable without a wheel or
//! a middle button.
//!
//! - Speed: the slider, one step down / up, and the game's step table a
//!   Shift tap cycles; the readout is Sapien's "Camera Speed: Nx".
//! - Go To Selection (CE; live in every game here), Snap Camera (H4 dialog
//!   295, Cmd/Ctrl+G), orbit the selection (CE "attach camera to unit", H2
//!   "follow object"), the selection history (H2+ back / forward).
//! - Invert look (H4), lock aspect ratio (H3+), and the input preferences:
//!   what scrolling does and what a right-click does.
//! - Bookmarks (a Baboon extra) and the scenario's cutscene camera points
//!   to jump to (every game).
//!
//! Its menu items: View > Invert mouse look / Lock aspect ratio / Status
//! readouts, Edit > Snap camera…, Tools > Go to selection.

use blam_render::render::old_render_debug::basis;
use blam_sim::camera::flying_camera::FlyingCamera;
use blam_sim::game::game_rules::GameRules;
use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectElement, SubjectOrientation};
use blam_tags::math::RealPoint3d;
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet, LogLevel, ToolbarMenu, note};
use crate::app::model_preview::next::camera::ViewCamera;
use crate::app::model_preview::next::editor::sync::ShownLevel;
use crate::app::model_preview::next::host::input::bindings::{SPEED_MAX, SPEED_MIN, speed_steps};
use crate::app::model_preview::next::host::input::{RightClick, ScrollMeaning};
use crate::app::model_preview::next::host::readouts::{speed_text, speed_value};
use crate::app::model_preview::next::host::viewport::{go_to_focus, open_snap, toggle_orbit};
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, shortcut_menu_button};
use crate::app::ui_kit::{CheckboxUi as _, ValueComboBox};

pub const CARD: CardDef = CardDef {
    id: CardId::CAMERA,
    title: "Camera",
    icon: ButtonIcon::Camera,
    games: GameSet::ALL,
    default_open: true,
    needs_level: true,
    header: Some(draw_header),
    body: draw_body,
    menu: Some(draw_menu),
    reset: None,
    shown: None,
};

/// One of the scenario's cutscene camera points.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraPoint {
    pub name: String,
    pub position: RealPoint3d,
    pub yaw: f32,
    /// Within what the game's camera can look up and down.
    pub pitch: f32,
    /// Halo CE only, in radians: the game's camera takes it at the point
    /// (Sapien 0x4D2330). The tags of the later games have none.
    pub field_of_view: Option<f32>,
}

/// The scenario's cutscene camera points, those of its cinematics resource
/// and child scenarios included, at their stored places.
///
/// Halo 3 Sapien takes the object name index for `edit as relative` from
/// editor state (0x1400C6B00). The point has no reference to that object.
pub fn camera_points(shown: &ShownLevel) -> Vec<CameraPoint> {
    let scenario = &shown.level.scenario;
    let limit = GameRules::of(Some(scenario.game)).camera.pitch_limit;
    let Some(block) = scenario.subjects.block(SubjectBlockId::CutsceneCameraPoint) else { return Vec::new() };
    block
        .elements
        .iter()
        .map(|element| {
            let (yaw, pitch) = view_angles(element);
            let index = element.index.own();
            CameraPoint {
                name: element.name.clone().filter(|name| !name.is_empty()).unwrap_or_else(|| format!("Camera point {index}")),
                position: element.position,
                yaw: yaw.rem_euclid(std::f32::consts::TAU),
                pitch: pitch.clamp(-limit, limit),
                field_of_view: if scenario.game == blam_tags::game::GameId::HaloCe { element.field_of_view } else { None },
            }
        })
        .collect()
}

/// `now` at `point`, looking its way: the speed stays, and so does the field
/// of view where the point has none.
pub fn camera_for(point: &CameraPoint, now: &FlyingCamera) -> FlyingCamera {
    FlyingCamera {
        position: point.position,
        yaw: point.yaw,
        pitch: point.pitch,
        field_of_view: point.field_of_view.map_or(now.field_of_view, f32::to_degrees),
        speed: now.speed,
    }
}

/// The yaw and pitch a camera point looks along (radians); level along +x
/// when it has no orientation.
fn view_angles(element: &SubjectElement) -> (f32, f32) {
    if let SubjectOrientation::Euler(angles) = &element.orientation {
        return (angles.yaw, angles.pitch);
    }
    basis(&element.orientation).map_or((0.0, 0.0), |[forward, ..]| facing(forward))
}

/// Yaw and pitch of a forward vector.
fn facing([x, y, z]: [f32; 3]) -> (f32, f32) {
    let length = (x * x + y * y + z * z).sqrt();
    if length < 1e-6 {
        return (0.0, 0.0);
    }
    (y.atan2(x), (z / length).clamp(-1.0, 1.0).asin())
}

fn draw_header(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    ui.label(egui::RichText::new(speed_value(cx.tab.input.speed.multiplier)).weak()).on_hover_text("Camera speed");
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some(before) = cx.tab.flying().copied() else { return };
    let mut camera = before;
    let game = cx.game();
    let steps = speed_steps(game);
    let mut refused = None;
    let input = &mut cx.tab.input;

    // Speed.
    ui.label(speed_text(input.speed.multiplier));
    ui.horizontal(|ui| {
        if ui.small_button("-").on_hover_text("One step down ( [ )").clicked() {
            input.speed.step_down(steps);
        }
        let mut multiplier = input.speed.multiplier;
        let slider = egui::Slider::new(&mut multiplier, SPEED_MIN..=SPEED_MAX)
            .logarithmic(true)
            .custom_formatter(|value, _| speed_value(value as f32));
        if ui.add(slider).on_hover_text("Camera speed: a multiple of the level's walking pace").changed() {
            input.speed.set_multiplier(multiplier);
        }
        if ui.small_button("+").on_hover_text("One step up ( ] )").clicked() {
            input.speed.step_up(steps);
        }
    });
    let table = steps.iter().map(|&step| speed_value(step)).collect::<Vec<_>>().join(" · ");
    ui.label(egui::RichText::new(format!("Tap Shift to cycle {table}. Hold Ctrl ×10, Shift ×4 while moving.")).weak().small());

    // The game's own by default, so LOD and fades switch where they do in
    // the game.
    let default = GameRules::of(game).camera.field_of_view;
    draw_fov(ui, default, &mut input.fov_degrees, &mut camera.field_of_view);

    // Going to things.
    let focus = input.focus;
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(focus.is_some(), egui::Button::new("Go to selection"))
            .on_hover_text("Stand back from the selection (G)")
            .on_disabled_hover_text("Select something first")
            .clicked()
            && let Err(why) = go_to_focus(&mut camera, focus, game)
        {
            refused = Some(why);
        }
        if ui.button("Snap camera…").on_hover_text("Put a typed point 2.5 wu ahead (Cmd/Ctrl+G)").clicked() {
            open_snap(input, &camera, focus);
        }
        let orbiting = input.orbit.is_some();
        let orbit = ui
            .add_enabled(orbiting || focus.is_some(), egui::Button::selectable(orbiting, "Orbit"))
            .on_hover_text("Looking turns about the selection (Sapien's follow object)")
            .on_disabled_hover_text("Select something first");
        if orbit.clicked()
            && let Err(why) = toggle_orbit(input, &mut camera, focus, game)
        {
            refused = Some(why);
        }
    });

    // The selection history (H2+).
    let editor = &mut cx.tab.editor;
    ui.horizontal(|ui| {
        let (can_back, can_forward) = (editor.history.can_back(), editor.history.can_forward());
        if ui.add_enabled(can_back, egui::Button::new("Back")).on_hover_text("Selection history (Alt+Left)").clicked() {
            editor.back();
        }
        if ui.add_enabled(can_forward, egui::Button::new("Forward")).on_hover_text("Selection history (Alt+Right)").clicked() {
            editor.forward();
        }
    });

    // Preferences.
    let prefs = &mut *cx.prefs;
    ui.baboon_checkbox(&mut prefs.invert_look, "Invert mouse look");
    ui.baboon_checkbox(&mut prefs.lock_aspect, "Lock aspect ratio");
    ui.horizontal(|ui| {
        ui.label("Scroll");
        let label = |meaning: ScrollMeaning| match meaning {
            ScrollMeaning::Auto => "Wheel: speed · trackpad: move",
            ScrollMeaning::Speed => "Speed (Sapien)",
            ScrollMeaning::Dolly => "Move",
        };
        ValueComboBox::from_id_salt("camera-card-scroll").width(190.0).selected_text(label(prefs.scroll)).show_ui(ui, |ui| {
            for meaning in [ScrollMeaning::Auto, ScrollMeaning::Speed, ScrollMeaning::Dolly] {
                ui.selectable_value(&mut prefs.scroll, meaning, label(meaning));
            }
        });
    });
    ui.horizontal(|ui| {
        ui.label("Right-click");
        let label = |choice: RightClick| match choice {
            RightClick::Menu => "Menu",
            RightClick::Create => "Create (Sapien); Shift: menu",
        };
        ValueComboBox::from_id_salt("camera-card-right-click").width(190.0).selected_text(label(prefs.right_click)).show_ui(ui, |ui| {
            for choice in [RightClick::Menu, RightClick::Create] {
                ui.selectable_value(&mut prefs.right_click, choice, label(choice));
            }
        });
    });

    // Bookmarks (Baboon's own).
    let bookmarks = &mut cx.tab.input.bookmarks;
    egui::CollapsingHeader::new(format!("Bookmarks ({})", bookmarks.items.len())).id_salt("camera-card-bookmarks").show(ui, |ui| {
        if ui.button("Bookmark this view").clicked() {
            bookmarks.add(&camera);
        }
        let mut remove = None;
        for index in 0..bookmarks.items.len() {
            ui.horizontal(|ui| {
                let mut name = bookmarks.items[index].name.clone();
                if ui.add(egui::TextEdit::singleline(&mut name).desired_width(110.0)).changed() {
                    bookmarks.rename(index, &name);
                }
                if ui.small_button("Go").clicked() {
                    bookmarks.apply(index, &mut camera);
                }
                if ui.small_button("Update").on_hover_text("Save the current view over it").clicked() {
                    bookmarks.update(index, &camera);
                }
                if ui.small_button("Delete").on_hover_text("Delete the bookmark").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            bookmarks.remove(index);
        }
    });

    // The scenario's camera points (jump to).
    egui::CollapsingHeader::new("Camera points").id_salt("camera-card-points").show(ui, |ui| {
        let points = cx.shown().map(|shown| camera_points(&shown)).unwrap_or_default();
        if points.is_empty() {
            ui.label(egui::RichText::new("The scenario has no camera points.").weak());
        }
        for point in &points {
            if ui.button(&point.name).on_hover_text("Look from this camera point").clicked() {
                camera = camera_for(point, &camera);
            }
        }
    });
    note(ui, "Press ? over the view for every binding.");

    if camera != before {
        cx.tab.camera = Some(ViewCamera::Fly(camera));
        cx.ctx.request_repaint();
    }
    if let Some(why) = refused {
        cx.log(LogLevel::Info, why);
    }
}

/// The Camera card's field-of-view row: a slider in horizontal degrees (the
/// game's own measure) and a button back to the game's `default`. `set` is
/// the card's setting, `None` while the `camera` has its own: the game's, or
/// that of a Halo CE camera point.
fn draw_fov(ui: &mut egui::Ui, default: f32, set: &mut Option<f32>, camera: &mut f32) {
    let own = if *camera > 0.0 { *camera } else { default };
    let mut degrees = own;
    ui.horizontal(|ui| {
        ui.label("Field of view");
        let slider = egui::Slider::new(&mut degrees, FOV_MIN_DEGREES..=FOV_MAX_DEGREES).step_by(1.0).suffix("°");
        if ui.add(slider).on_hover_text("Horizontal field of view, as the game measures it: LOD and fades read it").changed() {
            *set = fov_setting(degrees, default);
            *camera = set.unwrap_or(default);
        }
        let changed = set.is_some() || own != default;
        if ui.add_enabled(changed, egui::Button::new("Game")).on_hover_text(format!("The game's own: {default}°")).clicked() {
            *set = None;
            *camera = default;
        }
    });
}

/// The Camera card's field-of-view range, horizontal degrees.
pub const FOV_MIN_DEGREES: f32 = 30.0;
pub const FOV_MAX_DEGREES: f32 = 120.0;

/// What the slider stores for `degrees`: `None` at the game's default.
fn fov_setting(degrees: f32, default: f32) -> Option<f32> {
    let degrees = degrees.clamp(FOV_MIN_DEGREES, FOV_MAX_DEGREES);
    ((degrees - default).abs() > 1e-3).then_some(degrees)
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    match menu {
        ToolbarMenu::View => {
            ui.baboon_checkbox(&mut cx.prefs.invert_look, "Invert mouse look");
            ui.baboon_checkbox(&mut cx.prefs.lock_aspect, "Lock aspect ratio");
            let mut readouts = !cx.prefs.hide_readouts;
            if ui.baboon_checkbox(&mut readouts, "Status readouts").changed() {
                cx.prefs.hide_readouts = !readouts;
            }
        }
        ToolbarMenu::Edit => {
            let camera = cx.tab.flying().copied();
            if shortcut_menu_button(ui, "Snap camera…", None, egui::Modifiers::COMMAND, egui::Key::G, camera.is_some()).clicked() {
                if let Some(camera) = &camera {
                    let focus = cx.tab.input.focus;
                    open_snap(&mut cx.tab.input, camera, focus);
                }
                close_menu(ui);
            }
        }
        ToolbarMenu::Tools => {
            let focus = cx.tab.input.focus;
            if shortcut_menu_button(ui, "Go to selection", None, egui::Modifiers::NONE, egui::Key::G, focus.is_some()).clicked() {
                if let Some(focus) = focus {
                    super::go_to(cx, focus);
                }
                close_menu(ui);
            }
        }
        ToolbarMenu::File | ToolbarMenu::Scenario => {}
    }
}

#[cfg(test)]
mod tests {
    use blam_sim::scenario::scenario::PlacementSource;
    use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectShape};
    use blam_tags::math::{RealEulerAngles3d, RealVector3d};

    use super::*;

    /// The slider keeps the game's default as `None` (so a different game's
    /// view follows its own) and anything else, clamped, as set; the control:
    /// a value one degree off the default is kept.
    #[test]
    fn the_fov_slider_stores_none_at_the_games_default() {
        assert_eq!(fov_setting(78.0, 78.0), None);
        assert_eq!(fov_setting(79.0, 78.0), Some(79.0), "control");
        assert_eq!(fov_setting(200.0, 70.0), Some(FOV_MAX_DEGREES));
        assert_eq!(fov_setting(10.0, 70.0), Some(FOV_MIN_DEGREES));
    }

    #[test]
    fn facing_turns_a_forward_vector_into_yaw_and_pitch() {
        let (yaw, pitch) = facing([0.0, 1.0, 0.0]);
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5 && pitch.abs() < 1e-6);
        let (_, pitch) = facing([1.0, 0.0, 1.0]);
        assert!((pitch - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
        assert_eq!(facing([0.0, 0.0, 0.0]), (0.0, 0.0));
    }

    fn element(orientation: SubjectOrientation) -> SubjectElement {
        SubjectElement {
            source: PlacementSource::Scenario,
            index: ElementIndex::new(&[0]),
            position: RealPoint3d::default(),
            orientation,
            shape: SubjectShape::Frustum,
            field_of_view: None,
            name: None,
            palette_index: None,
            definition: None,
            defaulted: Vec::new(),
        }
    }

    #[test]
    fn a_camera_point_looks_along_its_orientation() {
        let angles = RealEulerAngles3d { yaw: 1.0, pitch: -0.25, roll: 0.5 };
        assert_eq!(view_angles(&element(SubjectOrientation::Euler(angles))), (1.0, -0.25));
        let left = RealVector3d { i: 0.0, j: 1.0, k: 0.0 };
        let (yaw, pitch) = view_angles(&element(SubjectOrientation::Basis { forward: left, up: None }));
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5 && pitch.abs() < 1e-5, "{yaw} {pitch}");
        assert_eq!(view_angles(&element(SubjectOrientation::None)), (0.0, 0.0), "control: no orientation looks level along +x");
    }

    /// Halo CE's points carry a field of view (Sapien 0x4D2330); the later
    /// games' keep the page's. The speed is never the point's.
    #[test]
    fn a_camera_point_changes_the_field_of_view_only_when_it_has_one() {
        let now = FlyingCamera { field_of_view: 78.0, speed: 3.0, ..FlyingCamera::default() };
        let point = CameraPoint { name: "a".to_owned(), position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }, yaw: 0.5, pitch: 0.25, field_of_view: None };
        let there = camera_for(&point, &now);
        assert_eq!((there.position, there.yaw, there.pitch), (point.position, 0.5, 0.25));
        assert_eq!((there.field_of_view, there.speed), (78.0, 3.0));
        let halo1 = camera_for(&CameraPoint { field_of_view: Some(std::f32::consts::FRAC_PI_2), ..point }, &now);
        assert!((halo1.field_of_view - 90.0).abs() < 1e-3);
        assert_eq!(halo1.speed, 3.0);
    }
}
