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
mod program_memo_tests;
pub(in crate::app::model_preview) mod shader_cache_policy;
pub(in crate::app::model_preview) mod stream_kind;
pub(in crate::app::model_preview) mod streams;
pub(in crate::app::model_preview) mod view;
