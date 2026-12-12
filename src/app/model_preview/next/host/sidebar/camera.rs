//! C5 Camera (P1-B): Sapien's camera controls, every one reachable without
//! a wheel or a middle button (plan §1.1 C5, §2).
//!
//! - Speed: the slider, one step down / up, and the game's step table a
//!   Shift tap cycles (§2.3); the readout is Sapien's "Camera Speed: Nx".
//! - Go To Selection (CE; live in every game here), Snap Camera (H4 dlg
//!   295, Cmd/Ctrl+G), orbit the selection (CE "attach camera to unit", H2
//!   "follow object"), the selection history (H2+ back / forward).
//! - Invert look (H4), lock aspect ratio (H3+), and the input preferences:
//!   what scrolling does and what a right-click does.
//! - Bookmarks (a Baboon extra) and the scenario's cutscene camera points
//!   to jump to (every game), read from the document through the engine's
//!   subject table (P1-E), so no block name is spelt here.
//!
//! Its menu items: View > Invert mouse look / Lock aspect ratio / Status
//! readouts, Edit > Snap camera…, Tools > Go to selection.

use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectOrientation, read_subjects};
use blam_tags::TagStruct;
use blam_tags::game::GameId;
use blam_tags::math::RealPoint3d;
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet, LogLevel, ToolbarMenu};
use crate::app::model_preview::next::camera::FreeCamera;
use crate::app::model_preview::next::camera::free::pitch_limit;
use crate::app::model_preview::next::editor::selection::EditorTabState;
use crate::app::model_preview::next::host::input::bindings::{SPEED_MAX, SPEED_MIN, speed_steps};
use crate::app::model_preview::next::host::input::gestures::ScrollMeaning;
use crate::app::model_preview::next::camera::bookmarks::Bookmarks;
use crate::app::model_preview::next::host::input::{InputPrefs, RightClick, ViewportState, with_viewport_state};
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
};

/// One of the scenario's cutscene camera points.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraPoint {
    pub name: String,
    pub position: RealPoint3d,
    pub yaw: f32,
    pub pitch: f32,
}

/// The camera points, read once per level shown.
#[derive(Clone, Debug, Default)]
struct CameraPoints {
    level: Option<u64>,
    points: Vec<CameraPoint>,
}

/// The scenario's cutscene camera points, as the document stores them
/// (the inline block; those a cinematics resource holds are P2-A's).
pub fn camera_points(root: TagStruct<'_>, game: GameId) -> Vec<CameraPoint> {
    let table = read_subjects(root, game);
    let Some(block) = table.block(SubjectBlockId::CutsceneCameraPoint) else { return Vec::new() };
    block
        .elements
        .iter()
        .map(|element| {
            let (yaw, pitch) = match &element.orientation {
                SubjectOrientation::Euler(angles) => (angles.yaw, angles.pitch),
                SubjectOrientation::Basis { forward, .. } => facing(forward.i, forward.j, forward.k),
                SubjectOrientation::Quaternion(q) => {
                    // The quaternion's image of +x: the camera's forward.
                    let (i, j, k, w) = (q.i, q.j, q.k, q.w);
                    facing(1.0 - 2.0 * (j * j + k * k), 2.0 * (i * j + w * k), 2.0 * (i * k - w * j))
                }
                SubjectOrientation::None | SubjectOrientation::DecalYawPitch { .. } => (0.0, 0.0),
            };
            let index = element.index.own();
            let name = element.name.clone().filter(|name| !name.is_empty()).unwrap_or_else(|| format!("Camera point {index}"));
            CameraPoint { name, position: element.position, yaw, pitch }
        })
        .collect()
}

/// Yaw and pitch of a forward vector.
fn facing(x: f32, y: f32, z: f32) -> (f32, f32) {
    let length = (x * x + y * y + z * z).sqrt();
    if length < 1e-6 {
        return (0.0, 0.0);
    }
    (y.atan2(x), (z / length).clamp(-1.0, 1.0).asin())
}

/// The camera as the view holds it, if the level is shown.
fn camera_of(cx: &CardCx<'_, '_>) -> Option<(u64, FreeCamera)> {
    let loaded = cx.loaded.as_ref()?;
    match cx.view.camera {
        Some((id, camera)) if id == loaded.id => Some((id, camera)),
        _ => Some((loaded.id, loaded.start_camera())),
    }
}

fn draw_header(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let multiplier = with_viewport_state(&cx.ctx, cx.tab_key, |state| state.speed.multiplier);
    ui.label(egui::RichText::new(speed_value(multiplier)).weak()).on_hover_text("Camera speed");
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some((level, mut camera)) = camera_of(cx) else { return };
    let mut state = with_viewport_state(&cx.ctx, cx.tab_key, |state| state.clone());
    let before = (snapshot(&state), camera);
    let steps = speed_steps(cx.game);
    let mut log: Vec<String> = Vec::new();

    // Speed.
    ui.label(speed_text(state.speed.multiplier));
    ui.horizontal(|ui| {
        if ui.small_button("-").on_hover_text("One step down ( [ )").clicked() {
            state.speed.step_down(steps);
        }
        let mut multiplier = state.speed.multiplier;
        let slider = egui::Slider::new(&mut multiplier, SPEED_MIN..=SPEED_MAX)
            .logarithmic(true)
            .custom_formatter(|value, _| speed_value(value as f32));
        if ui.add(slider).on_hover_text("Camera speed: a multiple of the level's walking pace").changed() {
            state.speed.set_multiplier(multiplier);
        }
        if ui.small_button("+").on_hover_text("One step up ( ] )").clicked() {
            state.speed.step_up(steps);
        }
    });
    let table = steps.iter().map(|&step| speed_value(step)).collect::<Vec<_>>().join(" · ");
    ui.label(egui::RichText::new(format!("Tap Shift to cycle {table}. Hold Ctrl ×10, Shift ×4 while moving.")).weak().small());

    // Field of view: the game's own by default, so LOD and fades switch
    // where they do in the game (`camera::game_fov`).
    if let Some(game) = cx.game {
        draw_fov(ui, game, &mut state.fov_degrees);
    }

    // Going to things.
    let focus = state.focus;
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(focus.is_some(), egui::Button::new("Go to selection"))
            .on_hover_text("Stand back from the selection (tap F)")
            .on_disabled_hover_text("Select something first")
            .clicked()
            && let Err(why) = go_to_focus(&mut camera, focus)
        {
            log.push(why.to_owned());
        }
        if ui.button("Snap camera…").on_hover_text("Put a typed point 2.5 wu ahead (Cmd/Ctrl+G)").clicked() {
            open_snap(&mut state, &camera, focus);
        }
        let orbiting = state.orbit.is_some();
        let orbit = ui
            .add_enabled(orbiting || focus.is_some(), egui::Button::selectable(orbiting, "Orbit"))
            .on_hover_text("Looking turns about the selection (Sapien's follow object)")
            .on_disabled_hover_text("Select something first");
        if orbit.clicked()
            && let Err(why) = toggle_orbit(&mut state, &mut camera, focus, cx.game)
        {
            log.push(why.to_owned());
        }
    });

    // The selection history (H2+), kept by P1-C.
    let (can_back, can_forward) =
        cx.tab_state::<EditorTabState, _>(|editor| (editor.history.can_back(), editor.history.can_forward()));
    ui.horizontal(|ui| {
        if ui.add_enabled(can_back, egui::Button::new("Back")).on_hover_text("Selection history (Alt+Left)").clicked() {
            cx.tab_state::<EditorTabState, _>(EditorTabState::back);
        }
        if ui.add_enabled(can_forward, egui::Button::new("Forward")).on_hover_text("Selection history (Alt+Right)").clicked() {
            cx.tab_state::<EditorTabState, _>(EditorTabState::forward);
        }
    });

    // Preferences.
    ui.baboon_checkbox(&mut state.prefs.invert_look, "Invert mouse look");
    ui.baboon_checkbox(&mut state.prefs.lock_aspect, "Lock aspect ratio");
    ui.horizontal(|ui| {
        ui.label("Scroll");
        let label = |meaning: ScrollMeaning| match meaning {
            ScrollMeaning::Auto => "Wheel: speed · trackpad: move",
            ScrollMeaning::Speed => "Speed (Sapien)",
            ScrollMeaning::Dolly => "Move",
        };
        ValueComboBox::from_id_salt("camera-card-scroll").width(190.0).selected_text(label(state.prefs.scroll)).show_ui(ui, |ui| {
            for meaning in [ScrollMeaning::Auto, ScrollMeaning::Speed, ScrollMeaning::Dolly] {
                ui.selectable_value(&mut state.prefs.scroll, meaning, label(meaning));
            }
        });
    });
    ui.horizontal(|ui| {
        ui.label("Right-click");
        let label = |choice: RightClick| match choice {
            RightClick::Menu => "Menu",
            RightClick::Create => "Create (Sapien); Shift: menu",
        };
        ValueComboBox::from_id_salt("camera-card-right-click")
            .width(190.0)
            .selected_text(label(state.prefs.right_click))
            .show_ui(ui, |ui| {
                for choice in [RightClick::Menu, RightClick::Create] {
                    ui.selectable_value(&mut state.prefs.right_click, choice, label(choice));
                }
            });
    });

    // Bookmarks (Baboon's own).
    egui::CollapsingHeader::new(format!("Bookmarks ({})", state.bookmarks.items.len())).id_salt("camera-card-bookmarks").show(ui, |ui| {
        if ui.button("Bookmark this view").clicked() {
            state.bookmarks.add(&camera);
        }
        let mut remove = None;
        for index in 0..state.bookmarks.items.len() {
            ui.horizontal(|ui| {
                let mut name = state.bookmarks.items[index].name.clone();
                if ui.add(egui::TextEdit::singleline(&mut name).desired_width(110.0)).changed() {
                    state.bookmarks.rename(index, &name);
                }
                if ui.small_button("Go").clicked() {
                    state.bookmarks.apply(index, &mut camera);
                }
                if ui.small_button("Update").on_hover_text("Save the current view over it").clicked() {
                    state.bookmarks.update(index, &camera);
                }
                if ui.small_button("Delete").on_hover_text("Delete the bookmark").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            state.bookmarks.remove(index);
        }
    });

    // The scenario's camera points (jump to), read once per level.
    let game = cx.game;
    egui::CollapsingHeader::new("Camera points").id_salt("camera-card-points").show(ui, |ui| {
        let Some(game) = game else { return };
        let stale = cx.tab_state::<CameraPoints, _>(|points| points.level != Some(level));
        if stale {
            let points = camera_points(cx.tag.root(), game);
            cx.tab_state::<CameraPoints, _>(|cached| *cached = CameraPoints { level: Some(level), points });
        }
        let points = cx.tab_state::<CameraPoints, _>(|cached| cached.points.clone());
        if points.is_empty() {
            ui.label(egui::RichText::new("The scenario has no camera points.").weak());
        }
        let limit = pitch_limit(Some(game));
        for point in &points {
            if ui.button(&point.name).on_hover_text("Look from this camera point").clicked() {
                camera.position = point.position;
                camera.yaw = point.yaw.rem_euclid(std::f32::consts::TAU);
                camera.pitch = point.pitch.clamp(-limit, limit);
            }
        }
    });
    ui.label(egui::RichText::new("Press ? over the view for every binding.").weak().small());

    if before.1 != camera {
        cx.view.camera = Some((level, camera));
    }
    if before.0 != snapshot(&state) {
        with_viewport_state(&cx.ctx, cx.tab_key, |stored| {
            // Only what the card changes: the view may have moved on since.
            stored.speed = state.speed;
            stored.prefs = state.prefs;
            stored.orbit = state.orbit;
            stored.snap = state.snap;
            stored.bookmarks = state.bookmarks;
            stored.fov_degrees = state.fov_degrees;
        });
    }
    for line in log {
        cx.log(LogLevel::Info, line);
    }
}

/// The Camera card's field-of-view row: a slider in horizontal degrees (the
/// game's own measure) and a button back to the game's default; `fov` is
/// `None` at the default.
fn draw_fov(ui: &mut egui::Ui, game: GameId, fov: &mut Option<f32>) {
    use crate::app::model_preview::next::camera::game_fov::default_horizontal_fov_degrees;
    let default = default_horizontal_fov_degrees(game);
    let mut degrees = fov.unwrap_or(default);
    ui.horizontal(|ui| {
        ui.label("Field of view");
        let slider = egui::Slider::new(&mut degrees, FOV_MIN_DEGREES..=FOV_MAX_DEGREES).step_by(1.0).suffix("°");
        if ui.add(slider).on_hover_text("Horizontal field of view, as the game measures it: LOD and fades read it").changed() {
            *fov = fov_setting(degrees, default);
        }
        if ui.add_enabled(fov.is_some(), egui::Button::new("Game")).on_hover_text(format!("The game's own: {default}°")).clicked() {
            *fov = None;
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

/// What the card can change of the viewport's state, to compare.
#[derive(Clone, Debug, PartialEq)]
struct CardSnapshot {
    fov: Option<f32>,
    speed: f32,
    prefs: InputPrefs,
    orbit: Option<[f32; 3]>,
    snap: Option<[f32; 3]>,
    bookmarks: Bookmarks,
}

fn snapshot(state: &ViewportState) -> CardSnapshot {
    CardSnapshot { fov: state.fov_degrees, speed: state.speed.multiplier, prefs: state.prefs, orbit: state.orbit, snap: state.snap, bookmarks: state.bookmarks.clone() }
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    match menu {
        ToolbarMenu::View => {
            let mut prefs = with_viewport_state(&cx.ctx, cx.tab_key, |state| state.prefs);
            let before = prefs;
            ui.baboon_checkbox(&mut prefs.invert_look, "Invert mouse look");
            ui.baboon_checkbox(&mut prefs.lock_aspect, "Lock aspect ratio");
            let mut readouts = !prefs.hide_readouts;
            ui.baboon_checkbox(&mut readouts, "Status readouts");
            prefs.hide_readouts = !readouts;
            if prefs != before {
                with_viewport_state(&cx.ctx, cx.tab_key, |state| state.prefs = prefs);
            }
        }
        ToolbarMenu::Edit => {
            if shortcut_menu_button(ui, "Snap camera…", None, egui::Modifiers::COMMAND, egui::Key::G, cx.loaded.is_some()).clicked() {
                if let Some((_, camera)) = camera_of(cx) {
                    with_viewport_state(&cx.ctx, cx.tab_key, |state| {
                        let focus = state.focus;
                        open_snap(state, &camera, focus);
                    });
                }
                close_menu(ui);
            }
        }
        ToolbarMenu::Tools => {
            let focus = with_viewport_state(&cx.ctx, cx.tab_key, |state| state.focus);
            if shortcut_menu_button(ui, "Go to selection", None, egui::Modifiers::NONE, egui::Key::F, focus.is_some()).clicked() {
                if let Some((level, mut camera)) = camera_of(cx)
                    && go_to_focus(&mut camera, focus).is_ok()
                {
                    cx.view.camera = Some((level, camera));
                }
                close_menu(ui);
            }
        }
        ToolbarMenu::File | ToolbarMenu::Scenario => {}
    }
}

#[cfg(test)]
mod tests {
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
        let (yaw, pitch) = facing(0.0, 1.0, 0.0);
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5 && pitch.abs() < 1e-6);
        let (_, pitch) = facing(1.0, 0.0, 1.0);
        assert!((pitch - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
        assert_eq!(facing(0.0, 0.0, 0.0), (0.0, 0.0));
    }
}
