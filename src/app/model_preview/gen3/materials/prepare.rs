//! A material prepared for draw: its passes compiled, their values, textures and animations bound.

use crate::app::model_preview::{materials::{ResolveCaches, Values}, load::TagReader};
use super::bitmap::read_gen3_bitmap;
use super::parameters::{
    gen3_extern_bitmap, gen3_extern_change_color, gen3_parameter_value, gen3_xform,
};
use super::resolve::default_environment_maps;
use super::shield::gen3_shield;
use super::{
    Gen3Animated, Gen3Animation, Gen3Blend, Gen3Clock, Gen3Material, Gen3Pass, Gen3Sources,
    Gen3Texture, Gen3Value, RenderMethodDialect, Sampler, SamplerKind, TextureKind, elements,
};
use blam_tags::render_method::{
    ParameterSource, RenderMethod, RenderMethodAnimatedParameterType, RenderMethodBitmapExternMode,
    RenderMethodParameterType, ResolvedValue,
};
use std::sync::Arc;

/// The postprocess's `flags` bit `render_method_update_postprocess` sets for a
/// single-pass method; the field is a plain integer, with no option names.
const POSTPROCESS_SINGLE_PASS: i32 = 1 << 0;

/// The first of these a family has is what lights its objects.
const LIT_ENTRIES: [&str; 3] = ["static_sh", "static_per_vertex", "default"];

pub(in crate::app::model_preview) fn prepare_gen3_material(
    reader: &TagReader,
    values: &Values<'_>,
    caches: &mut ResolveCaches,
) -> Result<Gen3Material, String> {
    let method = values.method;
    let compiled = compile_passes(reader, method, caches)?;
    let mut material = Gen3Material {
        dialect: compiled.dialect.into(),
        albedo: compiled.albedo,
        lit: compiled.lit,
        screen_maps: screen_maps(method),
        decal: compiled.decal,
        decal_modulates_specular: compiled.decal_modulates_specular,
        after_lighting: compiled.after_lighting,
        sort_layer: values.sort_layer,
        prt: compiled.prt,
        camo: compiled.camo,
        shadow_generate: compiled.shadow_generate,
        dynamic_light: compiled.dynamic_light,
        blend: compiled.blend,
        values: Default::default(),
        textures: Vec::new(),
        change_colors: Vec::new(),
        animations: Vec::new(),
        shield: None,
        fringe: None,
        decorator: false,
    };
    if takes_shield_impact(
        compiled.blend,
        compiled.decal,
        reader.rules().gen3.dialect == RenderMethodDialect::Halo3,
    ) {
        material.shield = gen3_shield(reader, caches);
    }
    // A level load translates nothing here (LOAD-PERF E3): the level's own
    // passes bind their textures and values by name from what this binds,
    // which is every parameter the method's options declare rather than
    // those a translation of each entry reflects.
    let passes = if crate::app::model_preview::common::program_memo::reflection_only() {
        vec![Arc::new(parameter_pass(reader, values))]
    } else {
        material_passes(&material)
    };
    let clock = animation_clock(reader, compiled.screen);
    material.animations = parameter_animations(method, clock);
    for pass in &passes {
        bind_pass_values(values, pass, &mut material);
        bind_pass_textures(reader, values, pass, &mut material);
        if reader.rules().gen3.environment_maps {
            default_environment_maps(reader, pass, &mut material);
        }
    }
    Ok(material)
}

/// Every user parameter the resolved method declares, as a translation
/// names them (`UserParameter_<n>`, a bitmap's `UserParameter_<n>_xform`
/// and `UserParameterTexture_<n>`), in the options' order, as one pass with
/// no text (LOAD-PERF E3). A texture's shape is its bitmap's (a cube map or
/// a volume), which a sampler of the kit's sources declares alike. With
/// `environment_maps` (Reach), the rasterizer's two dynamic cube maps too,
/// which [`default_environment_maps`] binds by name.
fn parameter_pass(reader: &TagReader, values: &Values<'_>) -> Gen3Pass {
    use crate::core::hlsl::parse::{Scalar, Type};
    let mut uniforms = Vec::new();
    let mut textures = Vec::new();
    for parameter in values.resolved.map_or(&[][..], |resolved| resolved.parameters.as_slice()) {
        let name = &parameter.name;
        if parameter.parameter_type == RenderMethodParameterType::Bitmap {
            let uniform = format!("UserParameterTexture_{name}");
            let kind = bitmap_shape(reader, values, &uniform);
            textures.push((uniform, kind));
            uniforms.push((format!("UserParameter_{name}_xform"), Type::Vector(Scalar::Float, 4)));
        } else {
            uniforms.push((format!("UserParameter_{name}"), Type::Vector(Scalar::Float, 4)));
        }
    }
    // The material's own parameters the options do not declare (a water's
    // bump maps, scaled by its own animated parameters): their transform,
    // as [`gen3_xform`] reads it from the material (the textures bind
    // only through the options, as a translation's did).
    for parameter in &values.method.parameters {
        let xform = format!("UserParameter_{}_xform", parameter.parameter_name);
        let bitmap = parameter.parameter_type.is_none_or(|kind| kind.get() == RenderMethodParameterType::Bitmap);
        if bitmap && !uniforms.iter().any(|(name, _)| *name == xform) {
            uniforms.push((xform, Type::Vector(Scalar::Float, 4)));
        }
    }
    if reader.rules().gen3.environment_maps {
        for name in ["GlobalTexture_dynamic_environment_map_0", "GlobalTexture_dynamic_environment_map_1"] {
            textures.push((name.to_owned(), TextureKind::Cube));
        }
    }
    Gen3Pass { fullscreen: false, vertex: String::new(), pixel: String::new(), uniforms, textures }
}

/// The shape of the bitmap a user texture `uniform` binds: a cube map, a
/// volume, else flat.
fn bitmap_shape(reader: &TagReader, values: &Values<'_>, uniform: &str) -> TextureKind {
    let Some((path, index, _)) = parameter_bitmap(values, uniform) else { return TextureKind::Flat };
    let Ok(tag) = reader.load(&path, "bitmap", *b"bitm") else { return TextureKind::Flat };
    let images = elements(tag.root(), "bitmaps*");
    let Some(image) = images.get((index.max(0) as usize).min(images.len().saturating_sub(1))) else { return TextureKind::Flat };
    match image.field("type") {
        Some(kind) if kind.enum_is("cube map") => TextureKind::Cube,
        Some(kind) if kind.enum_is("3D texture") => TextureKind::Volume,
        _ => TextureKind::Flat,
    }
}

/// Whether a material's parts take the shield impact pass. Halo 3's and
/// ODST's `submit_object_mesh_parts` (Ares `render_objects.cpp` 540-562)
/// adds every lit part, opaque or transparent, decals left out, at
/// `_transparent_sort_layer_post`; elsewhere only an opaque one.
fn takes_shield_impact(blend: Gen3Blend, decal: bool, halo3: bool) -> bool {
    if halo3 {
        !decal
    } else {
        blend == Gen3Blend::Opaque
    }
}

/// What a render method's definition compiles to for its options: its
/// passes, and the flags its blend and family set.
struct CompiledPasses {
    dialect: RenderMethodDialect,
    blend: Gen3Blend,
    decal: bool,
    decal_modulates_specular: bool,
    after_lighting: bool,
    /// Whether the definition is `screen`'s, which its clock follows.
    screen: bool,
    lit: Arc<Gen3Pass>,
    albedo: Option<Arc<Gen3Pass>>,
    camo: Option<Arc<Gen3Pass>>,
    shadow_generate: Option<Arc<Gen3Pass>>,
    dynamic_light: Option<Arc<Gen3Pass>>,
    prt: [Option<Arc<Gen3Pass>>; 3],
}

/// The method's definition read, and each entry point it draws through
/// compiled for its options: their wgpu reflections (GL removal P4).
fn compile_passes(
    reader: &TagReader,
    method: &RenderMethod,
    caches: &mut ResolveCaches,
) -> Result<CompiledPasses, String> {
    let sources = caches
        .gen3_sources
        .get_or_insert_with(|| Gen3Sources::new(&reader.source));
    // A level load translates no entry here (LOAD-PERF E3): each pass is
    // kept empty, for what the material draws through, and the bindings
    // come from its parameters ([`parameter_pass`]).
    let reflection = crate::app::model_preview::common::program_memo::reflection_only();
    let untranslated = || Arc::new(Gen3Pass { fullscreen: false, vertex: String::new(), pixel: String::new(), uniforms: Vec::new(), textures: Vec::new() });
    let definition = sources
        .definition(&method.definition_path)
        .ok_or_else(|| format!("{} did not read", method.definition_path))?;
    let options: Vec<usize> = method
        .options
        .iter()
        .map(|option| (*option).max(0) as usize)
        .collect();
    let glass = method.group_tag == u32::from_be_bytes(*b"rmgl");
    let blend = definition.blend_of(&options, glass);
    // ODST's `black` has only `albedo`, which is all it needs to be black.
    let lit_entry = LIT_ENTRIES
        .iter()
        .chain(&["albedo"])
        .find(|entry| definition.entry_points.iter().any(|known| known == *entry))
        .ok_or("no lit entry point")?;
    let opaque = blend == Gen3Blend::Opaque;
    let dialect = sources.dialect();
    let rules = reader.rules().gen3;
    let has = |entry: &str| definition.entry_points.iter().any(|known| known == entry);
    // See `Gen3Rules::single_pass_entries`.
    let single_pass_entries =
        (rules.single_pass_entries && !opaque && has("single_pass_single_probe")).then_some((
            "single_pass_single_probe",
            "single_pass_single_probe_ambient",
        ));
    let lit_entry = single_pass_entries
        .as_ref()
        .map_or(lit_entry, |(entry, _)| entry);
    // `render_method_update_postprocess`: the single pass flag counts as blended.
    let single_pass = method
        .postprocess_definition
        .as_ref()
        .is_some_and(|baked| baked.flags & POSTPROCESS_SINGLE_PASS != 0);
    let own_albedo = !opaque || single_pass;
    // `render_albedo_decals`: into the albedo target, to be lit with what's under.
    let decal = definition.is_decal();
    let lit_entry = if decal { &"default" } else { lit_entry };
    let lit = if reflection {
        untranslated()
    } else if definition.name == "screen" {
        sources.screen_pass(&definition, &options)?
    } else {
        sources.pass(&definition, &options, lit_entry, own_albedo)?
    };
    let mut pass = |entry: &str, own_albedo: bool| -> Result<Arc<Gen3Pass>, String> {
        if reflection { Ok(untranslated()) } else { sources.pass(&definition, &options, entry, own_albedo) }
    };
    let albedo = (opaque
        && definition
            .entry_points
            .iter()
            .any(|entry| entry == "albedo"))
    .then(|| pass("albedo", false))
    .transpose()?;
    let camo = (definition
        .entry_points
        .iter()
        .any(|entry| entry == "active_camo"))
    .then(|| pass("active_camo", false))
    .transpose()?;
    let shadow_generate = (rules.shadow_generate && opaque && has("shadow_generate"))
        .then(|| pass("shadow_generate", false))
        .transpose()?;
    let dynamic_light = (opaque
        && definition
            .entry_points
            .iter()
            .any(|entry| entry == "dynamic_light"))
    .then(|| pass("dynamic_light", false))
    .transpose()?;
    // `render_mesh_part_default`: a mesh's `PRT vertex type` picks one.
    let mut prt = [None, None, None];
    for (slot, entry) in prt.iter_mut().zip([
        "static_prt_ambient",
        "static_prt_linear",
        "static_prt_quadratic",
    ]) {
        if opaque && has(entry) {
            *slot = Some(pass(entry, own_albedo)?);
        }
    }
    if let Some((_, ambient)) = single_pass_entries.filter(|(_, ambient)| has(ambient)) {
        prt[0] = Some(pass(ambient, own_albedo)?);
    }
    Ok(CompiledPasses {
        dialect,
        blend,
        decal,
        decal_modulates_specular: decal && definition.decal_modulates_specular(&options),
        after_lighting: definition.after_lighting(&options),
        screen: definition.name == "screen",
        lit,
        albedo,
        camo,
        shadow_generate,
        dynamic_light,
        prt,
    })
}

/// The parameters whose bitmaps the screen supplies.
fn screen_maps(method: &RenderMethod) -> Vec<String> {
    method
        .parameters
        .iter()
        .filter(|parameter| {
            parameter.bitmap_extern_mode == Some(RenderMethodBitmapExternMode::Screen)
        })
        .map(|parameter| parameter.parameter_name.clone())
        .collect()
}

/// Every pass the material draws through, the lit pass last.
fn material_passes(material: &Gen3Material) -> Vec<Arc<Gen3Pass>> {
    material
        .albedo
        .iter()
        .chain(&material.camo)
        .chain(&material.shadow_generate)
        .chain(&material.dynamic_light)
        .chain(material.prt.iter().flatten())
        .cloned()
        .chain([Arc::clone(&material.lit)])
        .collect()
}

/// Which clock the material's animated parameters run by.
fn animation_clock(reader: &TagReader, screen: bool) -> Gen3Clock {
    let rules = reader.rules().gen3;
    if screen {
        rules.screen_clock
    } else {
        rules.clock
    }
}

/// Each animated parameter that moves, as the uniform it writes.
pub(in crate::app::model_preview) fn parameter_animations(method: &RenderMethod, clock: Gen3Clock) -> Vec<Gen3Animation> {
    let mut animations = Vec::new();
    for parameter in &method.parameters {
        let uniform = match parameter.parameter_type.map(|kind| kind.get()) {
            Some(RenderMethodParameterType::Bitmap) => {
                format!("UserParameter_{}_xform", parameter.parameter_name)
            }
            _ => format!("UserParameter_{}", parameter.parameter_name),
        };
        for animated in &parameter.animated_parameters {
            let (Some(kind), Some(function)) =
                (animated.parameter_type, animated.function.as_ref())
            else {
                continue;
            };
            let writes = match kind.get() {
                RenderMethodAnimatedParameterType::Color => Gen3Animated::Color,
                RenderMethodAnimatedParameterType::ScaleUniform => Gen3Animated::ScaleUniform,
                RenderMethodAnimatedParameterType::Value
                | RenderMethodAnimatedParameterType::ScaleX => Gen3Animated::First,
                RenderMethodAnimatedParameterType::ScaleY => Gen3Animated::Second,
                RenderMethodAnimatedParameterType::TranslationX => Gen3Animated::Third,
                RenderMethodAnimatedParameterType::TranslationY
                | RenderMethodAnimatedParameterType::Alpha => Gen3Animated::Fourth,
                RenderMethodAnimatedParameterType::FrameIndex => Gen3Animated::Frame,
            };
            if function.as_constant().is_some() && animated.input_name.is_empty() {
                continue;
            }
            let uniform = match writes {
                Gen3Animated::Frame => format!("UserParameterTexture_{}", parameter.parameter_name),
                _ => uniform.clone(),
            };
            animations.push(Gen3Animation {
                uniform,
                writes,
                function: function.clone(),
                input: animated.input_name.clone(),
                range: animated.range_name.clone(),
                // `sub_140C4F690`: a period of about 0 is 1.
                period: if animated.time_period_in_seconds.abs() < 0.0001 {
                    1.0
                } else {
                    animated.time_period_in_seconds
                },
                clock,
            });
        }
    }
    animations
}

/// The values `pass`'s user parameters take: an extern's change color or
/// debug tint, a bitmap's transform, or the parameter's own value.
fn bind_pass_values(values: &Values<'_>, pass: &Gen3Pass, material: &mut Gen3Material) {
    for (uniform, _) in &pass.uniforms {
        let Some(name) = uniform.strip_prefix("UserParameter_") else {
            continue;
        };
        if let Some(ParameterSource::Extern(source)) = values
            .resolved
            .and_then(|resolved| resolved.find(name))
            .map(|found| &found.source)
        {
            let source: &'static str = source.into();
            if let Some(channel) = gen3_extern_change_color(source) {
                material.change_colors.push((uniform.clone(), channel));
            } else if source == "debug tint" {
                material
                    .values
                    .insert(uniform.clone(), Gen3Value::Floats([1.0, 1.0, 1.0, 0.0]));
            }
            continue;
        }
        let value = match name.strip_suffix("_xform") {
            Some(map) => Some(Gen3Value::Floats(gen3_xform(values, map))),
            None => gen3_parameter_value(values, name),
        };
        if let Some(value) = value {
            material.values.insert(uniform.clone(), value);
        }
    }
}

/// The bitmaps `pass`'s user textures bind, each once, with an animated one's
/// frames.
fn bind_pass_textures(
    reader: &TagReader,
    values: &Values<'_>,
    pass: &Gen3Pass,
    material: &mut Gen3Material,
) {
    for (uniform, kind) in &pass.textures {
        if material
            .textures
            .iter()
            .any(|known| known.uniform == *uniform)
        {
            continue;
        }
        // Reach's samplers' LOD bias for every texture of the method, its
        // own bitmaps, its options' and its externs alike: the bake gives
        // each postprocess texture a mode (Reach tool 0x1411623C0) and the
        // submit sets it before binding the bitmap or the extern
        // (haloreach.dll 0x1802637F4).
        if reader.rules().gen3.dialect == RenderMethodDialect::Reach
            && let Some(name) = uniform.strip_prefix("UserParameterTexture_")
        {
            let bound = parameter_bitmap(values, uniform).map(|(path, _, _)| path).unwrap_or_default();
            let bias = reach_lod_bias(reader, values.method, name, &bound);
            super::super::shaders::keep_lod_bias(&mut material.values, uniform, bias);
        }
        let animated = material.animations.iter().any(|animation| {
            animation.writes == Gen3Animated::Frame && animation.uniform == *uniform
        });
        if let Some(texture) = parameter_texture(reader, values, uniform, *kind, animated) {
            material.textures.push(texture);
        }
    }
}

/// The bitmap a user texture `uniform` (`UserParameterTexture_<name>`, the
/// DX11 compile's name for `PARAM_SAMPLER_*(<name>)`) binds: the resolved
/// method's parameter (its own value, else its option's or
/// `global_shader_options`' default bitmap), or an extern's bitmap. `None`
/// for any other name, or a parameter that binds no bitmap.
fn parameter_texture(
    reader: &TagReader,
    values: &Values<'_>,
    uniform: &str,
    kind: TextureKind,
    animated: bool,
) -> Option<Gen3Texture> {
    let (path, index, sampler) = parameter_bitmap(values, uniform)?;
    // The stored filter mode as this game's renderer samples it.
    let sampler = sampler.map(|sampler| sampler.sampled_by(reader.source.game()));
    let kind = match kind {
        TextureKind::Cube => SamplerKind::Cube,
        TextureKind::Volume => SamplerKind::Volume,
        _ => SamplerKind::Texture2D,
    };
    let (image, texels, mips) = read_gen3_bitmap(reader, &path, index, kind)?;
    let frames = if animated {
        let tag = reader.load(&path, "bitmap", *b"bitm").ok();
        let count = tag
            .as_ref()
            .map_or(0, |tag| elements(tag.root(), "bitmaps*").len());
        (0..count)
            .filter_map(|at| read_gen3_bitmap(reader, &path, at as i16, kind))
            .map(|(image, _, _)| image)
            .collect()
    } else {
        Vec::new()
    };
    Some(Gen3Texture {
        uniform: uniform.to_owned(),
        image,
        texels,
        mips,
        sampler,
        frames,
        lod_bias: crate::app::model_preview::common::image::LodBias::NONE,
    })
}

/// Reach's LOD bias mode for parameter `name`'s texture bound to `bitmap`:
/// the material bake (Reach tool 0x1411623C0) packs the parameter's
/// `bitmap sharpen mode` when it names a bitmap of its own and sets flag
/// 0x20, else 10 (bias −0.5); the submit (haloreach.dll 0x1802637F4) moves
/// a self-illum bitmap's (usage 5) by the window height
/// ([`LodBias::at`](crate::app::model_preview::common::image::LodBias::at)).
pub(in crate::app::model_preview) fn reach_lod_bias(reader: &TagReader, method: &RenderMethod, name: &str, bitmap: &str) -> crate::app::model_preview::common::image::LodBias {
    let own = method.parameters.iter().find(|parameter| parameter.parameter_name == name && !parameter.bitmap_path.is_empty());
    reach_lod_bias_with(reader, own.map(|parameter| (parameter.bitmap_flags, parameter.bitmap_sharpen_mode)), bitmap)
}

/// [`reach_lod_bias`] from the parameter's own `(bitmap flags, bitmap
/// sharpen mode)` when it names a bitmap of its own.
pub(in crate::app::model_preview) fn reach_lod_bias_with(reader: &TagReader, own: Option<(i16, i16)>, bitmap: &str) -> crate::app::model_preview::common::image::LodBias {
    const SHARPEN: i16 = 0x20;
    let mode = match own {
        Some((flags, sharpen)) if flags & SHARPEN != 0 => (sharpen & 0xF) as u8,
        _ => 10,
    };
    let by_height = reader
        .load(bitmap, "bitmap", *b"bitm")
        .ok()
        .and_then(|tag| tag.root().read_enum_name("Usage"))
        .is_some_and(|usage| usage.eq_ignore_ascii_case("self-illum map"));
    crate::app::model_preview::common::image::LodBias { mode, by_height }
}

/// The bitmap (path, image, the sampler its parameter bakes) a user texture
/// `uniform` names, as [`parameter_texture`] reads it.
fn parameter_bitmap(values: &Values<'_>, uniform: &str) -> Option<(String, i16, Option<Sampler>)> {
    let name = uniform.strip_prefix("UserParameterTexture_")?;
    let found = values.resolved.and_then(|resolved| resolved.find(name));
    match found.map(|found| &found.source) {
        // With no render target live behind an extern mode, as here,
        // the bitmap binds: `render_method_submit_volatile_per_shader`.
        Some(ParameterSource::Inline(ResolvedValue::Bitmap(binding))) => Some((
            binding.bitmap_path.clone(),
            binding.bitmap_index,
            Some(Sampler {
                address: [binding.address_mode_x, binding.address_mode_y],
                filter: binding.filter_mode,
                mips: [None; 2],
            }),
        )),
        Some(ParameterSource::Extern(extern_source)) => {
            Some((gen3_extern_bitmap(extern_source.into())?.to_owned(), 0, None))
        }
        _ => None,
    }
}

/// `method`'s resolved parameter values, as [`prepare_gen3_material`]'s
/// resolve gives them (its definition's options and
/// `global_shader_options` defaults over the method's own).
fn resolved_method(reader: &TagReader, method: &RenderMethod) -> Option<blam_tags::render_method::ResolvedRenderMethod> {
    let definition = reader.render_method_definition(&method.definition_path)?;
    Some(blam_tags::render_method::ResolvedRenderMethod::resolve(method, &definition, |path| {
        reader.render_method_option(path).map(|option| (*option).clone())
    }))
}

/// The bitmap each user texture in `uniforms` names for `method`
/// (`(uniform, path, image, sampler)`), unread: for a binding the GL
/// preview's images cannot hold (a 2D array), which the caller binds by
/// path.
pub(in crate::app::model_preview) fn parameter_bitmaps(
    reader: &TagReader,
    method: &RenderMethod,
    uniforms: &[String],
) -> Vec<(String, String, i16, Option<Sampler>)> {
    let Some(resolved) = resolved_method(reader, method) else { return Vec::new() };
    let values = Values {
        resolved: Some(&resolved),
        method,
        sort_layer: crate::app::model_preview::common::quads::GlobalSortLayer::Normal,
    };
    uniforms
        .iter()
        .filter_map(|uniform| {
            parameter_bitmap(&values, uniform).map(|(path, index, sampler)| (uniform.clone(), path, index, sampler.map(|sampler| sampler.sampled_by(reader.source.game()))))
        })
        .collect()
}

/// What `method` gives a user texture `uniform` to bind, as
/// `render_method_submit` reads its postprocess textures (Ares
/// `render_method_submit.cpp`, the pass's bitmap loop): a bitmap by
/// reference, an extern the engine fills at draw time, or nothing (no value
/// and no default: a `NONE` reference with no extern, which binds nothing).
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app::model_preview) enum ParameterBinding {
    Bitmap { path: String, index: i16 },
    Extern(String),
    Nothing,
}

/// [`ParameterBinding`] of `uniform` (`UserParameterTexture_<name>`) for
/// `method`; `None` when the name is not a user texture or the method's
/// definition does not read.
#[cfg(test)]
pub(in crate::app::model_preview) fn parameter_binding(
    reader: &TagReader,
    method: &RenderMethod,
    uniform: &str,
) -> Option<ParameterBinding> {
    let name = uniform.strip_prefix("UserParameterTexture_")?;
    let resolved = resolved_method(reader, method)?;
    Some(match resolved.find(name).map(|found| &found.source) {
        Some(ParameterSource::Inline(ResolvedValue::Bitmap(binding))) if !binding.bitmap_path.is_empty() => {
            ParameterBinding::Bitmap { path: binding.bitmap_path.clone(), index: binding.bitmap_index }
        }
        Some(ParameterSource::Extern(extern_source)) => {
            let source: &'static str = extern_source.into();
            match gen3_extern_bitmap(source) {
                // An extern the engine fills from a fixed bitmap.
                Some(path) => ParameterBinding::Bitmap { path: path.to_owned(), index: 0 },
                None => ParameterBinding::Extern(source.to_owned()),
            }
        }
        _ => ParameterBinding::Nothing,
    })
}

/// The user textures in `uniforms` that a pass translated apart from the
/// material's own passes reads (a level part's `static_per_vertex` reads
/// `g_direction_lut`, which no object entry does), bound as
/// [`prepare_gen3_material`] binds its passes': from `method` resolved
/// over its definition, `global_shader_options` included. Names that are
/// not user textures, or that bind no bitmap, are left out.
pub(in crate::app::model_preview) fn parameter_textures(
    reader: &TagReader,
    method: &RenderMethod,
    uniforms: &[(String, TextureKind)],
    animations: &[Gen3Animation],
) -> Vec<Gen3Texture> {
    let Some(resolved) = resolved_method(reader, method) else {
        return Vec::new();
    };
    let values = Values {
        resolved: Some(&resolved),
        method,
        sort_layer: crate::app::model_preview::common::quads::GlobalSortLayer::Normal,
    };
    uniforms
        .iter()
        .filter_map(|(uniform, kind)| {
            let animated = animations.iter().any(|animation| {
                animation.writes == Gen3Animated::Frame && animation.uniform == *uniform
            });
            parameter_texture(reader, &values, uniform, *kind, animated)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WP16-a-S3-03: Halo 3 gives the shield impact to a transparent part
    /// as well as an opaque one, never to a decal; the other games keep it
    /// to opaque parts.
    #[test]
    fn halo_3_shields_every_lit_part_but_a_decal() {
        assert!(takes_shield_impact(Gen3Blend::AlphaBlend, false, true));
        assert!(takes_shield_impact(Gen3Blend::Additive, false, true));
        assert!(takes_shield_impact(Gen3Blend::Opaque, false, true));
        assert!(!takes_shield_impact(Gen3Blend::Opaque, true, true));
        assert!(!takes_shield_impact(Gen3Blend::AlphaBlend, false, false));
        assert!(takes_shield_impact(Gen3Blend::Opaque, false, false));
    }
}

#[cfg(test)]
mod reach_lod_bias_tests {
    use super::*;

    /// With the Reach kit: the headset's `base_map` sets flag 0x20 with a
    /// sharpen mode of 12, so its texture samples at −1. The controls: a
    /// parameter of the shader without the flag, and one the shader does not
    /// name (the option's default bitmap), take the bake's mode 10 (−0.5).
    #[test]
    fn reach_textures_take_mode_10_unless_the_shader_sharpens_them() {
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloReach) else { return };
        let reader = TagReader::new(&source);
        let path = "objects\\cinematics\\headset\\shaders\\headset";
        let tag = reader.load(path, "shader", *b"rmsh").expect("the headset shader reads");
        let method = RenderMethod::from_tag(&tag).expect("a render method");
        let sharpened = method.parameters.iter().find(|p| p.parameter_name == "base_map").expect("base_map");
        assert!(sharpened.bitmap_flags & 0x20 != 0, "base_map sets the sharpen flag");
        let base = reach_lod_bias(&reader, &method, "base_map", &sharpened.bitmap_path);
        assert_eq!((base.mode, base.at(1080)), (12, -1.0), "the shader's own sharpen mode");
        let plain = method.parameters.iter().find(|p| p.bitmap_flags & 0x20 == 0 && !p.bitmap_path.is_empty());
        if let Some(plain) = plain {
            let bias = reach_lod_bias(&reader, &method, &plain.parameter_name, &plain.bitmap_path);
            assert_eq!(bias.mode, 10, "control: {} without the flag", plain.parameter_name);
        }
        let unnamed = reach_lod_bias(&reader, &method, "no_such_parameter", "shaders\\default_bitmaps\\bitmaps\\default_diff");
        assert_eq!((unnamed.mode, unnamed.at(720)), (10, -0.5), "control: the option's default bitmap");
    }
}
