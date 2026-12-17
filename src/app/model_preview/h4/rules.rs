//! Halo 4's load rules: the engine's (`game_rules::{HALO4_LOAD_RULES,
//! HALO4_SIM_RULES, HALO2AMP_SIM_RULES}`) with the renderer's material hooks
//! (`blam_render::host::with_material_hooks`: a particle's and a tracer's
//! material and a light volume's definition resolve through its effect
//! material caches).

use blam_sim::game::game_rules::{HALO2AMP_SIM_RULES, HALO4_LOAD_RULES, HALO4_SIM_RULES};
use blam_sim::game::game_rules_gen3::Gen3Rules;
use crate::app::model_preview::load::GameRules;

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: HALO4_LOAD_RULES,
    sim: blam_render::host::with_material_hooks(HALO4_SIM_RULES),
    gen3: Gen3Rules {
        ..Gen3Rules::DEFAULT
    },
    ..GameRules::DEFAULT
};

/// Halo 2 Anniversary multiplayer's load rules: Halo 4's (its engine), with
/// its own simulation (`HALO2AMP_SIM_RULES`).
pub(in crate::app::model_preview) const H2AMP_RULES: GameRules = GameRules {
    sim: blam_render::host::with_material_hooks(HALO2AMP_SIM_RULES),
    ..RULES
};
