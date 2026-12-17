//! What each game's panel adds beside the shared controls, as one value per
//! game: its own object controls, and whether something of the object runs
//! on at a time outside what the frame knows moves; and the view menu's own
//! settings for a model its game shows differently. The panel's side of the
//! per-game rules (`load::rules`), picked by the model's game.

use crate::app::GameId;

/// One game's additions to the panel.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GamePanel {
    /// The game's own object controls, each in its sidebar section beside
    /// the shared ones.
    pub(crate) object_controls: ObjectControls,
    /// Whether something of the object runs on at `time` outside what the
    /// frame knows moves, so the view keeps drawing.
    pub(crate) runs_on:
        Option<fn(&crate::app::model_preview::data::ModelPreviewData, &crate::app::model_preview::state::ModelPreviewState, f32) -> bool>,
}

impl GamePanel {
    /// A game with nothing of its own on the panel.
    pub(crate) const DEFAULT: Self = Self { object_controls: ObjectControls::NONE, runs_on: None };
}

/// The panel's additions for a model of `game`: Halo CE's own controls and
/// running state, nothing for the others.
pub(in crate::app::model_preview) fn game_panel(game: Option<GameId>) -> &'static GamePanel {
    match game {
        Some(GameId::HaloCe) => &crate::app::model_preview::ce::panel::PANEL,
        _ => &GamePanel::DEFAULT,
    }
}

/// The view menu's own settings for a model its game shows differently,
/// such as one drawn from another engine's meshes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OwnViewSettings {
    /// Drawn after the shading choices.
    pub(crate) draw: fn(&mut eframe::egui::Ui, &mut crate::app::model_preview::state::ModelPreviewState),
    /// Whether the model's tag overlays (render, collision and physics
    /// models, markers) have no toggles, its geometry being none of them.
    pub(crate) hides_overlays: bool,
}

/// A game's own controls for an object, by the sidebar section each goes
/// in: after the shared weapon pickers, event effects and function sliders.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ObjectControls {
    pub(crate) weapons: SectionControls,
    pub(crate) effects: SectionControls,
    pub(crate) functions: SectionControls,
}

impl ObjectControls {
    /// A game with none of its own.
    pub(crate) const NONE: Self = Self {
        weapons: SectionControls::NONE,
        effects: SectionControls::NONE,
        functions: SectionControls::NONE,
    };
}

/// One section's share of a game's own controls.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SectionControls {
    /// Whether the object has any of them to show.
    pub(crate) has: fn(&crate::app::model_preview::data::ModelPreviewData) -> bool,
    pub(crate) draw: ObjectControlsDraw,
    /// Whether anything they set is away from where it starts, which the
    /// section's Reset puts back.
    pub(crate) changed:
        fn(&crate::app::model_preview::data::ModelPreviewData, &crate::app::model_preview::state::ModelPreviewState) -> bool,
    pub(crate) reset: fn(&crate::app::model_preview::data::ModelPreviewData, &mut crate::app::model_preview::state::ModelPreviewState),
}

impl SectionControls {
    /// No controls of the game's own.
    pub(crate) const NONE: Self = Self {
        has: |_| false,
        draw: |_, _, _| {},
        changed: |_, _| false,
        reset: |_, _| {},
    };
}

pub(crate) type ObjectControlsDraw = fn(
    &mut eframe::egui::Ui,
    &crate::app::model_preview::data::ModelPreviewData,
    &mut crate::app::model_preview::state::ModelPreviewState,
);

