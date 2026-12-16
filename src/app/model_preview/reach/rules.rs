//! Reach's load rules: the engine's load and simulation rules
//! (`game_rules::{REACH_LOAD_RULES, REACH_SIM_RULES}`) with the renderer's
//! own.

use crate::app::model_preview::gen3::rules::Gen3Rules;
use blam_sim::render::parameter_animation_gen3::Gen3Clock;
use crate::app::model_preview::load::GameRules;
use blam_sim::game::game_rules::{REACH_LOAD_RULES, REACH_SIM_RULES};

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: REACH_LOAD_RULES,
    sim: REACH_SIM_RULES,
    gen3: Gen3Rules {
        clock: Gen3Clock::PeriodicIndexShift,
        screen_clock: Gen3Clock::PeriodicIndexShift,
        single_pass_entries: true,
        shadow_generate: true,
        environment_maps: true,
    },
    ..GameRules::DEFAULT
};
