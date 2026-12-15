//! What every game's preview code shares: vector arithmetic and the random
//! number generator, each rule kept exactly as the code it came from wrote
//! it since games differ in the last bit, what attached things have in
//! common, reading a tag's fields, the functions tags drive by name, and the
//! view and pose things are placed by.

pub(in crate::app::model_preview) mod bytes;
pub(in crate::app::model_preview) mod camera;
pub(in crate::app::model_preview) mod features;
pub(in crate::app::model_preview) mod geometry;
pub(in crate::app::model_preview) mod glsl;
pub(in crate::app::model_preview) mod grid;
#[cfg(test)]
pub(in crate::app::model_preview) mod glslang;
pub(in crate::app::model_preview) mod model_glsl;
pub(in crate::app::model_preview) mod palette;
#[cfg(test)]
mod point_physics;
pub(in crate::app::model_preview) mod program_memo;
pub(in crate::app::model_preview) mod stream_kind;
pub(in crate::app::model_preview) mod streams;
pub(in crate::app::model_preview) mod translation_cache;
pub(in crate::app::model_preview) mod view;
