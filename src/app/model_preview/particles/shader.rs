//! The sprite shader that particles, strips, leaves and tracers share, read from its render method, and the sprite vertex.

use crate::app::model_preview::load::TagReader;
use super::look::{AlbedoConstants, ParticleAlbedo, ParticleLighting};
use super::rules::ParticleRules;
use super::{
    FIXED_EXPOSURE, FunctionValues, Gen3Bitmap, Gen3Blend, Sampler, SamplerKind, dot, elements, read_gen3_bitmap,
    read_h3_definition, read_resolved_map, resolve_embedded_method, stops_alt_exposure,
    stops_exposure, tag_function_at, ViewFrame,
};
use blam_tags::render_method::{
    BitmapAddressMode, BitmapFilterMode, ParameterSource, ResolvedRenderMethod, ResolvedValue,
};
use blam_tags::{TagFieldData, TagStruct};

/// `map_to_vector3d_range` (`function_fx.hlsl`), as the kit's PC source
/// computes it in single precision: the cosine of the ends' `safe_normalize`
/// (`v · rsqrt(v·v)`, zero for a zero vector), held under `1 − 1e-5`
/// (`_1_minus_epsilon`), then `(sin((1−t)a)·from + sin(t·a)·to) / sin(a)`,
/// unnormalized. Ends that normalize to exactly opposite ways
/// ((0, 0, 0.1) and its negative: the cosine is −1) leave no sine and give
/// NaN, as the shader's 0/0 does; ends whose rounding stops just short of −1
/// (s3d_turf's steam self-acceleration, (0.05, 0.05, 0.05) to its negative:
/// −0.99999994) are finite, the turn's limit `from · cos(tπ)` within single
/// precision's cancellation. `rsqrt` is one instruction with one rounding
/// (D3D `rsq`, the PC branch of `utilities_fx`'s `safe_normalize`; MCC runs
/// `c_particle_emitter_gpu`'s update on the GPU), so it is taken as the
/// correctly rounded reciprocal root, worked in double and rounded once
/// `[inferred: a GPU's own rsq may round otherwise; the game shows the
/// steam, so its cosine is not below −1]`. Rounding twice (`1 / sqrt` in
/// single precision, then the multiply) gives −1.0000002 for the steam's
/// ends, a NaN sine and no steam (F15 H3-TURF).
pub(in crate::app::model_preview) fn slerped([from, to]: [[f32; 3]; 2], t: f32) -> [f32; 3] {
    let unit = |v: [f32; 3]| {
        let length = dot(v, v);
        if length > 0.0 {
            let inverse = (1.0 / f64::from(length).sqrt()) as f32;
            v.map(|axis| axis * inverse)
        } else {
            [0.0; 3]
        }
    };
    const ONE_MINUS_EPSILON: f32 = 1.0 - 0.00001;
    let cos = dot(unit(from), unit(to)).min(ONE_MINUS_EPSILON);
    let sin = (1.0 - cos * cos).sqrt();
    let angle = cos.acos();
    let (near, far) = (((1.0 - t) * angle).sin(), (t * angle).sin());
    std::array::from_fn(|axis| (near * from[axis] + far * to[axis]) / sin)
}

/// A point, a vector, or a radius and angles, whichever a property has.
/// A radius and angles (`s_editable_vector3d`'s editing format) become the
/// vector the tool's field proc makes of them, radius × the angles'
/// direction (MCC Reach tool 0x140E64FE0, Halo 3 tool 0x140AA28F0:
/// `vector3d_from_euler_angles2d` scaled by the radius), so a radius of 0 is
/// no vector: forge_halo's falls mist, from pitch π to radius 0, was given
/// two opposite unit ends and drew NaN.
pub(in crate::app::model_preview) fn read_ends(property: TagStruct<'_>) -> [[f32; 3]; 2] {
    let end = |name: &str| -> [f32; 3] {
        if let Some(angled) = property.descend(name) {
            let angles = angled.read_euler2d("Euler angles");
            return editable_vector(angled.read_real("Radius").unwrap_or(0.0), angles.yaw, angles.pitch);
        }
        match property.field(name).and_then(|field| field.value()) {
            Some(TagFieldData::RealPoint3d(point)) => [point.x, point.y, point.z],
            Some(TagFieldData::RealVector3d(vector)) => [vector.i, vector.j, vector.k],
            Some(TagFieldData::RealPoint2d(point)) => [point.x, point.y, 0.0],
            Some(TagFieldData::RealVector2d(vector)) => [vector.i, vector.j, 0.0],
            _ => [0.0; 3],
        }
    };
    [end("Starting interpolant"), end("Ending interpolant")]
}

/// `s_editable_vector3d`'s editing format as the tool's field proc turns it
/// into the vector ([`read_ends`]): `radius` × `vector3d_from_euler_angles2d`.
pub(in crate::app::model_preview) fn editable_vector(radius: f32, yaw: f32, pitch: f32) -> [f32; 3] {
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let (sin_pitch, cos_pitch) = pitch.sin_cos();
    [cos_yaw * cos_pitch, sin_yaw * cos_pitch, sin_pitch].map(|axis| axis * radius)
}

/// What particles, beams and contrails ask of a shader alike.
#[derive(Debug)]
pub(crate) struct SpriteShader {
    pub(crate) albedo: ParticleAlbedo,
    pub(crate) blend: Gen3Blend,
    pub(crate) black_point: bool,
    pub(crate) frame_blend: bool,
    /// `depth_fade_range`, with the `depth_fade` option on.
    pub(crate) depth_fade: Option<f32>,
    pub(in crate::app::model_preview) add: [f32; 3],
    /// Reach's: `add` is at `V_ILLUM_EXPOSURE` (`default_vs`).
    pub(in crate::app::model_preview) add_at_illum: bool,
    /// Reach's beams: `sample_diffuse` takes a `particle_alpha` of 1
    /// (`effects__beam.hlsl` l.373–458), not the vertex's alpha.
    pub(crate) unit_particle_alpha: bool,
    /// `alpha_test.hlsl`: under a half of alpha it is gone, and otherwise
    /// solid, writing depth like anything opaque.
    pub(crate) alpha_test: bool,
    /// Whether the pixel is lit, as `per_pixel_ravi_order_3` is.
    pub(crate) lit_pixels: bool,
    /// `sort layer`: `transparent_layer_and_z_sort_proc` goes by this first.
    pub(crate) sort_layer: crate::app::model_preview::common::quads::GlobalSortLayer,
    /// `distortion_scale`, for what bends the scene instead of covering it.
    pub(crate) distortion: Option<f32>,
    pub(in crate::app::model_preview) lighting: ParticleLighting,
    /// `starting_uv_scale` and `ending_uv_scale`.
    pub(in crate::app::model_preview) uv_scale: [f32; 2],
    pub(crate) base_map: Option<Gen3Bitmap>,
    pub(crate) alpha_map: Option<Gen3Bitmap>,
    pub(crate) palette_map: Option<Gen3Bitmap>,
    /// `base_map2`, which only `palettized_plasma` reads.
    pub(crate) second_map: Option<Gen3Bitmap>,
    /// `base_map`'s, `alpha_map`'s, `palette`'s and `base_map2`'s, as baked.
    pub(crate) samplers: [Option<Sampler>; 4],
    pub(crate) constants: AlbedoConstants,
    /// Reach's `per_pixel_smooth`: `contrast_scale` and `contrast_offset`.
    pub(in crate::app::model_preview) contrast: [f32; 2],
    /// Reach's `warp` `sphere`: `sphere_warp_scale`.
    pub(crate) sphere_warp: Option<f32>,
    /// Reach's `depth_fade` `palette_shift`: `palette_shift_amount`.
    pub(crate) palette_shift: Option<f32>,
    /// Reach's plasmas read `base_map2` at the second sprite
    /// (`particle_render.hlsl`'s `texcoord_sprite1`), not the first.
    pub(crate) plasma_second_sprite: bool,
    /// Halo 3's and ODST's `fog` option `on`: each vertex's colour is dimmed
    /// by the atmosphere's extinction from the eye and gains its in-scatter
    /// (`particle_render.hlsl`'s `compute_scattering(Camera_Position,
    /// position)`).
    pub(crate) fog: bool,
    /// Reach's `fog` option `on`: the same in the vertex shader, from the
    /// level's fog table (`get_atmosphere_fog_optimized_LUT`), under
    /// `SCOPE_TRANSPARENTS`, which a particle draws in.
    pub(crate) reach_fog: bool,
    /// The base, alpha, palette and second maps' sampler LOD bias: Reach's
    /// particles submit through `render_method_submit` (Reach tool
    /// 0x1411D40D0 → 0x14119AE20 → 0x14119C7E0, which packs each texture's
    /// mode), mode 10 unless the shader sharpens the map; none for Halo 3
    /// and ODST.
    pub(crate) lod_bias: [crate::app::model_preview::common::image::LodBias; 4],
}

impl SpriteShader {
    /// The constant self-illumination added: `self_illum_color *
    /// V_ILLUM_EXPOSURE` (`particle_render.hlsl`; Halo 3's kit defines
    /// `V_ILLUM_EXPOSURE` as `v_alt_exposure.g` too,
    /// `hlsl_constant_persist.fx`), at the area screen effects' exposure
    /// `stops` where it is Reach's, and at the object preview's fixed
    /// `v_alt_exposure.y` where it is Halo 3's.
    pub(crate) fn add(&self, stops: f32) -> [f32; 3] {
        let exposure = if self.add_at_illum {
            stops_alt_exposure(stops)[1]
        } else if cfg!(test) && std::env::var_os("BABOON_P2_ILLUM_UNSCALED").is_some() {
            // GL-P2's toggle (tests only): the add as it was before H3-FX round 4.
            1.0
        } else {
            FIXED_EXPOSURE
        };
        self.add.map(|channel| channel * exposure)
    }

    /// [`Self::add`] at a view's `V_ILLUM_EXPOSURE` (a level's camera fx),
    /// for Halo 3's; Reach's keeps its area screen effects' `stops`.
    pub(crate) fn add_at(&self, stops: f32, illum: Option<f32>) -> [f32; 3] {
        match illum {
            Some(illum) if !self.add_at_illum => self.add.map(|channel| channel * illum),
            _ => self.add(stops),
        }
    }

    /// Reach's `per_pixel_smooth` contrast, when its pixels are lit so.
    pub(crate) fn smooth_contrast(&self) -> Option<[f32; 2]> {
        (self.lighting == ParticleLighting::PerPixelSmooth).then_some(self.contrast)
    }

    /// What a leaf draws with: only a map, cut out at half its alpha.
    pub(in crate::app::model_preview) fn plain(blend: Gen3Blend) -> Self {
        Self {
            albedo: ParticleAlbedo::Diffuse,
            blend,
            black_point: false,
            frame_blend: false,
            depth_fade: None,
            add: [0.0; 3],
            add_at_illum: false,
            unit_particle_alpha: false,
            alpha_test: false,
            lit_pixels: false,
            sort_layer: crate::app::model_preview::common::quads::GlobalSortLayer::Normal,
            distortion: None,
            lighting: ParticleLighting::None,
            uv_scale: [1.0; 2],
            base_map: None,
            alpha_map: None,
            palette_map: None,
            second_map: None,
            samplers: [None; 4],
            constants: AlbedoConstants::default(),
            contrast: [0.0; 2],
            sphere_warp: None,
            palette_shift: None,
            plasma_second_sprite: false,
            fog: false,
            reach_fog: false,
            lod_bias: [crate::app::model_preview::common::image::LodBias::NONE; 4],
        }
    }

    pub(crate) fn alpha_tested(blend: Gen3Blend, base_map: Gen3Bitmap) -> Self {
        // `leaf_system_render_opaque` binds its plate clamped and bilinear.
        let plate = Sampler {
            address: [BitmapAddressMode::Clamp; 2],
            filter: BitmapFilterMode::Bilinear,
            mips: [None; 2],
        };
        Self {
            alpha_test: true,
            base_map: Some(base_map),
            samplers: [Some(plate), None, None, None],
            ..Self::plain(blend)
        }
    }

    #[cfg(test)]
    pub(crate) fn blank() -> Self {
        Self::plain(Gen3Blend::Additive)
    }
}

/// `sort layer`, by option name: what is unset is `normal`.
pub(in crate::app::model_preview) fn gen3_sort_layer(shader: TagStruct<'_>) -> crate::app::model_preview::common::quads::GlobalSortLayer {
    match shader.read_enum_option("sort layer").as_deref() {
        Some("pre-pass") => crate::app::model_preview::common::quads::GlobalSortLayer::PrePass,
        Some("post-pass") => crate::app::model_preview::common::quads::GlobalSortLayer::PostPass,
        _ => crate::app::model_preview::common::quads::GlobalSortLayer::Normal,
    }
}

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
    let reach_method = ParticleRules::of(reader.source.game()).later_render_method;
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
            [crate::app::model_preview::common::image::LodBias::NONE; 4]
        },
    })
}

/// The sprite's maps, in [`SpriteShader::samplers`]' order.
const SPRITE_MAPS: [&str; 4] = ["base_map", "alpha_map", "palette", "base_map2"];

/// Reach's LOD bias for the sprite map `name`: the shader's own parameter's
/// flags and sharpen mode when it names a bitmap, the bound bitmap's usage
/// (`reach_lod_bias_with`).
fn reach_sprite_lod_bias(reader: &TagReader, shader: TagStruct<'_>, resolved: Option<&ResolvedRenderMethod>, name: &str) -> crate::app::model_preview::common::image::LodBias {
    let own = parameter(shader, name).filter(|own| own.read_tag_ref_path("bitmap").is_some_and(|path| !path.is_empty())).map(|own| {
        (own.read_int_any("bitmap flags").unwrap_or(0) as i16, own.read_int_any("bitmap sharpen mode").unwrap_or(0) as i16)
    });
    let bound = match resolved.and_then(|resolved| resolved.find(name)).map(|found| &found.source) {
        Some(ParameterSource::Inline(ResolvedValue::Bitmap(binding))) => binding.bitmap_path.clone(),
        _ => String::new(),
    };
    crate::app::model_preview::gen3::materials::reach_lod_bias_with(reader, own, &bound)
}

/// A resolved parameter's value, when the resolver bakes one in.
fn inline_value(resolved: Option<&ResolvedRenderMethod>, name: &str) -> Option<ResolvedValue> {
    let ParameterSource::Inline(value) = &resolved?.find(name)?.source else {
        return None;
    };
    Some(value.clone())
}

pub(in crate::app::model_preview) fn inline_real(
    resolved: Option<&ResolvedRenderMethod>,
    name: &str,
) -> Option<f32> {
    match inline_value(resolved, name)? {
        ResolvedValue::Real(real) => Some(real),
        _ => None,
    }
}

pub(super) fn parameter<'a>(shader: TagStruct<'a>, name: &str) -> Option<TagStruct<'a>> {
    let parameters = elements(shader, "parameters");
    parameters
        .into_iter()
        .find(|parameter| parameter.read_string_id("parameter name").as_deref() == Some(name))
}

/// The function of the shader's parameter `name`'s first animator, at rest
/// (input and range 0): how a Halo 3 sprite shader's authored value reads.
fn parameter_at_rest(shader: TagStruct<'_>, name: &str) -> Option<f32> {
    first_animator(shader, name).map(|function| function.evaluate(0.0, 0.0))
}

/// [`parameter_at_rest`] for a colour parameter.
fn color_at_rest(shader: TagStruct<'_>, name: &str) -> Option<[f32; 3]> {
    let color = first_animator(shader, name)?.evaluate_color(0.0, 0.0);
    Some([color.red, color.green, color.blue])
}

fn first_animator(shader: TagStruct<'_>, name: &str) -> Option<blam_tags::TagFunction> {
    let found = parameter(shader, name)?;
    let animated = elements(found, "animated parameters").first().copied()?;
    tag_function_at(&animated, "function")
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

/// A map's `_xform`, its scale then its offset, from its animators at rest.
fn sprite_xform(shader: TagStruct<'_>, name: &str) -> [f32; 4] {
    let mut xform = [1.0, 1.0, 0.0, 0.0];
    let Some(found) = parameter(shader, name) else {
        return xform;
    };
    for animated in elements(found, "animated parameters") {
        let Some(function) = tag_function_at(&animated, "function") else {
            continue;
        };
        let value = function.evaluate(0.0, 0.0);
        match animated.read_enum_option("type").as_deref() {
            Some("scale uniform") => xform[..2].fill(value),
            Some("scale x") => xform[0] = value,
            Some("scale y") => xform[1] = value,
            Some("translation x") => xform[2] = value,
            Some("translation y") => xform[3] = value,
            _ => {}
        }
    }
    xform
}

fn read_albedo_constants(
    shader: TagStruct<'_>,
    resolved: Option<&ResolvedRenderMethod>,
    later_render_method: bool,
) -> AlbedoConstants {
    let real = |name: &str| inline_real(resolved, name).unwrap_or(0.0);
    let tint = match inline_value(resolved, "tint_color") {
        // The resolved slots are R, G, B, A (the constant-buffer order).
        Some(ResolvedValue::Color([red, green, blue, _])) => [red, green, blue],
        _ => [1.0; 3],
    };
    // `albedo_palettized_plasma.render_method_option`'s, which Reach's 2d
    // plasma shares.
    let alpha_modulation = if later_render_method {
        inline_real(resolved, "alpha_modulation_factor").unwrap_or(0.1)
    } else {
        real("alpha_modulation_factor")
    };
    AlbedoConstants {
        tint,
        modulation: real("modulation_factor"),
        alpha_modulation,
        base_xform: sprite_xform(shader, "base_map"),
        second_xform: sprite_xform(shader, "base_map2"),
    }
}

/// One corner of a quad, as the particle program reads it.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ParticleCorner {
    pub(crate) place: [f32; 3],
    pub(crate) sprite: [f32; 2],
    pub(crate) next_sprite: [f32; 2],
    pub(crate) billboard: [f32; 2],
    pub(crate) color: [f32; 4],
    /// Frame blend, palette row and black point.
    pub(crate) extra: [f32; 3],
    /// What a distortion's map leans along: its tangent and binormal, at scale.
    pub(crate) lean: [[f32; 3]; 2],
    /// `per_pixel_ravi_order_3`'s normal, bent as `surface_basis` bends it.
    pub(crate) normal: [f32; 3],
    /// `m_color_add` past the shader's constant self-illumination: the
    /// `fog` option's in-scatter at the frame's exposure
    /// (`particle_render.hlsl`: `m_color_add += inscatter * v_exposure.x`),
    /// added to the lit colour except under a multiply.
    pub(crate) add: [f32; 3],
}

/// What a particle system's or a strip's vertices are drawn from this frame:
/// the object's function values and bones, the view, Halo 3's lighting
/// constants, the time, the effect's onset and the area screen effects'
/// exposure `stops`.
#[derive(Clone, Copy)]
pub(crate) struct ParticleDraw<'a> {
    pub(crate) values: Option<&'a FunctionValues>,
    pub(crate) bones: Option<&'a [[f32; 4]]>,
    pub(crate) view: &'a ViewFrame,
    pub(crate) lighting: &'a [[f32; 4]; 10],
    pub(crate) time: f32,
    pub(crate) onset: f32,
    pub(crate) stops: f32,
    /// The effect's lighting sample's diffuse (`effect_lightprobe_get_diffuse_tint`),
    /// which `tint from diffuse texture` multiplies a particle by: the
    /// object's lighting sample's (blam-sim `ObjectLight::diffuse`), as an
    /// effect that samples its lightprobe adopts its object's sample (Ares
    /// `effects.cpp:6741`); an object with no level around it has the
    /// default sample's 0. `[inferred]` The effect's `samples diffuse
    /// texture` bit (11, `effect_create_lighting_samples` `:6696`) is set
    /// by no tag field (the tool's): a particle with the tint is taken to
    /// set it; without it the default sample's 0 would stand.
    pub(crate) diffuse: [f32; 3],
}

/// `default_vs`' exposure: none for a multiply, nor for Halo 2, whose colours
/// are what shows. Halo 3's at its own; Reach's additives at
/// `V_ILLUM_EXPOSURE` (`v_alt_exposure.y`) and the rest at `v_exposure.x`,
/// at the area screen effects' `stops`. Beams and contrails take the same
/// (`effects__beam.hlsl` and `effects__contrail_render.hlsl`, l.258–269).
pub(in crate::app::model_preview) fn particle_exposure(
    blend: Gen3Blend,
    exposed: bool,
    reach_exposure_stops: bool,
    stops: f32,
) -> f32 {
    if blend == Gen3Blend::Multiply || !exposed {
        1.0
    } else if !reach_exposure_stops {
        FIXED_EXPOSURE
    } else if matches!(blend, Gen3Blend::Additive | Gen3Blend::AddSrcTimesSrcAlpha) {
        stops_alt_exposure(stops)[1]
    } else {
        stops_exposure(stops)[0]
    }
}

/// `compute_variant`.
pub(super) fn frame_variant(input: f32, count: usize, one_shot: bool, backwards: bool) -> f32 {
    if count <= 1 {
        return 0.0;
    }
    let count = (if one_shot { count - 1 } else { count }) as f32;
    let variant = count * input;
    if backwards { count - variant } else { variant }
}
