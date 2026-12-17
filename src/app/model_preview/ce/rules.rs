//! Halo CE's load rules: the engine's (`game_rules::HALO1_LOAD_RULES`) with
//! the panel's own.

use crate::app::model_preview::load::GameRules;
use blam_sim::game::game_rules::HALO1_LOAD_RULES;

/// Default Lights, PRT and Self Shadow change nothing a Halo CE model draws,
/// and its renderer has no bloom, so its panel leaves them out.
pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: HALO1_LOAD_RULES,
    lit_options: false,
    ..GameRules::DEFAULT
};
