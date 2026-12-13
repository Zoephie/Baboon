//! The light the preview bakes into decorators in place of a level's
//! lightmap: its own probe toward its dominant light, and each placement's
//! tint under it.

use crate::app::model_preview::gen3::probe::{DEFAULT_PROBE, dominant_light, sh_eval_direction};
use super::Placement;

/// The ground a placement's colour leans toward by its ground tint: the
/// level's, which a set on its own has none of.
const GROUND: [f32; 3] = [0.5; 3];


/// The light a level's lightmap would bake into a decorator, which the
/// preview's own probe stands in for: the game's bake reads the lightmap's
/// probe toward its dominant light.
pub(in crate::app::model_preview) fn baked_light() -> [f32; 3] {
    let (direction, _, _) = dominant_light(&DEFAULT_PROBE);
    let basis = sh_eval_direction([direction[0], direction[1], direction[2]]);
    DEFAULT_PROBE.map(|channel| {
        channel
            .iter()
            .zip(basis)
            .map(|(a, b)| a * b)
            .sum::<f32>()
            .max(0.0)
    })
}

/// A placement's baked colour: its tint leaning toward the ground by its
/// ground tint, lit.
pub(in crate::app::model_preview) fn placement_light(placement: &Placement, light: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|channel| {
        let tint = placement.tint[channel]
            + (GROUND[channel] - placement.tint[channel]) * placement.ground_tint;
        tint * light[channel]
    })
}
