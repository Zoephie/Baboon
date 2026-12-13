//! What every game's preview code shares: vector arithmetic and the random
//! number generator, each rule kept exactly as the code it came from wrote
//! it since games differ in the last bit, what attached things have in
//! common, reading a tag's fields, the functions tags drive by name, and the
//! view and pose things are placed by.

pub(in crate::app::model_preview) mod attached;
pub(in crate::app::model_preview) mod bytes;
pub(in crate::app::model_preview) mod camera;
pub(in crate::app::model_preview) mod clock;
pub(in crate::app::model_preview) mod color;
pub(in crate::app::model_preview) mod contrail;
pub(in crate::app::model_preview) mod extension;
pub(in crate::app::model_preview) mod features;
pub(in crate::app::model_preview) mod fields;
pub(in crate::app::model_preview) mod flares;
pub(in crate::app::model_preview) mod geometry;
pub(in crate::app::model_preview) mod glsl;
pub(in crate::app::model_preview) mod grid;
#[cfg(test)]
pub(in crate::app::model_preview) mod glslang;
pub(in crate::app::model_preview) mod image;
pub(in crate::app::model_preview) mod lazy;
pub(in crate::app::model_preview) mod marker;
pub(in crate::app::model_preview) mod math;
pub(in crate::app::model_preview) mod model_glsl;
pub(in crate::app::model_preview) mod named_function;
pub(in crate::app::model_preview) mod palette;
pub(in crate::app::model_preview) mod point_physics;
pub(in crate::app::model_preview) mod quads;
pub(in crate::app::model_preview) mod program_memo;
pub(in crate::app::model_preview) mod random;
pub(in crate::app::model_preview) mod stream_kind;
pub(in crate::app::model_preview) mod streams;
pub(in crate::app::model_preview) mod time;
pub(in crate::app::model_preview) mod translation_cache;
pub(in crate::app::model_preview) mod view;
