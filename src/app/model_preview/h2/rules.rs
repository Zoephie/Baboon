//! Halo 2's load rules: the engine's load and simulation rules
//! (`game_rules_halo2::{HALO2_LOAD_RULES, HALO2_SIM_RULES}`).

use crate::app::model_preview::load::GameRules;
use blam_sim::game::game_rules_halo2::{HALO2_LOAD_RULES, HALO2_SIM_RULES};

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: HALO2_LOAD_RULES,
    sim: HALO2_SIM_RULES,
    ..GameRules::DEFAULT
};
