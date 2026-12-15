//! The DX9 pipeline Halo CE and Halo 2 draw through: a shader's passes, and
//! the vertex stages that feed them.

mod frame;
pub(in crate::app) mod passes;
pub(in crate::app::model_preview) mod resolved;
pub(in crate::app::model_preview) mod shadow_light;
pub(in crate::app::model_preview) mod sort;
pub(in crate::app) mod stage;
