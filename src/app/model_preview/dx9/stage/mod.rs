//! The vertex stages the dx9 passes draw with: Halo 2's and Halo CE's, each a
//! [`Dx9VertexStage`] written out here.
//!
//! Halo 2's transparent stages are variations on one program: a Fresnel tint
//! in `color0`, fog in `color1`, and texture coordinates through per-stage 2D
//! transforms. The preview has no fog, and the pixel shaders scale the scene
//! by `color1.a`, so `color1` is left at 1.

use crate::app::model_preview::h2::prt::H2_PRT_REGISTERS;
use crate::app::model_preview::renderer::model_vertex_prelude;

mod kind;
pub(in crate::app::model_preview) use kind::*;
mod ce;
pub(crate) use ce::CE_POINT_LIGHT_ROWS;
#[cfg_attr(not(feature = "wgpu-preview"), allow(unused_imports))]
pub(in crate::app::model_preview) use ce::CE_BUMPED_FOG;
mod h2;
mod source;
#[cfg(test)]
mod tests;
