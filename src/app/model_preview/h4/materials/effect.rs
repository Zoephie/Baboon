//! An effect's material: its shader resolved for the effect passes.

use crate::app::model_preview::{materials::ResolveCaches, load::TagReader};
use super::options::{ENTRY_DEFAULT, read_shader};
use super::resolve::{Frames, bake_material, baked_texture};
use super::{Gen3Pass, Gen3Texture, H4Submit, Stage, translate_pass};
use blam_tags::material::Material;
use std::sync::Arc;

/// An effect's `material` (a particle's, tracer's or light volume's embedded
/// one), baked as any material is, its vertex shader the system's own pass
/// of the shader's `_default` technique (`particle_techniques.fxh`).
#[derive(Debug)]
pub(crate) struct H4EffectMaterial {
    /// Handed out once per resolve and never reused, so the slot's effect
    /// GL can key this material's uploads by it across reloads (an address
    /// can come back for another material).
    pub(crate) id: u64,
    pub(crate) pass: Arc<Gen3Pass>,
    pub(crate) submit: H4Submit,
    pub(crate) values: crate::app::model_preview::gen3::shaders::Gen3Values,
    /// Each sampler's bitmap; a texture array's carries every image in
    /// `frames`, its layers in order.
    pub(crate) textures: Vec<Gen3Texture>,
    pub(crate) blend_mode: blam_tags::material::MaterialAlphaBlendMode,
    /// The first bitmap in postprocess order, which the particle reads its
    /// sprites and tight bounds from (`postprocess_frame_animation`).
    pub(crate) first_bitmap: Option<String>,
    /// The `material_shader` it was translated from (the wgpu renderer translates it again).
    #[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
    pub(crate) shader: String,
    /// The material's own parameters over the shader's defaults, by name.
    reals: std::collections::BTreeMap<String, f32>,
    bools: std::collections::BTreeMap<String, bool>,
}

impl H4EffectMaterial {
    pub(crate) fn real(&self, name: &str) -> Option<f32> {
        self.reals.get(&name.to_ascii_lowercase()).copied()
    }

    pub(crate) fn flag(&self, name: &str) -> bool {
        self.bools
            .get(&name.to_ascii_lowercase())
            .copied()
            .unwrap_or(false)
    }
}

/// A fresh [`H4EffectMaterial::id`]: never one handed out before.
fn next_material_id() -> u64 {
    static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Bake `material` and translate its `_default` technique's `vertex_pass`
/// with its `_default` pixel shader, through the load's caches
/// ([`TagReader::with_resolve_caches`]): a shader every particle, tracer or
/// light volume of the load names is read and parsed once.
pub(in crate::app::model_preview) fn resolve_h4_effect_material(
    reader: &TagReader,
    material: &Material,
    vertex_pass: &str,
) -> Result<H4EffectMaterial, String> {
    if material.shader.is_empty() {
        return Err("the material names no material shader".to_owned());
    }
    reader.with_resolve_caches(|caches| {
        // Taken out while it is borrowed alongside the caches and put back
        // either way, a failure too, as a model's materials do.
        let shader = match caches.h4.shaders.remove(&material.shader) {
            Some(known) => known,
            None => read_shader(reader, &material.shader).map_err(Arc::<str>::from),
        };
        let resolved = match &shader {
            Ok(shader) => resolve_with_shader(reader, material, vertex_pass, shader, caches),
            Err(error) => Err(error.to_string()),
        };
        caches.h4.shaders.insert(material.shader.clone(), shader);
        resolved
    })
}

/// [`resolve_h4_effect_material`] once its shader is read.
fn resolve_with_shader(
    reader: &TagReader,
    material: &Material,
    vertex_pass: &str,
    shader: &super::H4Shader,
    caches: &mut ResolveCaches,
) -> Result<H4EffectMaterial, String> {
    let (vertex, pixel) = shader.program.kept(&format!("effect|{vertex_pass}"), |program| {
        Ok((translate_pass(program, "_default", vertex_pass, Stage::Vertex)?, translate_pass(program, "_default", "_default", Stage::Pixel)?))
    })?;
    let mut pass = crate::app::model_preview::gen3::shaders::pass_of(vertex, pixel);
    // The depth fade reads the preview's depth, where the pixel shader has one.
    if pass.pixel.contains("psDepthConstants") {
        super::shaders::rewire_depth_fade(&mut pass)?;
    }
    let pass = Arc::new(pass);
    let baked = bake_material(reader, material, &shader.shader, caches);
    // A parameter's value: the material's, else the shader's default.
    let mut reals = std::collections::BTreeMap::new();
    let mut bools = std::collections::BTreeMap::new();
    for parameter in shader.shader.parameters.iter().chain(&material.parameters) {
        let name = parameter.name.to_ascii_lowercase();
        reals.insert(name.clone(), parameter.real);
        bools.insert(name, parameter.int_bool != 0);
    }
    let mut textures: Vec<Gen3Texture> = Vec::new();
    for texture in &baked.textures {
        if let Some((texture, _)) =
            baked_texture(reader, texture, &pass.textures, &textures, Frames::Array)
        {
            textures.push(texture);
        }
    }
    let first_bitmap = baked
        .textures
        .first()
        .map(|texture| texture.bitmap.clone())
        .filter(|path| !path.is_empty());
    let blend_mode = baked.alpha_blend_mode;
    let submit = H4Submit::new(baked, ENTRY_DEFAULT, ENTRY_DEFAULT, None);
    Ok(H4EffectMaterial {
        id: next_material_id(),
        pass,
        values: submit.baked_values(),
        submit,
        textures,
        blend_mode,
        first_bitmap,
        shader: material.shader.clone(),
        reals,
        bools,
    })
}

#[cfg(test)]
mod tests {
    /// Each resolve's material gets an id no other material had, so the
    /// slot's effect GL never takes a reloaded material's uploads for an
    /// earlier one's, as an address it reused could (WP17a-33).
    #[test]
    fn material_ids_are_never_reused() {
        let ids: Vec<u64> = (0..64).map(|_| super::next_material_id()).collect();
        let distinct: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(distinct.len(), ids.len());
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
