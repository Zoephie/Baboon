//! A Halo 4 material resolved for draw, with the screen and hologram materials.

use blam_sim::tag_files::tag_fields::has_flag;
use crate::app::model_preview::gen3::materials::read_gen3_bitmap;
use crate::app::model_preview::materials::{SlotBitmap, cached_bitmap};
use crate::app::model_preview::materials::MaterialTextures;
use crate::app::model_preview::materials::ResolveCaches;
use blam_sim::bitmaps::bitmap_texels::TextureImage;
use crate::app::model_preview::materials::TextureSlot;
use crate::app::model_preview::load::TagReader;
use blam_tags::TagFile;
use super::options::{
    ENTRY_ALBEDO, ENTRY_DEFAULT, ENTRY_SINGLE_PASS_SINGLE_PROBE, ENTRY_STATIC_PROBE, H4Shader,
    bitmap_kind, h4_blend, h4_sampler, read_shader,
};
use super::{
    Gen3Blend, Gen3Material, Gen3MaterialDialect, Gen3Pass, Gen3Texture, H4HologramPost,
    H4ScreenMaterial, H4Submit, Sampler, SamplerKind, Stage, TextureKind, elements,
};
use super::submit::HologramKind;
use blam_tags::material::{
    BakedMaterial, BakedTexture, Material, MaterialShader, bake, shader_flags,
};
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};
use std::collections::HashMap;
use blam_sim::bitmaps::bitmap_images::Image;
use std::sync::Arc;

/// What a resolve keeps of Halo 4's across a model's materials.
#[derive(Default)]
pub(in crate::app::model_preview) struct H4ResolveCaches {
    /// The material shaders by path, read and parsed once.
    pub(in crate::app::model_preview) shaders: HashMap<String, Result<super::H4Shader, Arc<str>>>,
    /// The explicit shaders' parsed effects by path ([`super::shaders::h4_program`]).
    pub(in crate::app::model_preview) programs:
        HashMap<String, Result<Arc<crate::core::hlsl::parse::Program>, Arc<str>>>,
    /// Bitmaps by path: whether each exists, and is a cube.
    pub(in crate::app::model_preview) bitmap_kinds: HashMap<String, Option<bool>>,
    /// `rasterizer_globals`' two hologram screen materials, read once, or
    /// why they could not be.
    pub(in crate::app::model_preview) hologram_post:
        Option<Result<Arc<super::submit::H4HologramPost>, Arc<str>>>,
    /// `globals`' `camo distortion texture`, read once.
    pub(in crate::app::model_preview) camo_texture: blam_sim::tag_files::lazy::Tried<String>,
}

/// A full-screen triangle for an explicit shader's pass, its texcoord running
/// up the picture as GL's targets do: v is GL's t. The hologram's screen
/// rectangles are handed over in the same terms (see `h4_holograms.rs`).
const SCREEN_VERTEX: &str = include_str!("shaders/screen.vert");

/// [`SCREEN_VERTEX`], for the light passes.
pub(in crate::app::model_preview) fn h4_screen_vertex() -> &'static str {
    SCREEN_VERTEX
}

/// One of `rasterizer_globals`' explicit shaders that is a `material`, baked
/// as any material is, its one pass (`screen`) over the picture.
fn screen_material(
    reader: &TagReader,
    path: &str,
    caches: &mut ResolveCaches,
) -> Result<H4ScreenMaterial, String> {
    let tag = reader
        .load(path, "material", *b"mat ")
        .map_err(|error| error.to_string())?;
    let material = Material::from_tag(&tag);
    // Taken out of the cache while it is borrowed alongside the caches, and
    // put back either way, a failure too, so the next material that names
    // it neither reads nor parses it again.
    let shader = match caches.h4.shaders.remove(&material.shader) {
        Some(known) => known,
        None => read_shader(reader, &material.shader).map_err(Arc::<str>::from),
    };
    let shader = match shader {
        Ok(shader) => shader,
        Err(error) => {
            caches
                .h4
                .shaders
                .insert(material.shader.clone(), Err(Arc::clone(&error)));
            return Err(error.to_string());
        }
    };
    // Its textures by the wgpu reflection (GL removal P4).
    let reflected = shader.program.kept("screen pixel|wgpu reflection", |program| {
        crate::app::model_preview::h4::materials::shaders::reflect_pass(program, "", "screen", Stage::Pixel)
    });
    let baked = bake_material(reader, &material, &shader.shader, caches);
    caches
        .h4
        .shaders
        .insert(material.shader.clone(), Ok(shader));
    let reflected = reflected?;
    let pass = Arc::new(Gen3Pass {
        fullscreen: true,
        vertex: String::new(),
        pixel: String::new(),
        uniforms: reflected.uniforms,
        textures: reflected.textures,
    });
    let mut textures: Vec<Gen3Texture> = Vec::new();
    for texture in &baked.textures {
        if let Some((texture, _)) =
            baked_texture(reader, texture, &pass.textures, &textures, Frames::None)
        {
            textures.push(texture);
        }
    }
    // `set_explicit_shaders` (X360 0x82AA4FC8) submits for every phase.
    let submit = H4Submit::new(baked, 0, 0, None);
    let mut values = submit.baked_values();
    crate::app::model_preview::gen3::shaders::insert_lod_biases(&mut values, &textures);
    Ok(H4ScreenMaterial {
        values,
        submit,
        textures,
    })
}

/// `rasterizer_globals`' explicit shaders 22 ("postprocess hologram") and 24
/// ("hologram composite"), whose pixel shaders are `material`s, read once.
fn hologram_post(
    reader: &TagReader,
    caches: &mut ResolveCaches,
) -> Result<Arc<H4HologramPost>, Arc<str>> {
    const POSTPROCESS_HOLOGRAM: usize = 22;
    const HOLOGRAM_COMPOSITE: usize = 24;
    if let Some(known) = &caches.h4.hologram_post {
        return known.clone();
    }
    let post = (|| {
        let globals = reader
            .load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg")
            .map_err(|error| format!("rasterizer_globals: {error}"))?;
        let explicit = elements(globals.root(), "explicit shaders");
        let path = |index: usize| {
            explicit
                .get(index)
                .and_then(|shader| shader.read_tag_ref_path("explicit pixel shader"))
                .filter(|path| !path.is_empty())
                .ok_or_else(|| format!("rasterizer_globals names no explicit shader {index}"))
        };
        let (combine, composite) = (path(POSTPROCESS_HOLOGRAM)?, path(HOLOGRAM_COMPOSITE)?);
        Ok::<_, String>(Arc::new(H4HologramPost {
            combine: screen_material(reader, &combine, caches)
                .map_err(|error| format!("{combine}: {error}"))?,
            composite: screen_material(reader, &composite, caches)
                .map_err(|error| format!("{composite}: {error}"))?,
        }))
    })()
    .map_err(Arc::<str>::from);
    caches.h4.hologram_post = Some(post.clone());
    post
}

/// Each of a bitmap's `count` images, in its own slot: an image that does
/// not read is stood in for by `first`, so the images after it keep their
/// places for the frame index (and a texture array its layers).
pub(super) fn bitmap_frames(
    reader: &TagReader,
    path: &str,
    count: usize,
    kind: SamplerKind,
    first: &Arc<Image>,
) -> Vec<Arc<Image>> {
    (0..count)
        .map(|at| {
            i16::try_from(at)
                .ok()
                .and_then(|at| read_gen3_bitmap(reader, path, at, kind))
                .map_or_else(|| Arc::clone(first), |(image, ..)| image)
        })
        .collect()
}

/// The pass's sampler for a parameter. Parameter names are string ids, which
/// hold lowercase; the source spells the sampler as it likes
/// (`control_map_SpGlRf`) and GLSL names are exact, so the pass's spelling
/// is the one to bind.
pub(super) fn texture_uniform<'a>(
    wanted: &'a [(String, TextureKind)],
    parameter: &str,
) -> Option<(&'a str, &'a TextureKind)> {
    let lowercase = format!("{parameter}Texture");
    wanted
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(&lowercase))
        .map(|(name, kind)| (name.as_str(), kind))
}

/// The shape a sampler of `kind` reads its bitmap in: a cube or volume as
/// one, everything else as a 2D image.
pub(super) fn sampler_kind(kind: TextureKind) -> SamplerKind {
    match kind {
        TextureKind::Cube => SamplerKind::Cube,
        TextureKind::Volume => SamplerKind::Volume,
        _ => SamplerKind::Texture2D,
    }
}

/// What a baked texture's sampler holds besides its first image.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Frames {
    /// The first image alone.
    None,
    /// Every image as a texture array's layers, where the pass samples an
    /// array (an effect material's).
    Array,
    /// Every image, where the texture's frame-index function picks one per
    /// draw.
    Indexed,
}

/// `texture` read for the pass sampler it names in `wanted`, with its
/// sampler and the images `frames` asks for, and the bitmap's image count
/// where those were read (0 otherwise). None where no sampler wants it, a
/// texture in `known` already took that sampler, or its bitmap does not
/// read.
pub(super) fn baked_texture(
    reader: &TagReader,
    texture: &BakedTexture,
    wanted: &[(String, TextureKind)],
    known: &[Gen3Texture],
    frames: Frames,
) -> Option<(Gen3Texture, usize)> {
    let (uniform, kind) = texture_uniform(wanted, &texture.parameter)?;
    if known.iter().any(|known| known.uniform == uniform) {
        return None;
    }
    let (image, texels, mips) =
        read_gen3_bitmap(reader, &texture.bitmap, 0, sampler_kind(*kind))?;
    let image_count = || {
        let tag = reader.load(&texture.bitmap, "bitmap", *b"bitm").ok();
        tag.as_ref()
            .map_or(0, |tag| elements(tag.root(), "bitmaps*").len())
    };
    let (frames, count) = match frames {
        // A texture array holds the bitmap's images as its layers.
        Frames::Array if *kind == TextureKind::FlatArray => {
            let count = image_count().max(1);
            let layers =
                bitmap_frames(reader, &texture.bitmap, count, SamplerKind::Texture2D, &image);
            (layers, count)
        }
        Frames::Indexed if texture.frame_index_function.is_some() => {
            let count = image_count();
            let images = bitmap_frames(reader, &texture.bitmap, count, sampler_kind(*kind), &image);
            (images, count)
        }
        _ => (Vec::new(), 0),
    };
    Some((
        Gen3Texture {
            uniform: uniform.to_owned(),
            image,
            texels,
            mips,
            sampler: Some(h4_sampler(texture)),
            frames,
            // `MipLODBias = 2 − 0.25 × mode` (`h4_sampler`'s notes).
            lod_bias: blam_sim::bitmaps::bitmap_images::LodBias { mode: texture.mip_bias_mode & 0xF, by_height: false },
        },
        count,
    ))
}

/// `material` baked over its `shader`, each bitmap's kind looked up once.
pub(super) fn bake_material(
    reader: &TagReader,
    material: &Material,
    shader: &MaterialShader,
    caches: &mut ResolveCaches,
) -> BakedMaterial {
    let lookup = |path: &str| bitmap_kind(reader, path, caches);
    // The lookup needs the caches mutably; the bake only reads.
    let lookup = std::cell::RefCell::new(lookup);
    bake(material, shader, &|path: &str| (lookup.borrow_mut())(path))
}

/// The baked material's `color_map`, which the plain shaded preview shows.
fn color_map(
    reader: &TagReader,
    baked: &BakedMaterial,
    caches: &mut ResolveCaches,
) -> Option<TextureImage> {
    let color = baked
        .textures
        .iter()
        .find(|texture| texture.parameter == "color_map")?;
    let binding = SlotBitmap {
        path: color.bitmap.clone(),
        image_index: 0,
        repeat_x: true,
        repeat_y: true,
        scale: baked
            .texture_constants
            .get(usize::from(color.sampler))
            .map_or([1.0, 1.0], |xform| [xform[0], xform[1]]),
    };
    cached_bitmap(reader, &binding, caches)
}

pub(in crate::app::model_preview) fn resolve_h4_material(
    reader: &TagReader,
    tag: &TagFile,
    caches: &mut ResolveCaches,
) -> MaterialTextures {
    let material = Material::from_tag(tag);
    if material.shader.is_empty() {
        return MaterialTextures::failed("the material names no material shader");
    }
    // Without Game Shaders only the colour map draws: no effect to parse and
    // no pass to translate (see `TagReader::game_shaders`).
    if !reader.game_shaders() {
        let shader = match reader.load(&material.shader, "material_shader", *b"mats") {
            Ok(tag) => MaterialShader::from_tag(&tag),
            Err(error) => {
                return MaterialTextures::failed(format!(
                    "Halo 4 material shader not read: {error}"
                ));
            }
        };
        let baked = bake_material(reader, &material, &shader, caches);
        let mut textures = MaterialTextures::default();
        textures.set(TextureSlot::Base, color_map(reader, &baked, caches));
        return textures;
    }
    let shader = match caches.h4.shaders.remove(&material.shader) {
        Some(known) => known,
        None => read_shader(reader, &material.shader).map_err(Arc::<str>::from),
    };
    let mut shader = match shader {
        Ok(shader) => shader,
        Err(error) => {
            caches
                .h4
                .shaders
                .insert(material.shader.clone(), Err(Arc::clone(&error)));
            return MaterialTextures::failed(format!("Halo 4 material shader not read: {error}"));
        }
    };
    let baked = bake_material(reader, &material, &shader.shader, caches);
    let blend = h4_blend(baked.alpha_blend_mode);
    // A decal shader's one technique (`techniques_decals.fxh`) writes the
    // albedo target, ahead of the lights unless the material puts it after
    // (`materialFlags` bit 1, `decal post lighting`).
    let decal = shader.shader.flags & shader_flags::IS_DECAL != 0;
    let hologram = shader.shader.flags & shader_flags::IS_HOLOGRAM != 0;
    let blended_hologram = shader.shader.flags & shader_flags::IS_BLENDED_HOLOGRAM != 0;
    // Outside a cinematic `GetHologramTransparentMode` (X360 0x83B2E7B8)
    // returns `g_disableHologramOrderIndependentTransparency`, which is 1, so
    // `handle_object_part` (0x83B2EB80) draws every hologram not on layer 3
    // in pass 0 (opaque, depth written, back faces culled, blended ones
    // clipped at 1, through pass 16's entry, `single_pass_single_probe`), and
    // draws the blended ones whose own blend is not opaque again in pass 2
    // (`RenderHolograms`, 0x829B63C8, "hologram_blended"). The scene blend is
    // forced opaque here because passes 0, 2 and 3 set their own states; the
    // baked mode stays on the submit for passes 2 and 3.
    let blend = if hologram || blended_hologram {
        Gen3Blend::Opaque
    } else {
        blend
    };
    let opaque = blend == Gen3Blend::Opaque;
    let single_pass = |shader: &mut H4Shader| {
        shader
            .pass("single_pass_single_probe")
            .map(|pass| (pass, ENTRY_SINGLE_PASS_SINGLE_PROBE))
    };
    let (albedo, lit) = if hologram || blended_hologram {
        (None, single_pass(&mut shader))
    } else if decal {
        (
            None,
            shader.pass("_default").map(|pass| (pass, ENTRY_DEFAULT)),
        )
    } else if opaque
        && let (Some(albedo), Some(lit)) = (shader.pass("albedo"), shader.pass("static_probe"))
    {
        (Some(albedo), Some((lit, ENTRY_STATIC_PROBE)))
    } else if opaque {
        // `opaque_alpha_blend` counts as transparent too (`GetIsTransparent`,
        // X360 0x82A9EAB0), and its blend state is off: a shader with no
        // deferred techniques (Cortana's hair compiles only `single_pass_*`)
        // shows through that pass, drawn as opaque.
        (None, single_pass(&mut shader))
    } else {
        (
            None,
            single_pass(&mut shader)
                .or_else(|| shader.pass("albedo").map(|pass| (pass, ENTRY_ALBEDO))),
        )
    };
    // `opaque_alpha_blend` also draws in the transparent pass, through a
    // single-pass entry under `alpha_blend` (`material_submit_volatile_per_shader`,
    // X360 0x83B08008), for the edges its opaque pass clipped away.
    let fringe = (baked.alpha_blend_mode == blam_tags::material::MaterialAlphaBlendMode::OpaqueAlphaBlend
        && albedo.is_some()
        && !hologram
        && !blended_hologram)
        .then(|| shader.pass("single_pass_single_probe"))
        .flatten();
    let mut textures = MaterialTextures::default();
    let result = match lit {
        Some((lit, lit_entry)) => {
            // `handle_object_part` clips a blended hologram below full alpha.
            let clip = if blended_hologram {
                Some(HologramKind::Blended)
            } else {
                hologram.then_some(HologramKind::Plain)
            };
            // A hologram whose screen materials do not read draws in the
            // ordinary scene, opaque; the panel says why.
            let post = match clip.map(|_| hologram_post(reader, caches)) {
                Some(Ok(post)) => Some(post),
                Some(Err(error)) => {
                    textures.error =
                        Some(format!("hologram screen materials not read: {error}"));
                    None
                }
                None => None,
            };
            let submit =
                H4Submit::new(baked.clone(), ENTRY_ALBEDO, lit_entry, clip).with_post(post);
            let values = submit.baked_values();
            let mut h3 = Gen3Material {
                dialect: Gen3MaterialDialect::Halo4(Arc::new(submit)),
                albedo: albedo.filter(|_| opaque),
                lit: Arc::clone(&lit),
                fringe,
                screen_maps: Vec::new(),
                decal,
                decal_modulates_specular: false,
                after_lighting: decal && has_flag(tag.root(), "flags", "decal post lighting"),
                sort_layer: baked.sort_layer,
                prt: [None, None, None],
                camo: shader.pass("active_camo"),
                shadow_generate: shader.pass("shadow_generate").filter(|_| opaque),
                dynamic_light: None,
                blend,
                values,
                textures: Vec::new(),
                change_colors: Vec::new(),
                animations: Vec::new(),
                shield: None,
                decorator: false,
            };
            let mut submit_frames = Vec::new();
            let passes = [h3.albedo.as_ref(), Some(&lit), h3.fringe.as_ref()];
            let wanted: Vec<(String, TextureKind)> = passes
                .into_iter()
                .flatten()
                .flat_map(|pass| pass.textures.iter().cloned())
                .collect();
            for texture in &baked.textures {
                let Some((read, count)) =
                    baked_texture(reader, texture, &wanted, &h3.textures, Frames::Indexed)
                else {
                    continue;
                };
                // A frame-index function picks among the bitmap's images per draw.
                if let Some(function) = texture.frame_index_function
                    && count > 1
                {
                    submit_frames.push((read.uniform.clone(), function, count));
                }
                h3.textures.push(read);
            }
            // The textures' sampler LOD bias, for every pass's writer.
            crate::app::model_preview::gen3::shaders::insert_lod_biases(&mut h3.values, &h3.textures);
            // `c_render_active_camo` binds `globals`' distortion texture at s13.
            let camo_texture = caches
                .h4
                .camo_texture
                .get_or_try(|| {
                    crate::app::model_preview::h4::camo::H4Camo::read(reader)
                        .and_then(|camo| camo.texture)
                })
                .cloned();
            let camo_uniform = h3.camo.as_ref().and_then(|pass| {
                pass.textures
                    .iter()
                    .find(|(name, _)| name == "distortionTexture_texture")
                    .map(|(name, _)| name.clone())
            });
            if let (Some(path), Some(uniform)) = (camo_texture, camo_uniform)
                && let Some((image, texels, mips)) =
                    read_gen3_bitmap(reader, &path, 0, SamplerKind::Texture2D)
            {
                // Address 0 (wrap), filter 2 (bilinear).
                let sampler = Sampler {
                    address: [BitmapAddressMode::Wrap; 2],
                    filter: BitmapFilterMode::Bilinear,
                    mips: [None; 2],
                };
                h3.textures.push(Gen3Texture::sampled(uniform, image, texels, mips, Some(sampler)));
            }
            // Still this material's alone, so the submit takes them in place.
            if let Some(submit) = h3.h4_mut() {
                for (uniform, function, count) in submit_frames {
                    submit.add_frames(uniform, function, count);
                }
            }
            Ok(h3)
        }
        None => Err("no object pass compiled".to_owned()),
    };
    // The plain shaded preview still shows the colour map.
    textures.set(TextureSlot::Base, color_map(reader, &baked, caches));
    match result {
        Ok(h3) => textures.gen3 = Some(Arc::new(h3)),
        Err(error) => textures.error = Some(format!("Halo 4 material not drawn: {error}")),
    }
    caches.h4.shaders.insert(material.shader, Ok(shader));
    textures
}

/// A water material for the wgpu water draw (`next::games::halo4::water`).
/// Water's techniques go unnamed, one pass `water` each, whose vertex stage
/// reads its triangles from a structured buffer, so [`resolve_h4_material`]
/// finds no pass to draw and leaves water out. This bakes it as that resolve
/// does: values, the textures the samplers in `wanted` name, and per-draw
/// functions on entry 2's phases (`render_water`'s refractive entry, M
/// `0x1408A0010`). `lit` names `wanted` alone and has no sources: nothing
/// draws it.
pub(in crate::app::model_preview) fn resolve_h4_water_material(
    reader: &TagReader,
    tag: &TagFile,
    caches: &mut ResolveCaches,
    wanted: Vec<(String, TextureKind)>,
) -> Result<Gen3Material, String> {
    const ENTRY_WATER: usize = 2;
    let material = Material::from_tag(tag);
    if material.shader.is_empty() {
        return Err("the material names no material shader".to_owned());
    }
    let shader = match caches.h4.shaders.remove(&material.shader) {
        Some(known) => known,
        None => read_shader(reader, &material.shader).map_err(Arc::<str>::from),
    };
    let baked = match &shader {
        Ok(shader) => Ok(bake_material(reader, &material, &shader.shader, caches)),
        Err(error) => Err(format!("Halo 4 material shader not read: {error}")),
    };
    caches.h4.shaders.insert(material.shader.clone(), shader);
    let baked = baked?;
    let mut submit = H4Submit::new(baked.clone(), ENTRY_WATER, ENTRY_WATER, None);
    let values = submit.baked_values();
    let mut textures: Vec<Gen3Texture> = Vec::new();
    for texture in &baked.textures {
        let Some((read, count)) = baked_texture(reader, texture, &wanted, &textures, Frames::Indexed) else {
            continue;
        };
        if let Some(function) = texture.frame_index_function
            && count > 1
        {
            submit.add_frames(read.uniform.clone(), function, count);
        }
        textures.push(read);
    }
    let mut values = values;
    crate::app::model_preview::gen3::shaders::insert_lod_biases(&mut values, &textures);
    let lit = Arc::new(Gen3Pass { fullscreen: false, vertex: String::new(), pixel: String::new(), uniforms: Vec::new(), textures: wanted });
    Ok(Gen3Material {
        dialect: Gen3MaterialDialect::Halo4(Arc::new(submit)),
        albedo: None,
        lit,
        fringe: None,
        screen_maps: Vec::new(),
        decal: false,
        decal_modulates_specular: false,
        after_lighting: false,
        sort_layer: baked.sort_layer,
        prt: [None, None, None],
        camo: None,
        shadow_generate: None,
        dynamic_light: None,
        blend: h4_blend(baked.alpha_blend_mode),
        values,
        textures,
        change_colors: Vec::new(),
        animations: Vec::new(),
        shield: None,
        decorator: false,
    })
}
