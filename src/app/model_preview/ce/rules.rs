//! Halo CE's load rules.

use crate::app::model_preview::load::GameRules;
use blam_sim::game::game_rules::LoadRules;

/// A Halo CE object names its gbxmodel and attaches nothing by the later
/// games' readers. Default Lights, PRT and Self Shadow change nothing a
/// Halo CE model draws, and its renderer has no bloom, so its panel leaves
/// them out.
pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: LoadRules {
        textures: true,
        ..LoadRules::DEFAULT
    },
    lit_options: false,
    object_controls: super::panel::CONTROLS,
    runs_on: Some(super::draw::runs_on),
    ..GameRules::DEFAULT
};
