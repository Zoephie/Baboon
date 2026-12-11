//! Halo 2's shaders resolved over their templates' defaults to the passes and
//! textures the preview draws.

use super::decorator_stage::{DecoratorSlot, decorator_vertex_source, is_decorator_vertex_shader};
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use crate::app::model_preview::common::fields::has_flag;
use crate::app::model_preview::dx9::passes::{Dx9DrawPass, Dx9Layer, animation_function};
use crate::app::model_preview::materials::{
    DetailComposition, DetailFunction, MaterialTextures, ResolveCaches, SLOT_PARAMETERS,
    SlotBitmap, cached_bitmap, decode_image,
};
use blam_tags::{TagFile, TagStruct};
use crate::app::{model_preview::load::TagReader, tag_path};
use crate::app::model_preview::h2::shader::{
    H2Map, h2_pass_needs_frame_texture, prepare_draw_pass_stored, resolve_h2_layer_passes,
};
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::materials::TextureImage;
use crate::core::shader_translate::SamplerKind;
use super::template::Dx9ParameterValue;
use std::collections::HashMap;
use std::sync::Arc;

/// One Halo 2 template parameter's defaults: what a shader that does not
/// override the parameter draws with.
struct H2TemplateParameter {
    /// Empty when the template names none (`lightmap_alphatest_map` in most).
    default_bitmap: String,
    /// The tiling a shader inherits; 16 for `detail_map`, as in Halo 3's
    /// option defaults. 0 is how many templates spell "untiled".
    bitmap_scale: f32,
}

/// What a resolve keeps of Halo 2's across a model's materials.
#[derive(Default)]
pub(in crate::app::model_preview) struct H2ResolveCaches {
    /// Shader templates' parameter defaults, by template path. 1,637 shaders
    /// share a few dozen templates; `tex_bump` alone serves 296.
    pub(in crate::app::model_preview) templates: HashMap<String, Option<Arc<H2TemplateDefaults>>>,
    /// The kit's `global shader`, read at most once; see
    /// [`prepare_h2_camo_passes`].
    pub(in crate::app::model_preview) camo_shader: crate::app::model_preview::common::lazy::Tried<Arc<TagFile>>,
    /// Decorator vertex stages, translated, by vertex shader and slot.
    pub(in crate::app::model_preview) decorator_stages: HashMap<(String, DecoratorSlot), Result<Arc<str>, String>>,
    /// Pass maps' stored levels ([`h2_stored_mips`]), by path and shape.
    pub(in crate::app::model_preview) stored_mips: HashMap<(String, SamplerKind), Option<Arc<[Image]>>>,
}

/// A Halo 2 `shader_template`'s parameters by name, plus whether it alpha
/// tests.
pub(in crate::app::model_preview) struct H2TemplateDefaults {
    parameters: HashMap<String, H2TemplateParameter>,
    alpha_tested: bool,
}

/// Halo 2's `shader` names its bitmaps in a `parameters` block, by the same
/// names Halo 3's render methods use (`base_map` 1,161 of the 1,637 shaders
/// halo2_mcc render_models use, `bump_map` 917, `detail_map` 528). What a
/// shader leaves out, its template's `categories[]/parameters[]` defaults:
/// `gray_50_percent` for `base_map`, `default_detail` at scale 16 for
/// `detail_map`, as the game does.
pub(in crate::app::model_preview) fn resolve_h2_shader(
    reader: &TagReader,
    shader: &TagFile,
    caches: &mut ResolveCaches,
    // A decorator's: which classification of its vertex shader draws it.
    decorator: Option<DecoratorSlot>,
) -> MaterialTextures {
    let root = shader.root();
    let template = root
        .read_tag_ref_path("template")
        .filter(|path| !path.is_empty())
        .and_then(|path| cached_h2_template(reader, &path, &mut caches.h2.templates));
    let parameters = h2_shader_parameters(root);

    let mut textures = MaterialTextures {
        // Halo 2 combines on the stored values, as every pre-sRGB engine did.
        detail: DetailComposition {
            function: DetailFunction::BiasedMultiply,
            ..Default::default()
        },
        ..Default::default()
    };
    for (slot, name) in SLOT_PARAMETERS {
        let authored = parameters.get(name);
        let defaults = template
            .as_ref()
            .and_then(|template| template.parameters.get(name));
        let path = authored
            .and_then(|parameter| parameter.read_tag_ref_path("bitmap"))
            .filter(|path| !path.is_empty())
            .or_else(|| defaults.map(|defaults| defaults.default_bitmap.clone()))
            .filter(|path| !path.is_empty());
        let Some(path) = path else {
            continue;
        };
        let scale = h2_bitmap_scale(authored, defaults);
        let binding = SlotBitmap {
            path,
            image_index: 0,
            // Halo 2 shaders carry no address mode; its samplers wrap.
            repeat_x: true,
            repeat_y: true,
            scale,
        };
        textures.set(slot, cached_bitmap(reader, &binding, caches));
    }
    // Inferred from the templates rather than read from their passes: the
    // `*alpha_test*` templates that declare no `alpha_test_map`
    // (`tex_alpha_test`, `tex_bump_alpha_test_single_pass`, ...) can only be
    // cutting out on the base map's alpha.
    if template
        .as_ref()
        .is_some_and(|template| template.alpha_tested)
    {
        textures.alpha_test_from_base();
    }
    // Without the template, what the shader authors still resolves; what is
    // lost is the defaults, the same as a render method without its definition.
    textures.used_shader_parameters_only = template.is_none();
    // The game skips the specular pass for a shader with no specular type.
    let has_specular = !root
        .field("specular type")
        .is_some_and(|field| field.enum_is("none"));
    for layer in Dx9Layer::ALL {
        if (layer == Dx9Layer::LightSpecular && !has_specular) || layer.tag_name().is_empty() {
            continue;
        }
        let has_texaccum = [Dx9Layer::Texaccum, Dx9Layer::LightAlbedo]
            .iter()
            .any(|layer| !textures.dx9_layers[*layer as usize].is_empty());
        let source = H2ShaderSource {
            shader,
            parameters: &parameters,
            template: template.as_deref(),
        };
        let request = H2LayerRequest {
            layer,
            has_texaccum,
            camo_bump: None,
            decorator,
        };
        let prepared = prepare_h2_passes(reader, source, caches, request);
        textures.dx9_layers[layer as usize] = keep_passes(&mut textures, layer, prepared);
    }
    if !has_flag(root, "flags", "no active camo") {
        const BUMP: &str = "active_camo_bump_map";
        let bump = parameters
            .get(BUMP)
            .and_then(|parameter| parameter.read_tag_ref_path("bitmap"))
            .filter(|path| !path.is_empty())
            .or_else(|| {
                let defaults = template.as_ref()?.parameters.get(BUMP)?;
                Some(defaults.default_bitmap.clone()).filter(|path| !path.is_empty())
            });
        let prepared = prepare_h2_camo_passes(reader, bump, caches);
        textures.dx9_layers[Dx9Layer::ActiveCamo as usize] =
            keep_passes(&mut textures, Dx9Layer::ActiveCamo, prepared);
    }
    // Passes draw it with Game Shaders on, transparent ones too: an emblem's
    // overlay does, and is only off for want of a player. Without them, and
    // with no slots, it is bare.
    if textures.slots.iter().all(Option::is_none) {
        let template = root.read_tag_ref_path("template").unwrap_or_default();
        let leaf = tag_path::name(&template);
        let reason = format!("its template ({leaf}) uses none of the maps this preview draws");
        if textures.dx9_layers.iter().all(Vec::is_empty) {
            textures.error = Some(reason);
        } else {
            textures.bare_without_passes = Some(format!("{reason} without Game Shaders"));
        }
    }
    textures
}

/// A layer's prepared passes, or none when preparing them failed, with the
/// first failure kept on the material so the panel can say why a layer is
/// missing (a console line is invisible in a Windows release build).
fn keep_passes(
    textures: &mut MaterialTextures,
    layer: Dx9Layer,
    prepared: Result<Vec<Dx9DrawPass>, String>,
) -> Vec<Dx9DrawPass> {
    prepared.unwrap_or_else(|error| {
        textures
            .passes_dropped
            .get_or_insert_with(|| format!("its {} passes were left out: {error}", layer.tag_name()));
        Vec::new()
    })
}

/// A shader's `parameters` block by name, the first of a name winning.
fn h2_shader_parameters<'a>(root: TagStruct<'a>) -> HashMap<String, TagStruct<'a>> {
    let mut parameters = HashMap::new();
    if let Some(block) = root.field("parameters").and_then(|field| field.as_block()) {
        for parameter in block.iter() {
            if let Some(name) = parameter.read_string_id("name") {
                parameters.entry(name).or_insert(parameter);
            }
        }
    }
    parameters
}

/// The passes a shader draws active camo with. The game swaps every shader
/// but those flagged `no active camo` for one global on this layer (see
/// `rasterizer_visible_section_build_rendered_geometry`): `globals.globals`'
/// `global shader`, which reads the bump of the shader it replaced.
fn prepare_h2_camo_passes(
    reader: &TagReader,
    bump: Option<String>,
    caches: &mut ResolveCaches,
) -> Result<Vec<Dx9DrawPass>, String> {
    let shader = caches
        .h2
        .camo_shader
        .get_or_try(|| {
            let globals = reader.load("globals\\globals", "globals", *b"matg").ok()?;
            let root = globals.root();
            let path = root
                .descend("rasterizer data[0]")?
                .read_tag_ref_path("global shader")?;
            reader.load(&path, "shader", *b"shad").ok()
        })
        .cloned();
    // A kit without the global camo shader draws no camo passes, which is
    // the slots' camo and not a failure of this material's.
    let Some(shader) = shader else {
        return Ok(Vec::new());
    };
    let root = shader.root();
    let template = root
        .read_tag_ref_path("template")
        .filter(|path| !path.is_empty())
        .and_then(|path| cached_h2_template(reader, &path, &mut caches.h2.templates));
    let parameters = h2_shader_parameters(root);
    let source = H2ShaderSource {
        shader: &shader,
        parameters: &parameters,
        template: template.as_deref(),
    };
    let request = H2LayerRequest {
        layer: Dx9Layer::ActiveCamo,
        has_texaccum: false,
        camo_bump: bump,
        decorator: None,
    };
    prepare_h2_passes(reader, source, caches, request)
}

/// A parameter's tiling: what the shader authors over the template's default.
fn h2_bitmap_scale(
    authored: Option<&TagStruct<'_>>,
    defaults: Option<&H2TemplateParameter>,
) -> [f32; 2] {
    let positive = |scale: f32| (scale.is_finite() && scale > 0.0).then_some(scale);
    let inherited = defaults
        .and_then(|defaults| positive(defaults.bitmap_scale))
        .unwrap_or(1.0);
    authored
        .and_then(|parameter| h2_scale_animation(parameter))
        .map(|[x, y]| {
            [
                x.and_then(positive).unwrap_or(inherited),
                y.and_then(positive).unwrap_or(inherited),
            ]
        })
        .unwrap_or([inherited, inherited])
}

/// The shader a material's passes are prepared from: its tag, its
/// `parameters` by name, and its template's defaults when it has one.
#[derive(Clone, Copy)]
struct H2ShaderSource<'a, 'tag> {
    shader: &'a TagFile,
    parameters: &'a HashMap<String, TagStruct<'tag>>,
    template: Option<&'a H2TemplateDefaults>,
}

/// Which of a shader's layers [`prepare_h2_passes`] prepares, and for what.
struct H2LayerRequest {
    layer: Dx9Layer,
    /// Whether this material's own texaccum or light albedo pass fills the
    /// texaccum target, so a pass that samples it can draw.
    has_texaccum: bool,
    /// Active camo's: the bump map that takes the place of `bump_map`.
    camo_bump: Option<String>,
    /// A decorator's: which classification of its vertex shader draws it.
    decorator: Option<DecoratorSlot>,
}

/// A shader's passes on the request's layer, ready to draw. A pass that cannot be
/// prepared drops them all, and the material keeps its slot drawing rather
/// than losing a layer: the error says why, for the panel. None outside a
/// loose kit, whose `.psh` files this needs, and none where a pass needs a
/// frame texture this preview does not draw: both are what the preview
/// does, not failures.
fn prepare_h2_passes(
    reader: &TagReader,
    source: H2ShaderSource<'_, '_>,
    caches: &mut ResolveCaches,
    request: H2LayerRequest,
) -> Result<Vec<Dx9DrawPass>, String> {
    let H2ShaderSource {
        shader,
        parameters,
        template,
    } = source;
    let H2LayerRequest {
        layer,
        has_texaccum,
        camo_bump,
        decorator,
    } = request;
    let Some(root) = reader.source.loose_root() else {
        return Ok(Vec::new());
    };
    let load =
        |path: &str, extension: &str, group: &[u8; 4]| reader.load(path, extension, *group).ok();
    // A decorator's lightmap pass (`lightmap\\decorator`) has one
    // implementation, which the decorator renderer draws, where an object's
    // takes the second or third.
    let implementation = match (decorator, layer) {
        (Some(_), Dx9Layer::Lightmap | Dx9Layer::ObjectLightmap) => 0,
        _ => layer.implementation(),
    };
    let mut passes = resolve_h2_layer_passes(shader, load, layer.tag_name(), implementation)?;
    if let Some(path) = camo_bump {
        for pass in &mut passes {
            pass.parameters.retain(|(name, _)| name != "bump_map");
            pass.parameters.push((
                "bump_map".to_owned(),
                Dx9ParameterValue::Bitmap(path.clone()),
            ));
        }
    }
    let mut cases = HashMap::from(["specular", "lightmap"].map(|name| {
        let value = shader
            .root()
            .read_int_any(&format!("{name} type"))
            .unwrap_or(0) as i32;
        (format!("{name}_type"), value)
    }));
    // A default light's definition has specular on; see `rasterizer_get_switch_extern`.
    cases.insert("light_definition_specular_enabled".to_owned(), 1);
    cases.insert(
        "light_diffuse_contrast".to_owned(),
        layer.diffuse_contrast(),
    );
    let directory = root.join("rasterizer").join("pixel_shaders_dx9");
    let specular_brightness = shader
        .root()
        .read_real("lightmap specular brightness")
        .unwrap_or(1.0);
    let mut prepared = Vec::with_capacity(passes.len());
    for pass in &passes {
        // The texaccum target and friends need a frame this preview does not
        // render, so such a material keeps the slots.
        if layer != Dx9Layer::Transparent && h2_pass_needs_frame_texture(pass, has_texaccum) {
            return Ok(Vec::new());
        }
        let file = directory.join(pass.pixel_shader_file());
        let bytes = std::fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        let psh = String::from_utf8_lossy(&bytes);
        // A decorator draws through its class's classification of its vertex
        // shader, translated from the tag.
        let vertex = match decorator.filter(|_| is_decorator_vertex_shader(&pass.vertex_shader)) {
            Some(slot) => {
                let key = (pass.vertex_shader.to_ascii_lowercase(), slot);
                let source = caches
                    .h2
                    .decorator_stages
                    .entry(key)
                    .or_insert_with(|| decorator_vertex_source(reader, &pass.vertex_shader, slot))
                    .clone();
                Some((Dx9VertexStage::Decorator(slot), source?))
            }
            None => None,
        };
        let drawn = prepare_draw_pass_stored(
            pass,
            &psh,
            cases.clone(),
            specular_brightness,
            |path, kind| cached_h2_map(reader, caches, path, kind),
            |name| {
                h2_bitmap_scale(
                    parameters.get(name),
                    template.and_then(|template| template.parameters.get(name)),
                )
            },
            vertex,
        );
        prepared.push(drawn.map_err(|error| format!("{}: {error}", pass.path))?);
    }
    Ok(prepared)
}

/// A Halo 2 parameter's own tiling, per axis, from its animation properties:
/// each function's value at rest. `bitmap scale uniform` sets both axes; the
/// `x`/`y` pair (all `brute_head`'s detail map carries) sets one each. An axis
/// nothing authors is `None`, left to the template's default.
fn h2_scale_animation(parameter: &TagStruct<'_>) -> Option<[Option<f32>; 2]> {
    let block = parameter.field("animation properties")?.as_block()?;
    let value_of = |kind: &str| {
        (0..block.len())
            .filter_map(|index| block.element(index))
            .find(|property| property.read_enum_option("type").as_deref() == Some(kind))
            .and_then(|property| Some(animation_function(&property)?.evaluate(0.0, 0.0)))
            .filter(|value| value.is_finite())
    };
    let uniform = value_of("bitmap scale uniform");
    let axes = [
        value_of("bitmap scale x").or(uniform),
        value_of("bitmap scale y").or(uniform),
    ];
    axes.iter().any(Option::is_some).then_some(axes)
}

fn cached_h2_template(
    reader: &TagReader,
    path: &str,
    cache: &mut HashMap<String, Option<Arc<H2TemplateDefaults>>>,
) -> Option<Arc<H2TemplateDefaults>> {
    if let Some(cached) = cache.get(path) {
        return cached.clone();
    }
    let loaded = reader
        .load(path, "shader_template", *b"stem")
        .ok()
        .map(|template| {
            let mut parameters = HashMap::new();
            if let Some(categories) = template
                .root()
                .field("categories")
                .and_then(|f| f.as_block())
            {
                for category in categories.iter() {
                    let Some(block) = category.field("parameters").and_then(|f| f.as_block())
                    else {
                        continue;
                    };
                    for parameter in block.iter() {
                        let Some(name) = parameter.read_string_id("name") else {
                            continue;
                        };
                        parameters.entry(name).or_insert(H2TemplateParameter {
                            default_bitmap: parameter
                                .read_tag_ref_path("default bitmap")
                                .unwrap_or_default(),
                            bitmap_scale: parameter.read_real("bitmap scale").unwrap_or(0.0),
                        });
                    }
                }
            }
            let leaf = tag_path::name(path);
            Arc::new(H2TemplateDefaults {
                parameters,
                alpha_tested: leaf.contains("alpha_test"),
            })
        });
    cache.insert(path.to_owned(), loaded.clone());
    loaded
}

#[cfg(test)]
mod keep_passes_tests {
    use super::*;

    /// A layer that failed to prepare draws nothing, and the material keeps
    /// the first reason for the panel instead of losing it to the console.
    #[test]
    fn a_layer_that_fails_to_prepare_leaves_its_reason_on_the_material() {
        let mut textures = MaterialTextures::default();
        let kept = keep_passes(&mut textures, Dx9Layer::Transparent, Ok(Vec::new()));
        assert!(kept.is_empty());
        assert_eq!(textures.passes_dropped, None, "no passes is not a failure");
        let kept = keep_passes(
            &mut textures,
            Dx9Layer::Transparent,
            Err("pixel_shaders_dx9\\a.psh: not found".to_owned()),
        );
        assert!(kept.is_empty());
        let first = textures.passes_dropped.clone().expect("the reason is kept");
        assert!(first.contains("a.psh: not found"), "{first}");
        assert!(first.contains(Dx9Layer::Transparent.tag_name()), "{first}");
        keep_passes(&mut textures, Dx9Layer::Lightmap, Err("later".to_owned()));
        assert_eq!(textures.passes_dropped, Some(first), "the first reason stands");
    }
}

/// A Halo 2 pass's map: `decode_image`'s decode of the bitmap at `path` in
/// `kind`'s shape (image 0, as the game binds a pass's bitmap), with the
/// levels the bitmap stores past it ([`h2_stored_mips`]); each read once per
/// resolve, however many passes bind it.
pub(in crate::app::model_preview) fn cached_h2_map(
    reader: &TagReader,
    caches: &mut ResolveCaches,
    path: &str,
    kind: SamplerKind,
) -> Option<H2Map> {
    let key = (path.to_owned(), kind, 0);
    let image = match caches.dx9_images.get(&key) {
        Some(cached) => cached.clone(),
        None => {
            let decoded = decode_image(reader, path, kind, 0).map(Arc::new);
            caches.dx9_images.insert(key, decoded.clone());
            decoded
        }
    }?;
    let mips = caches
        .h2
        .stored_mips
        .entry((path.to_owned(), kind))
        .or_insert_with(|| h2_stored_mips(reader, path, &image))
        .clone();
    Some((image, mips))
}

/// The levels the bitmap at `path` stores past `image`, its decode: what
/// the game samples, since it generates no mips at load (a Halo 2 bitmap's
/// `processed pixel data` holds `mipmap count` levels past the top, and the
/// kit's are whole chains: masterchief's 512² maps 9, `metal_dirty`'s 128²
/// 7, the 64² armor cube 6, the cube's levels lying level-major). Empty for a
/// bitmap built without mips (`mipmap count` 0), which the game samples at
/// its one level however small it draws.
///
/// A map decoded below its tag's size (`decode_thumbnail` takes the largest
/// level within `MAX_TEXTURE_EDGE`) continues from the level it is. `None`
/// where the stored levels would not continue `image` (a cube or volume not
/// at its tag's size, a level that does not decode at its size): both
/// renderers then build a chain (`gl::texture::generated_mips`', a volume's
/// `volume_chain` / `glGenerateMipmap`). A volume's stored levels are read
/// too (SH-GAME), as the game samples them.
pub(in crate::app::model_preview) fn h2_stored_mips(
    reader: &TagReader,
    path: &str,
    image: &Image,
) -> Option<Arc<[Image]>> {
    let tag = reader.load(path, "bitmap", *b"bitm").ok()?;
    let bitmap = blam_tags::bitmap::Bitmap::new(&tag).ok()?;
    let stored = bitmap.image(0)?;
    let (width, height, levels) = (stored.width(), stored.height(), stored.mipmap_levels().max(1));
    let side = |size: u32, level: u32| (size >> level).max(1) as usize;
    let mips: Option<Vec<Image>> = match image {
        Image::Flat(top) if !stored.is_cube() && !stored.is_volume() => {
            let first = (0..levels).find(|&level| side(width, level) == top.width && side(height, level) == top.height)?;
            (first + 1..levels)
                .map(|level| {
                    let data = crate::app::editor::build_bitmap_preview(&tag, 0, level as usize).ok()?;
                    let (width, height) = (side(width, level), side(height, level));
                    let texels = width * height * 4;
                    let fits = data.width as usize == width && data.height as usize == height && data.rgba.len() >= texels;
                    fits.then(|| {
                        let mut rgba = data.rgba;
                        rgba.truncate(texels);
                        Image::Flat(TextureImage {
                            rgba: rgba.into(),
                            width,
                            height,
                            repeat_x: top.repeat_x,
                            repeat_y: top.repeat_y,
                            scale: top.scale,
                        })
                    })
                })
                .collect()
        }
        Image::Cube { size, .. } if stored.is_cube() && *size == width as usize => {
            let format = stored.format().ok()?;
            (1..levels)
                .map(|level| {
                    let edge = side(width, level);
                    let face = |face: u32| {
                        let data = stored.cube_face_level_bytes(level, face).ok()?;
                        blam_tags::bitmap::decode::decode_to_rgba8(format, edge as u32, edge as u32, data, bitmap.p8_palette()).ok()
                    };
                    let faces = [face(0)?, face(1)?, face(2)?, face(3)?, face(4)?, face(5)?];
                    Some(Image::Cube { size: edge, faces })
                })
                .collect()
        }
        // A volume's levels lie level-major, each its slices one after
        // another (`volume_level_bytes`). SH-GAME: the shields'
        // `rasterizer\plasma_shield_noise` (32³ a8y8, `mipmap count` 5, its
        // 74,898 bytes the whole chain) is created at its stored levels
        // (`halo2_tag_test` 0x90AEE0: `CreateTexture3D`, `MipLevels` the
        // bitmap's count + 1) and sampled across them trilinear (its pass
        // names no filter state, so the shader compiler 0x6DD230 takes
        // table 0xCC1DA4's row for no extern: −1, linear, for mag, min and
        // mip alike). Before, both renderers generated a chain.
        Image::Volume { width: top_width, height: top_height, depth: top_depth, .. }
            if stored.is_volume()
                && *top_width == width as usize
                && *top_height == height as usize
                && *top_depth == stored.depth() as usize =>
        {
            let format = stored.format().ok()?;
            let depth = stored.depth();
            (1..levels)
                .map(|level| {
                    let (width, height, depth) = (side(width, level), side(height, level), side(depth, level));
                    let mut rgba = Vec::with_capacity(width * height * depth * 4);
                    for slice in 0..depth as u32 {
                        let data = stored.volume_level_bytes(level, slice).ok()?;
                        let texels = blam_tags::bitmap::decode::decode_to_rgba8(format, width as u32, height as u32, data, bitmap.p8_palette()).ok()?;
                        rgba.extend(texels);
                    }
                    Some(Image::Volume { width, height, depth, rgba })
                })
                .collect()
        }
        _ => None,
    };
    mips.map(Arc::from)
}

#[cfg(test)]
mod stored_mip_tests {
    use super::*;
    use crate::app::model_preview::gl::texture::generated_mips;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;

    /// With the Halo 2 kit: its bitmaps store whole chains, which a pass's
    /// map carries level for level (masterchief's 512² diffuse 9 levels past
    /// the top, the 128² `metal_dirty` detail both objects tile 7, the 64²
    /// armor cube 6). The control: the stored level 1 is not the chain a
    /// renderer would generate from the top (`metal_dirty`'s is its own DXT5
    /// compression of the source, not a box filter of level 0).
    #[test]
    fn halo2_bitmaps_carry_their_stored_levels() {
        let Some(source) = kit_source(GameId::Halo2) else {
            return;
        };
        let reader = TagReader::new(&source);
        let mut caches = ResolveCaches::default();
        let mut read = |path: &str, kind| cached_h2_map(&reader, &mut caches, path, kind).expect(path);
        let sides = |mips: &[Image]| -> Vec<usize> {
            mips.iter()
                .map(|level| match level {
                    Image::Flat(flat) => flat.width,
                    Image::Cube { size, .. } => *size,
                    Image::Volume { .. } => 0,
                })
                .collect()
        };
        let (detail, detail_mips) = read("objects\\bitmaps\\detail_maps\\metal_dirty", SamplerKind::Texture2D);
        let detail_mips = detail_mips.expect("metal_dirty's levels");
        eprintln!("metal_dirty: {} levels past the top", detail_mips.len());
        assert_eq!(sides(&detail_mips), [64, 32, 16, 8, 4, 2, 1]);
        let (_, chief) = read("objects\\characters\\masterchief\\bitmaps\\masterchief", SamplerKind::Texture2D);
        let chief = chief.expect("masterchief's levels");
        eprintln!("masterchief: {} levels past the top", chief.len());
        assert_eq!(sides(&chief), [256, 128, 64, 32, 16, 8, 4, 2, 1]);
        let (_, armor) = read("objects\\bitmaps\\reflection_maps\\masterchief_armor", SamplerKind::Cube);
        let armor = armor.expect("the armor cube's levels");
        eprintln!("masterchief_armor: {} cube levels past the top", armor.len());
        assert_eq!(sides(&armor), [32, 16, 8, 4, 2, 1]);
        // The control.
        let generated = generated_mips(&detail).unwrap();
        let (Image::Flat(stored), Image::Flat(made)) = (&detail_mips[0], &generated[0]) else {
            panic!("flat levels");
        };
        let differing = stored.rgba.iter().zip(made.rgba.iter()).filter(|(a, b)| a != b).count();
        eprintln!("metal_dirty level 1: {differing} of {} bytes differ from the generated", stored.rgba.len());
        assert!(differing > stored.rgba.len() / 8, "the stored level is its own, not a box filter");
    }

    /// SH-GAME, with the Halo 2 kit: the shields' 32³ `plasma_shield_noise`
    /// carries its 5 stored levels (16³ down to 1³, each a whole volume), as
    /// the game creates and samples it. The control: a decode that is not at
    /// the tag's size (a depth of 16) is not continued by them, and reads
    /// none, so both renderers fall back to a chain of their own.
    #[test]
    fn the_shield_noise_volume_carries_its_stored_levels() {
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("Halo 2 kit not set: skipped");
            return;
        };
        let reader = TagReader::new(&source);
        let mut caches = ResolveCaches::default();
        let path = "rasterizer\\plasma_shield_noise";
        let (image, mips) = cached_h2_map(&reader, &mut caches, path, SamplerKind::Volume).expect(path);
        let mips = mips.expect("the noise's stored levels");
        let shapes: Vec<_> = mips
            .iter()
            .map(|level| match level {
                Image::Volume { width, height, depth, .. } => (*width, *height, *depth),
                _ => (0, 0, 0),
            })
            .collect();
        eprintln!("plasma_shield_noise: {} volume levels past the top: {shapes:?}", mips.len());
        assert_eq!(shapes, [(16, 16, 16), (8, 8, 8), (4, 4, 4), (2, 2, 2), (1, 1, 1)]);
        assert!(mips.iter().all(Image::whole));
        // The control.
        let Image::Volume { width, height, rgba, .. } = &*image else {
            panic!("the noise decodes as a volume");
        };
        let half = Image::Volume { width: *width, height: *height, depth: 16, rgba: rgba[..width * height * 16 * 4].to_vec() };
        assert!(h2_stored_mips(&reader, path, &half).is_none());
    }
}
