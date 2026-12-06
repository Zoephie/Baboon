//! The GL toolkit every pipeline draws with: objects that clean up after
//! themselves when a later step fails.
//!
//! # Safety
//!
//! Every `unsafe` block in the preview's GL code (this toolkit, the renderer
//! and each game's drawing) rests on one invariant: the `glow::Context` the
//! GL names belong to is current on this thread. The paint callback and the
//! test harness's headless context establish it; each `unsafe fn` here asks
//! its caller to keep it. [`current::CurrentGl`] carries it as a value, made
//! in one `unsafe` step, so what holds one (`Made`, deleting what it made
//! when it drops, unwinding included; `PostScope`) calls GL safely.

pub(in crate::app::model_preview) mod blit;
pub(in crate::app::model_preview) mod buffer;
pub(in crate::app::model_preview) mod chain;
pub(in crate::app::model_preview) mod current;
pub(in crate::app::model_preview) mod glsl;
#[cfg(test)]
pub(in crate::app::model_preview) mod glslang;
pub(in crate::app::model_preview) mod link;
pub(in crate::app::model_preview) mod occlusion;
pub(in crate::app::model_preview) mod pass_state;
pub(in crate::app::model_preview) mod program;
pub(in crate::app::model_preview) mod query;
pub(in crate::app::model_preview) mod scope;
pub(in crate::app::model_preview) mod screen;
pub(in crate::app::model_preview) mod target;
pub(in crate::app::model_preview) mod texture;
pub(in crate::app::model_preview) mod upload;
