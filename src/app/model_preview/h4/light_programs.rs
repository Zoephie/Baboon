//! Halo 4's light passes: explicit shader 187's or 204's `tiny_position`
//! techniques, translated once per preview for its screen-space lights.

use crate::app::model_preview::gen3::shaders::Gen3Pass;
use crate::app::model_preview::{data::RenderModelPreview, load::TagReader};
use blam_sim::objects::object_lights_halo4::GOBO_SPECULAR;
use blam_sim::objects::object_lights_halo4::H4LightKind;
use blam_sim::objects::object_lights_halo4::POINT_PHYSICALLY_CORRECT;
use blam_sim::objects::object_lights_halo4::SMALLEST;
use blam_sim::objects::object_lights_halo4::TECHNIQUE_SPECULAR;
use blam_sim::objects::object_lights_halo4::TECHNIQUE_SPOT;
use crate::core::hlsl::emit::Stage;
use std::collections::HashMap;
use std::sync::Arc;

/// The light passes a preview's lights can ask for, keyed by (physically
/// correct, technique): explicit 187 or 204's `tiny_position` pixel shader
/// over a full-screen triangle. A spot's cone may close to a point's, so a
/// spot brings both.
pub(crate) fn read_h4_light_passes(reader: &TagReader, preview: &mut RenderModelPreview) {
    let mut wanted: Vec<(bool, usize)> = Vec::new();
    for light in &preview.h4.lights {
        let tag = &light.tag;
        let specular = if tag.specular > SMALLEST {
            TECHNIQUE_SPECULAR
        } else {
            0
        };
        wanted.push((tag.physical, specular));
        if tag.kind == H4LightKind::Spot {
            wanted.push((tag.physical, specular | TECHNIQUE_SPOT));
        }
    }
    if !preview.h4.cheap_lights.is_empty() {
        wanted.push((false, 0));
    }
    wanted.retain(|key| !preview.h4.light_passes.contains_key(key));
    if wanted.is_empty() {
        return;
    }
    let mut programs = HashMap::new();
    for key in wanted {
        let program = programs.entry(key.0).or_insert_with(|| {
            h4_light_program(reader, key.0)
                .map_err(|error| reader.note(format!("Halo 4 light shader not read: {error}")))
                .ok()
        });
        let Some(program) = program.as_ref() else {
            continue;
        };
        match h4_light_pass(program, key.1) {
            Ok(pass) => {
                preview.h4.light_passes.insert(key, Arc::new(pass));
            }
            Err(error) => reader.note(format!(
                "Halo 4 light pass {} not translated: {error}",
                key.1
            )),
        }
    }
}

/// Explicit 204's effect when `physical`, else 187's, parsed, or why not.
pub(crate) fn h4_light_program(
    reader: &TagReader,
    physical: bool,
) -> Result<Arc<crate::core::hlsl::parse::Program>, String> {
    use super::materials::shaders::{ExplicitStage, h4_explicit_path, h4_program};
    let index = if physical {
        POINT_PHYSICALLY_CORRECT
    } else {
        GOBO_SPECULAR
    };
    let path = h4_explicit_path(reader, index, ExplicitStage::Pixel)?;
    h4_program(reader, &path).map_err(|error| format!("{path}: {error}"))
}

/// A technique's `tiny_position` pixel shader over a full-screen triangle.
pub(crate) fn h4_light_pass(
    program: &crate::core::hlsl::parse::Program,
    technique: usize,
) -> Result<Gen3Pass, String> {
    let pixel = super::materials::shaders::translate_technique(
        program,
        technique,
        "tiny_position",
        Stage::Pixel,
    )?;
    Ok(Gen3Pass {
        fullscreen: true,
        vertex: crate::app::model_preview::h4::materials::h4_screen_vertex().to_owned(),
        pixel: pixel.source,
        uniforms: pixel.uniforms,
        textures: pixel.textures,
    })
}
