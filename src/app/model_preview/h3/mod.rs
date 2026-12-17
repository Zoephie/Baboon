//! Halo 3's and ODST's game rules (until `GameRules` is the engine's) and kit tests that read through Baboon's
//! preview. The self shadow is blam-render's (`render::render_lightmap_shadows`).

pub(in crate::app::model_preview) mod rules;

#[cfg(test)]
mod vision_tests;
