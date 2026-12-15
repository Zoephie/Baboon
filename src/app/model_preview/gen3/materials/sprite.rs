//! A particle's sprite shader read from its render method: its definition's
//! options, the resolver's baked values and its maps decoded as the renderer
//! binds them. The shader itself is the simulation's
//! (`particles::SpriteShader`); reading it decodes bitmaps, which is the
//! host's.

use blam_sim::render::render_blend::Gen3DefinitionBlend;
use crate::app::model_preview::load::TagReader;
use blam_sim::effects::particles::ParticleAlbedo;
use blam_sim::effects::particles::ParticleLighting;
use blam_sim::effects::particles::SpriteShader;
use blam_sim::effects::particles::color_at_rest;
use blam_sim::effects::particles::gen3_sort_layer;
use blam_sim::effects::particles::inline_real;
use blam_sim::effects::particles::inline_value;
use blam_sim::effects::particles::parameter;
use blam_sim::effects::particles::parameter_at_rest;
use blam_sim::effects::particles::read_albedo_constants;
use blam_sim::tag_files::tag_fields::elements;
use blam_sim::bitmaps::bitmap_images::Sampler;
use blam_tags::bitmap::SamplerKind;
use crate::app::model_preview::gen3::shaders::read_h3_definition;
use super::{Gen3Bitmap, read_gen3_bitmap, read_resolved_map, resolve_embedded_method};
use blam_tags::render_method::{
    ParameterSource, ResolvedRenderMethod, ResolvedValue,
};
use blam_tags::TagStruct;

/// A sprite system's `actual shader?`, by its options' names. Reach's options
/// (`shaders\particle.render_method_definition`) read their parameters
/// through the resolver, falling to what their option tags default them to.
pub(in crate::app::model_preview) fn read_sprite_shader(
    reader: &TagReader,
    shader: TagStruct<'_>,
) -> Option<SpriteShader> {
    let definition = shader
        .read_tag_ref_path("definition")
        .filter(|path| !path.is_empty())?;
    let definition = read_h3_definition(reader, &definition)?;
    let options: Vec<usize> = elements(shader, "options")
        .iter()
        .map(|option| option.read_int_any("short").unwrap_or(0).max(0) as usize)
        .collect();
    let chosen = |category: &str| {
        definition
            .chosen(category, &options)
            .unwrap_or_default()
            .to_owned()
    };
    let reach_method = reader.rules().sim.particles.later_render_method;
    let resolved = resolve_embedded_method(reader, shader);
    let resolved_real =
        |name: &str, default: f32| inline_real(resolved.as_ref(), name).unwrap_or(default);
    // Reach reads `self_illum_color`, `distortion_scale` and the uv scales
    // through the resolver like its other parameters, so an unauthored one
    // takes its option tag's default (`specialized_rendering_distortion`'s
    // `distortion_scale` is 2) and a reference shader's value applies;
    // Halo 3 reads the shader's own parameters.
    let at_rest_or_resolved = |name: &str, default: f32| {
        if reach_method {
            resolved_real(name, default)
        } else {
            parameter_at_rest(shader, name).unwrap_or(default)
        }
    };
    let add = (chosen("self_illumination") == "constant_color")
        .then_some(shader)
        .and_then(|shader| {
            if reach_method {
                match inline_value(resolved.as_ref(), "self_illum_color") {
                    Some(ResolvedValue::Color([red, green, blue, _])) => Some([red, green, blue]),
                    _ => None,
                }
            } else {
                color_at_rest(shader, "self_illum_color")
            }
        })
        .unwrap_or([0.0; 3]);
    let ([base_map, alpha_map, palette_map, second_map], samplers) =
        read_maps(reader, shader, resolved.as_ref());
    let depth_fade = chosen("depth_fade");
    // `compute_depth_fade`: Reach's `low_res` is `on` on DirectX 11, its
    // four taps being the 360's alone, and `palette_shift` fades as `on` does.
    let fades = if reach_method {
        matches!(depth_fade.as_str(), "on" | "low_res" | "palette_shift")
    } else {
        depth_fade == "on"
    };
    let albedo = ParticleAlbedo::named(&chosen("albedo"));
    Some(SpriteShader {
        albedo,
        blend: definition.blend(&options),
        black_point: chosen("black_point") == "on",
        frame_blend: chosen("frame_blend") == "on",
        depth_fade: (fades && chosen("blend_mode") != "opaque").then(|| {
            let range = if reach_method {
                resolved_real("depth_fade_range", 0.1)
            } else {
                parameter_at_rest(shader, "depth_fade_range").unwrap_or(1.0)
            };
            range.max(1e-4)
        }),
        add,
        add_at_illum: false,
        unit_particle_alpha: false,
        alpha_test: false,
        lit_pixels: chosen("lighting") == "per_pixel_ravi_order_3",
        sort_layer: gen3_sort_layer(shader),
        distortion: chosen("specialized_rendering")
            .starts_with("distortion")
            .then(|| at_rest_or_resolved("distortion_scale", 1.0)),
        lighting: match chosen("lighting").as_str() {
            "per_vertex_ravi_order_0" => ParticleLighting::Ambient,
            "per_pixel_ravi_order_3" => ParticleLighting::Directional,
            "per_vertex_ambient" => ParticleLighting::PerVertexAmbient,
            "per_pixel_smooth" => ParticleLighting::PerPixelSmooth,
            // `smoke_lighting` draws normals into the low-res transparency
            // buffer, and `lit_particle_overdraw_apply.hlsl` lights that in a
            // pass of its own, whose compositing was not read: it draws unlit.
            _ => ParticleLighting::None,
        },
        uv_scale: ["starting_uv_scale", "ending_uv_scale"]
            .map(|name| at_rest_or_resolved(name, 1.0)),
        base_map,
        alpha_map,
        palette_map,
        second_map,
        samplers,
        constants: read_albedo_constants(shader, resolved.as_ref(), reach_method),
        // `smooth_lighting.render_method_option`'s defaults.
        contrast: [
            resolved_real("contrast_scale", 0.5),
            resolved_real("contrast_offset", 0.5),
        ],
        // `warp_sphere.render_method_option`'s default.
        sphere_warp: (reach_method && chosen("warp") == "sphere")
            .then(|| resolved_real("sphere_warp_scale", 0.41)),
        // `depth_fade_palette_shift.render_method_option`'s default.
        palette_shift: (reach_method && depth_fade == "palette_shift")
            .then(|| resolved_real("palette_shift_amount", 0.5)),
        plasma_second_sprite: reach_method
            && matches!(
                albedo,
                ParticleAlbedo::PalettePlasma | ParticleAlbedo::Palette2dPlasma
            ),
        // Reach's particle `fog` was not read: only Halo 3's and ODST's.
        fog: !reach_method && chosen("fog") == "on",
        reach_fog: reach_method && chosen("fog") == "on",
        lod_bias: if reach_method {
            SPRITE_MAPS.map(|name| reach_sprite_lod_bias(reader, shader, resolved.as_ref(), name))
        } else {
            [blam_sim::bitmaps::bitmap_images::LodBias::NONE; 4]
        },
    })
}

/// The sprite's maps, in [`SpriteShader::samplers`]' order.
const SPRITE_MAPS: [&str; 4] = ["base_map", "alpha_map", "palette", "base_map2"];

/// Reach's LOD bias for the sprite map `name`: the shader's own parameter's
/// flags and sharpen mode when it names a bitmap, the bound bitmap's usage
/// (`reach_lod_bias_with`).
fn reach_sprite_lod_bias(reader: &TagReader, shader: TagStruct<'_>, resolved: Option<&ResolvedRenderMethod>, name: &str) -> blam_sim::bitmaps::bitmap_images::LodBias {
    let own = parameter(shader, name).filter(|own| own.read_tag_ref_path("bitmap").is_some_and(|path| !path.is_empty())).map(|own| {
        (own.read_int_any("bitmap flags").unwrap_or(0) as i16, own.read_int_any("bitmap sharpen mode").unwrap_or(0) as i16)
    });
    let bound = match resolved.and_then(|resolved| resolved.find(name)).map(|found| &found.source) {
        Some(ParameterSource::Inline(ResolvedValue::Bitmap(binding))) => binding.bitmap_path.clone(),
        _ => String::new(),
    };
    crate::app::model_preview::gen3::materials::reach_lod_bias_with(reader, own, &bound)
}

fn read_map(reader: &TagReader, shader: TagStruct<'_>, name: &str) -> Option<Gen3Bitmap> {
    let path = parameter(shader, name)?
        .read_tag_ref_path("bitmap")
        .filter(|path| !path.is_empty())?;
    read_gen3_bitmap(reader, &path, 0, SamplerKind::Texture2D)
}

/// A sprite shader's maps, and the sampler each is baked with, from its
/// `resolved` method. Failing to resolve leaves what it authored, on the
/// preview's default sampler.
fn read_maps(
    reader: &TagReader,
    shader: TagStruct<'_>,
    resolved: Option<&ResolvedRenderMethod>,
) -> ([Option<Gen3Bitmap>; 4], [Option<Sampler>; 4]) {
    const MAPS: [&str; 4] = SPRITE_MAPS;
    let Some(resolved) = resolved else {
        return (MAPS.map(|name| read_map(reader, shader, name)), [None; 4]);
    };
    let (mut bitmaps, mut samplers) = ([const { None }; 4], [None; 4]);
    for (at, name) in MAPS.into_iter().enumerate() {
        if let Some((bitmap, sampler)) = read_resolved_map(reader, resolved, name) {
            (bitmaps[at], samplers[at]) = (Some(bitmap), Some(sampler));
        }
    }
    (bitmaps, samplers)
}
