//! Halo 3's and ODST's load rules: the engine's load and simulation rules
//! (`game_rules::{HALO3_LOAD_RULES, HALO3_SIM_RULES, ODST_SIM_RULES}`) with
//! the renderer's own.

use blam_sim::game::game_rules_gen3::Gen3Rules;
use blam_sim::render::parameter_animation_gen3::Gen3Clock;
use crate::app::model_preview::load::rules::GameRules;
use blam_sim::game::game_rules::{HALO3_LOAD_RULES, HALO3_SIM_RULES, ODST_SIM_RULES};

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: HALO3_LOAD_RULES,
    sim: HALO3_SIM_RULES,
    ..GameRules::DEFAULT
};

/// ODST's: Halo 3's, but for its clocks, its screen effects' object falloff
/// and its still particles.
pub(in crate::app::model_preview) const ODST_RULES: GameRules = GameRules {
    gen3: Gen3Rules {
        clock: Gen3Clock::ScaledIndexShift,
        screen_clock: Gen3Clock::ScaledIndexScreen,
        ..RULES.gen3
    },
    sim: ODST_SIM_RULES,
    ..RULES
};
