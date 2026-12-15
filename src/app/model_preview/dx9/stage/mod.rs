//! The vertex stages the dx9 passes draw with: Halo 2's and Halo CE's, each a
//! [`Dx9VertexStage`] written out here.
//!
//! Halo 2's transparent stages are variations on one program: a Fresnel tint
//! in `color0`, fog in `color1`, and texture coordinates through per-stage 2D
//! transforms. The preview has no fog, and the pixel shaders scale the scene
//! by `color1.a`, so `color1` is left at 1.

use blam_sim::geometry::geometry_definitions_halo2::H2_PRT_REGISTERS;
use crate::app::model_preview::common::model_glsl::model_vertex_prelude;

mod kind;
pub(in crate::app::model_preview) use kind::*;
#[allow(unused_imports)]
use blam_sim::render::render_globals_dx9::DX9_TEXTURE_ROWS;
mod ce;
#[allow(unused_imports)]
use blam_sim::render::render_globals_dx9::CE_POINT_LIGHT_ROWS;
pub(in crate::app::model_preview) use ce::CE_BUMPED_FOG;
mod h2;
mod source;
#[cfg(test)]
mod tests;
