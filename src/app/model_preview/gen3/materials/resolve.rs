//! A gen3 material's default environment maps, bound to its pass. Resolving
//! the render method is the engine's (`render_method_types`).

use crate::app::model_preview::load::TagReader;
use super::bitmap::read_gen3_bitmap;
use super::{Gen3Material, Gen3Pass, Gen3Texture, Sampler, SamplerKind};
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};

// A render method's resolve (Reach's version update and reference shader,
// an embedded method, a resolved map) is the engine's.
#[allow(unused_imports)]
pub(in crate::app::model_preview) use blam_sim::render_methods::render_method_types::{
    read_resolved_map, reference_shader, resolve_embedded_method, shader_version_update,
};

/// Reach's cube maps are the rasterizer's own, not a shader's externs. With no
/// level, `render_method_submit_dynamic_cubemap` (MCC `sub_140817F70`) binds
/// `rasterizer_globals`' default bitmap 2 to both, clamped, trilinear.
pub(super) fn default_environment_maps(
    reader: &TagReader,
    pass: &Gen3Pass,
    material: &mut Gen3Material,
) {
    const DEFAULT_CUBE: &str = "shaders\\default_bitmaps\\bitmaps\\default_dynamic_cube_map";
    for (uniform, _) in &pass.textures {
        let wanted = matches!(
            uniform.as_str(),
            "GlobalTexture_dynamic_environment_map_0" | "GlobalTexture_dynamic_environment_map_1"
        );
        if !wanted
            || material
                .textures
                .iter()
                .any(|known| known.uniform == *uniform)
        {
            continue;
        }
        let Some((image, texels, mips)) =
            read_gen3_bitmap(reader, DEFAULT_CUBE, 0, SamplerKind::Cube)
        else {
            continue;
        };
        let sampler = Sampler {
            address: [BitmapAddressMode::Clamp; 2],
            filter: BitmapFilterMode::Trilinear,
            mips: [None; 2],
        };
        material.textures.push(Gen3Texture::sampled(uniform.clone(), image, texels, mips, Some(sampler)));
    }
}
