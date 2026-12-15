//! Halo 4's lens flares on objects: each `lens_flare` an object attaches,
//! tested against the depth by a world-space patch (`lens_flare_render_occlusion`)
//! and then drawn one screen-facing quad per reflection through
//! `rasterizer_globals`' explicit shader 46 `lens_flare` (`lens_flare_render_internal`,
//! X360 0x83AE8330, MCC 0x1408CF390). See `docs/h4-preview-research/lights.md` §4.

#[allow(unused_imports)]
use blam_sim::effects::lens_flares_halo4::*;
#[allow(unused_imports)]
use blam_sim::render::render_lens_flares_halo4::*;

mod compile;
pub(in crate::app::model_preview) use compile::*;
#[cfg(test)]
mod tests;
