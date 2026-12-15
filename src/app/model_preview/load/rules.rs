//! What each game's loads do differently, as one value per game. Each game's
//! folder defines its own, `load/games.rs` picks it by the kit's game, and the
//! shared readers read its flags rather than naming a game.

use crate::app::model_preview::gen3::rules::Gen3Rules;
#[allow(unused_imports)]
use blam_sim::game::game_rules::SimRules;
use blam_sim::game::game_rules::LoadRules;

/// One game's choices, flag by flag.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GameRules {
    /// What its loads do differently, which it derefs to.
    pub(crate) load: LoadRules,
    /// What its simulation does differently.
    pub(crate) sim: SimRules,
    /// The Halo 3 family's choices.
    pub(crate) gen3: Gen3Rules,
    /// Whether the panel offers Default Lights, PRT, Bloom and Self Shadow,
    /// which change what its models draw.
    pub(crate) lit_options: bool,
    /// The game's own object controls, each in its sidebar section beside
    /// the shared ones.
    pub(crate) object_controls: ObjectControls,
    /// Whether something of the object runs on at `time` outside what the
    /// frame knows moves, so the view keeps drawing.
    pub(crate) runs_on:
        Option<fn(&crate::app::model_preview::data::ModelPreviewData, &crate::app::model_preview::state::ModelPreviewState, f32) -> bool>,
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

impl GameRules {
    /// A game with none of its own: what the shared readers do unless told.
    pub(crate) const DEFAULT: Self = Self {
        load: LoadRules::DEFAULT,
        sim: SimRules::DEFAULT,
        gen3: Gen3Rules::DEFAULT,
        lit_options: true,
        object_controls: ObjectControls::NONE,
        runs_on: None,
    };
}

impl std::ops::Deref for GameRules {
    type Target = LoadRules;

    fn deref(&self) -> &LoadRules {
        &self.load
    }
}
