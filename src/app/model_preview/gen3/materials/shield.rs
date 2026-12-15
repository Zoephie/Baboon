//! The global shield settings a gen3 material falls back on (the settings'
//! read is the engine's: `render_shield_reach::read_shield_settings`).

use crate::app::model_preview::{materials::ResolveCaches, load::TagReader};
use super::Gen3Shield;
use std::sync::Arc;

/// The global settings a model that names none of its own uses (the wgpu
/// draw translates `shield_impact.hlsl` itself).
pub(super) fn gen3_shield(
    reader: &TagReader,
    caches: &mut ResolveCaches,
) -> Option<Arc<Gen3Shield>> {
    caches
        .gen3_shield
        .get_or_try(|| {
            blam_sim::render::render_shield_reach::read_shield_settings(reader, "globals\\global_shield_impact_settings")
                .map(|settings| Arc::new(Gen3Shield { settings }))
        })
        .cloned()
}
