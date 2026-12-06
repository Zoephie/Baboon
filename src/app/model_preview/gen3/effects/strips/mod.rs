//! Halo 3's beams and contrails: ribbons, crosses and tubes of profiles. A beam
//! is worked out whole each frame; a contrail leaves profiles behind as its
//! location moves, so one on a still object draws nothing, as in the game.

use crate::app::model_preview::common::fields::{elements, has_flag};
use crate::app::model_preview::common::view::{ViewFrame, posed_on};
use crate::app::model_preview::effects::{
    EffectOnsets, EffectTimes, for_each_attached_part, part_frame, read_part_placement,
};
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::particles::{
    ParticleCorner, SpriteShader, lightmap_tint, particle_exposure, read_sprite_shader,
};
use crate::app::model_preview::common::attached::attached;
use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::common::math::{clamped_unit, cross, dot, minus};
use crate::app::model_preview::common::random::{high24_over_2_24, lcg_step};

mod load;
pub(in crate::app::model_preview) use load::*;
mod contrail;
mod field;
mod geometry;
pub(in crate::app::model_preview) use field::*;
#[cfg(test)]
mod tests;
