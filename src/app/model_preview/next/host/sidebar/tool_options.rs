//! C6 Tool options (P3-D): Sapien's create-tool options (dlg 228, the
//! "Tool window", plan §1.1 C6), the gizmo's settings per tab
//! ([`GizmoOptions`], `host/gizmo.rs`).
//!
//! - **Object positioning:** Translate Nudge, Angular Nudge, Max nudge slope
//!   angle, Local axes (Tab held does the same), Gravity (Halo CE and Halo 2
//!   only: H3 on leave the control unbound, `halo3.md` §3.3), Snap to
//!   markers, Snap to object markers (ODST on), and the Snap to normal and
//!   Drop to ground buttons (N, End).
//! - **Active marker handles:** Center position, Translation, Rotation, and
//!   Halo CE's Don't draw non-selected axes (offered everywhere here).
//! - **Creation options:** Random yaw / pitch / roll, for Place mode.
//! - Lock selection (P1-C's, every game: CE and H2 have it too), Lock
//!   position (H3 on), Rotate Objects Locally (Reach on).
//! - Baboon extras: grid snap for axis and plane drags, angle snap for
//!   rings by the angular nudge.
//!
//! Items Sapien's dlg 228 also holds that belong to later packages are not
//! here: H4's "name objects from selected" and "don't collide sector
//! points" (P4-C/P4-D), and the R/H4 area render toggles (P2-B's AI card).
//! The Snap to normal and Drop to ground buttons ask P3-B's session
//! (`EditCommand::SnapToNormal` / `ResetZAgain`), which hands the gizmo a
//! tool request, as its Edit menu items and N / End do. Its menu items:
//! Tools > Local axes, Tool options…. Owned by P3-D.

use blam_tags::game::GameId;
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet, ToolbarMenu};
use crate::app::model_preview::next::editor::selection::EditorTabState;
use crate::app::model_preview::next::editor::edit::{self, EditCommand};
use crate::app::model_preview::next::host::gizmo::{self, GizmoOptions, has_gravity};
use crate::app::ui_kit::CheckboxUi as _;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu};
use crate::app::ui_kit::style::subtle_dark;

/// C6's key.
pub const CARD_TOOL_OPTIONS: CardId = CardId("tool_options");

pub const CARD: CardDef = CardDef {
    id: CARD_TOOL_OPTIONS,
    title: "Tool options",
    icon: ButtonIcon::ToolMove,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: Some(draw_header),
    body: draw_body,
    menu: Some(draw_menu),
};

/// The games whose Sapien has Snap to object markers (ODST on, `halo3odst.md`
/// §3.3; Reach, Halo 4).
const OBJECT_MARKER_GAMES: GameSet = GameSet::from_games(&[GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);
/// Lock position (H3 on).
const LOCK_POSITION_GAMES: GameSet = GameSet::H3_ON;
/// Rotate Objects Locally (Reach on).
const ROTATE_LOCALLY_GAMES: GameSet = GameSet::from_games(&[GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);

/// The slope limit's top: Halo 2's control takes up to 100°, ODST's 90°
/// (`halo2.md` §3.4, `halo3odst.md` §3.3); 90° elsewhere.
fn slope_limit(game: Option<GameId>) -> f32 {
    if game == Some(GameId::Halo2) { 100.0 } else { 90.0 }
}

fn offered(set: GameSet, game: Option<GameId>) -> bool {
    game.is_some_and(|game| set.contains(game))
}

/// "Local" in the header while local axes are on.
fn draw_header(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let options = gizmo::options(&cx.ctx, cx.tab_key, cx.game);
    if options.local_axes {
        ui.label(egui::RichText::new("Local").small().color(subtle_dark()));
    }
    if options.lock_position {
        ui.label(egui::RichText::new("Locked").small().color(ui.visuals().warn_fg_color));
    }
}

fn number(ui: &mut egui::Ui, label: &str, value: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>, suffix: &str, hint: &str) -> bool {
    ui.label(label).on_hover_text(hint);
    let changed = ui.add(egui::DragValue::new(value).speed(speed).range(range).suffix(suffix)).on_hover_text(hint).changed();
    ui.end_row();
    changed
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let game = cx.game;
    let mut options = gizmo::options(&cx.ctx, cx.tab_key, game);
    let before = options.clone();

    ui.label(egui::RichText::new("Object positioning").strong());
    egui::Grid::new(("tool-options-numbers", cx.tab_key)).num_columns(2).show(ui, |ui| {
        number(ui, "Translate nudge", &mut options.translate_nudge, 0.001, 0.0001..=100.0, " wu", "How far an arrow key moves the selection");
        number(ui, "Angular nudge", &mut options.angular_nudge_degrees, 0.1, 0.01..=180.0, "°", "How far Cmd/Ctrl+arrow turns the selection; also the angle snap's step");
        number(
            ui,
            "Max nudge slope",
            &mut options.max_slope_degrees,
            0.5,
            0.0..=slope_limit(game),
            "°",
            "A free move or a gravity nudge onto ground steeper than this is refused",
        );
    });
    ui.baboon_checkbox(&mut options.local_axes, "Local axes").on_hover_text("Handles and nudges in the anchor's own axes (hold Tab for the same)");
    if has_gravity(game) {
        ui.baboon_checkbox(&mut options.gravity, "Gravity").on_hover_text("Moves drop to the ground; the translation handles are off (vertical nudges still lift)");
    }
    ui.baboon_checkbox(&mut options.snap_to_markers, "Snap to markers").on_hover_text("A move snaps to a scenario marker within a few points of the pointer");
    if offered(OBJECT_MARKER_GAMES, game) {
        let none = cx.loaded.as_ref().is_some_and(|loaded| loaded.scene.halo3.as_ref().and_then(|part| part.rig.as_ref()).is_none());
        let hint = if none {
            "A move snaps to an object's model marker (this level's object markers are not read yet: only Halo 3 and ODST levels give them)"
        } else {
            "A move snaps to an object's model marker"
        };
        ui.baboon_checkbox(&mut options.snap_to_object_markers, "Snap to object markers").on_hover_text(hint);
    }
    ui.horizontal(|ui| {
        if ui.button("Snap to normal").on_hover_text("Stand the selection on the surface below it (N)").clicked() {
            edit::request_command(&cx.ctx, cx.tab_key, EditCommand::SnapToNormal);
        }
        if ui.button("Drop to ground").on_hover_text("Put the selection on the surface below it, with Reset object Z's last distance and direction (End)").clicked() {
            edit::request_command(&cx.ctx, cx.tab_key, EditCommand::ResetZAgain);
        }
    });

    ui.add_space(4.0);
    ui.label(egui::RichText::new("Active marker handles").strong());
    ui.baboon_checkbox(&mut options.show_center, "Center position").on_hover_text("The centre handle: a free move along the level's collision");
    let gravity = options.gravity_active(game);
    ui.add_enabled_ui(!gravity, |ui| {
        ui.baboon_checkbox(&mut options.show_translation, "Translation")
            .on_hover_text("The axis and plane handles")
            .on_disabled_hover_text("Off while Gravity is on (as Sapien's)");
    });
    ui.baboon_checkbox(&mut options.show_rotation, "Rotation").on_hover_text("The rotation rings");
    ui.baboon_checkbox(&mut options.only_active_axis, "Don't draw non-selected axes").on_hover_text("While dragging, only the dragged handle draws (Halo CE's option)");

    ui.add_space(4.0);
    ui.label(egui::RichText::new("Creation options").strong());
    ui.horizontal(|ui| {
        ui.baboon_checkbox(&mut options.random_yaw, "Random yaw");
        ui.baboon_checkbox(&mut options.random_pitch, "pitch");
        ui.baboon_checkbox(&mut options.random_roll, "roll");
    })
    .response
    .on_hover_text("Place mode turns each new object at random about the ticked axes");

    ui.add_space(4.0);
    let mut lock_selection = cx.tab_state::<EditorTabState, _>(|editor| editor.lock_selection);
    if ui.baboon_checkbox(&mut lock_selection, "Lock selection").on_hover_text("A click never changes the selection; only the selection can be dragged").changed() {
        cx.tab_state::<EditorTabState, _>(|editor| editor.lock_selection = lock_selection);
    }
    if offered(LOCK_POSITION_GAMES, game) {
        ui.baboon_checkbox(&mut options.lock_position, "Lock position").on_hover_text("No drag or nudge moves anything");
    }
    if offered(ROTATE_LOCALLY_GAMES, game) {
        ui.baboon_checkbox(&mut options.rotate_locally, "Rotate objects locally").on_hover_text("Each object turns about its own origin, not the selection's centre");
    }

    ui.add_space(4.0);
    ui.label(egui::RichText::new("Snapping (Baboon)").strong());
    ui.horizontal(|ui| {
        ui.baboon_checkbox(&mut options.grid_snap, "Grid").on_hover_text("Axis and plane drags move in steps");
        ui.add_enabled(options.grid_snap, egui::DragValue::new(&mut options.grid_step).speed(0.01).range(0.001..=100.0).suffix(" wu"));
    });
    ui.baboon_checkbox(&mut options.angle_snap, "Angle").on_hover_text("Ring drags turn in steps of the angular nudge");

    if options != before {
        gizmo::set_options(&cx.ctx, cx.tab_key, options);
    }
}

/// Tools > Local axes and Tool options… (Drop to ground and Snap to normal
/// are P3-B's Edit menu items).
fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    if menu != ToolbarMenu::Tools {
        return;
    }
    ui.separator();
    let mut options: GizmoOptions = gizmo::options(&cx.ctx, cx.tab_key, cx.game);
    if ui.baboon_checkbox(&mut options.local_axes, "Local axes").on_hover_text("Hold Tab for the same").changed() {
        gizmo::set_options(&cx.ctx, cx.tab_key, options);
    }
    if ui.button("Tool options…").clicked() {
        cx.reveal(CARD_TOOL_OPTIONS);
        close_menu(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_game_controls_follow_the_census() {
        assert!(has_gravity(Some(GameId::HaloCe)) && has_gravity(Some(GameId::Halo2)));
        assert!(!has_gravity(Some(GameId::Halo3)), "H3 leaves Gravity unbound");
        assert!(offered(OBJECT_MARKER_GAMES, Some(GameId::Halo3Odst)));
        assert!(!offered(OBJECT_MARKER_GAMES, Some(GameId::Halo3)), "control: Halo 3 has no Snap to object markers");
        assert!(offered(LOCK_POSITION_GAMES, Some(GameId::Halo3)) && !offered(LOCK_POSITION_GAMES, Some(GameId::Halo2)));
        assert!(offered(ROTATE_LOCALLY_GAMES, Some(GameId::HaloReach)) && !offered(ROTATE_LOCALLY_GAMES, Some(GameId::Halo3Odst)));
        assert_eq!(slope_limit(Some(GameId::Halo2)), 100.0);
        assert_eq!(slope_limit(Some(GameId::Halo3Odst)), 90.0);
    }
}
