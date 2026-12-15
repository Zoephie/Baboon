//! What every feature reader is handed is the engine's
//! (`tag_files::object_load::load_cx`), read here through the preview's
//! [`TagReader`].

use super::TagReader;

/// The engine's [`LoadCx`](blam_sim::tag_files::object_load::load_cx::LoadCx)
/// over the preview's reader.
pub(in crate::app::model_preview) type LoadCx<'a, F> = blam_sim::tag_files::object_load::load_cx::LoadCx<'a, F, TagReader>;
