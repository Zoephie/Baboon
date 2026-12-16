//! Halo 2's shader templates read into passes are the engine's (blam-sim
//! `render_methods::render_method_definitions_halo2`), and their preparation
//! for draw the renderer's (blam-render
//! `render_methods::render_method_submit_halo2`). What stays here: the kit
//! tests, through the preview's kit harness.

#[cfg(test)]
mod tests;
pub(in crate::app::model_preview) mod level_resolve;
