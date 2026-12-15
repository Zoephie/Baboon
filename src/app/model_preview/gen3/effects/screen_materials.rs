//! The `shader_screen`s a preview's screen effects draw, recorded as its
//! materials.

use std::sync::Arc;

use crate::app::model_preview::data::{RenderModelPreview};
use blam_sim::models::models::RenderModelMaterial;
use blam_sim::effects::screen_effect::Gen3ScreenDefinition;

/// Every `shader_screen` these can draw, as materials of no batch, which gives
/// them the textures and passes of any other; each definition keeps the index
/// of the one it draws with. The preview's materials only ever grow, so the
/// index stays the one a frame would find by path (WP16a-36).
pub(in crate::app::model_preview) fn add_screen_shader_materials(preview: &mut RenderModelPreview) {
    let group = u32::from_be_bytes(*b"rmss");
    let materials = &mut preview.materials;
    // Effects at several markers share their definitions; each shared list is
    // rebuilt once and shared again.
    let mut rebuilt: Vec<(*const Vec<Gen3ScreenDefinition>, Arc<Vec<Gen3ScreenDefinition>>)> =
        Vec::new();
    for effect in &mut preview.gen3.screen_effects {
        let unrecorded = |definition: &Gen3ScreenDefinition| {
            definition
                .shader
                .as_ref()
                .is_some_and(|shader| shader.material.is_none())
        };
        if !effect.definitions.iter().any(unrecorded) {
            continue;
        }
        let key = Arc::as_ptr(&effect.definitions);
        if let Some((_, done)) = rebuilt.iter().find(|(known, _)| *known == key) {
            effect.definitions = Arc::clone(done);
            continue;
        }
        let mut definitions = (*effect.definitions).clone();
        for shader in definitions.iter_mut().filter_map(|definition| definition.shader.as_mut()) {
            let present = |material: &RenderModelMaterial| {
                material.shader_group == group && *material.shader_path == *shader.path
            };
            let at = materials.iter().position(present).unwrap_or_else(|| {
                materials.push(RenderModelMaterial {
                    shader_path: shader.path.to_string(),
                    shader_group: group,
                    ..Default::default()
                });
                materials.len() - 1
            });
            shader.material = Some(at);
        }
        effect.definitions = Arc::new(definitions);
        rebuilt.push((key, Arc::clone(&effect.definitions)));
    }
}
