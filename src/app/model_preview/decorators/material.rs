//! A decorator set as its own material: its `texture`, which the game
//! samples for colour and cuts out by alpha (`clip(alpha - 0.3)` in Halo 3's
//! `decorators.hlsl` on DX11, 0.5 in Reach's and Halo 4's).
//!
//! With Game Shaders, a set draws through the explicit shader its `render
//! shader` names (the wgpu decorator draws translate it); its material binds
//! the textures that shader's reflection names: Halo 3's and Reach's from
//! their `hlsl_include` tags, Halo 4's from the source its
//! `material_shader` carries.

use blam_sim::tag_files::tag_fields::elements;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use crate::app::model_preview::gen3::materials::read_gen3_bitmap;
use blam_sim::render::render_blend::Gen3Blend;
use crate::app::model_preview::gen3::shaders::Gen3Material;
use blam_sim::render_methods::render_method_types::Gen3MaterialDialect;
use blam_sim::render_methods::render_method_types::Gen3MaterialExtension;
use blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass;
use crate::app::model_preview::gen3::shaders::Gen3Sources;
use blam_sim::render_methods::render_method_types::Gen3Texture;
use blam_shade::shader_compiler::shader_compiler_gen3::reflection_of;
use blam_shade::shader_compiler::material_shader_halo4::{H4_DEFINES, H4ShaderSource, reflect_pass};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::{SlotBitmap, cached_bitmap};
use crate::app::model_preview::materials::{ResolvedMaterial, ResolveCaches, TextureSlot};
use super::{DecoratorShader, DetailFacing, WindDefinition, detail_object_pass};
use crate::core::game::GameId;
use blam_tags::bitmap::SamplerKind;
use blam_shade::hlsl::emit::Stage;
use blam_tags::TagFile;
use std::sync::Arc;

/// `rasterizer_globals`' `default bitmaps` element `setup_wind_constants`
/// binds when a wind names no gust noise (`get_default_texture_ref(10)`):
/// `random4_warp`.
const DEFAULT_WIND_BITMAP: usize = 10;

/// `set`'s texture, as the base map and the map that cuts it out, and with
/// Game Shaders its translated pass.
pub(in crate::app::model_preview) fn resolve_decorator_material(
    reader: &TagReader,
    set: &TagFile,
    caches: &mut ResolveCaches,
) -> ResolvedMaterial {
    let path = set
        .root()
        .read_tag_ref_path("texture")
        .map(|path| path.trim().to_owned())
        .unwrap_or_default();
    if path.is_empty() {
        return ResolvedMaterial::failed("this decorator set names no texture");
    }
    let mut textures = cutout(reader, &path, caches);
    if textures.error.is_none() && reader.game_shaders() {
        match game_material(reader, set, &path, caches) {
            Ok(material) => textures.gen3 = Some(Arc::new(material)),
            Err(error) => textures.game_shaders_error = Some(error),
        }
    }
    textures
}

/// A detail object collection's sprite plate, cut out by its alpha: the game
/// blends it by its alpha (`_rasterizer_detail_objects_begin`), which Solid
/// and Textured, drawing opaque, cut out on instead.
pub(in crate::app::model_preview) fn resolve_detail_object_material(
    reader: &TagReader,
    collection: &TagFile,
    caches: &mut ResolveCaches,
) -> ResolvedMaterial {
    let path = collection
        .root()
        .read_tag_ref_path("sprite plate")
        .map(|path| path.trim().to_owned())
        .unwrap_or_default();
    if path.is_empty() {
        return ResolvedMaterial::failed("this detail object collection names no sprite plate");
    }
    let mut textures = cutout(reader, &path, caches);
    if textures.error.is_none() && reader.game_shaders() {
        let facing = collection
            .root()
            .read_enum_option("collection type")
            .and_then(|name| DetailFacing::from_option_name(&name))
            .unwrap_or_default();
        match detail_object_pass(reader, facing, &path) {
            Ok(pass) => textures.dx9_layers[Dx9Layer::Transparent as usize] = vec![pass],
            Err(error) => textures.game_shaders_error = Some(error),
        }
    }
    textures
}

/// The bitmap at `path` as the base map and the map that cuts it out.
fn cutout(reader: &TagReader, path: &str, caches: &mut ResolveCaches) -> ResolvedMaterial {
    let binding = SlotBitmap {
        path: path.to_owned(),
        image_index: 0,
        repeat_x: true,
        repeat_y: true,
        scale: [1.0, 1.0],
    };
    let Some(image) = cached_bitmap(reader, &binding, &mut caches.bitmaps) else {
        return ResolvedMaterial::failed(format!("could not read its texture, {path}"));
    };
    let mut textures = ResolvedMaterial::default();
    textures.slots[TextureSlot::Base as usize] = Some(image.clone());
    textures.slots[TextureSlot::AlphaTest as usize] = Some(image);
    textures
}

/// The set's explicit shader, compiled from the kit's source, with its
/// texture and the wind's gust noise.
fn game_material(
    reader: &TagReader,
    set: &TagFile,
    texture: &str,
    caches: &mut ResolveCaches,
) -> Result<Gen3Material, String> {
    let name = blam_sim::decorators::decorator_tag_definitions::read::render_shader_name(set.root(), reader.source().game());
    let shader = DecoratorShader::from_option_name(&name)
        .ok_or_else(|| format!("no decorator shader is named \"{name}\""))?;
    let (lit, dialect) = if matches!(reader.source().game(), Some(GameId::Halo4 | GameId::Halo2Amp)) {
        let lit = halo_4_pass(reader, shader.source_file())?;
        (
            lit,
            Gen3MaterialDialect::Halo4(Arc::new(DecoratorExtension)),
        )
    } else {
        let sources = caches
            .gen3_sources
            .get_or_insert_with(|| Gen3Sources::new(reader.source()));
        (
            sources.decorator_pass(shader.source_file())?,
            sources.dialect().into(),
        )
    };
    // Each game names its samplers by its own scope: Halo 3's are local,
    // Reach's wind texture global, and Halo 4's `diffuse_textureTexture` and
    // `wind_texture_texture`.
    let sampler = |wanted: &str| {
        lit.textures
            .iter()
            .map(|(name, _)| name)
            .find(|name| name.contains(wanted))
            .cloned()
    };
    let diffuse = sampler("diffuse_texture").ok_or("its shader samples no diffuse texture")?;
    let mut textures = vec![texture_of(reader, &diffuse, texture)?];
    if let Some(wind) = sampler("wind_texture") {
        let gusts = WindDefinition::default_for(reader)
            .map(|wind| wind.gust_bitmap)
            .filter(|path| !path.is_empty())
            .or_else(|| default_bitmap(reader, DEFAULT_WIND_BITMAP))
            .ok_or("no gust noise for the wind")?;
        textures.push(texture_of(reader, &wind, &gusts)?);
    }
    Ok(Gen3Material {
        dialect,
        albedo: None,
        lit,
        fringe: None,
        screen_maps: Vec::new(),
        decal: false,
        decal_modulates_specular: false,
        after_lighting: false,
        sort_layer: blam_sim::render::render_quads::GlobalSortLayer::Invalid,
        prt: [None, None, None],
        camo: None,
        shadow_generate: None,
        dynamic_light: None,
        blend: Gen3Blend::Opaque,
        values: Default::default(),
        textures,
        change_colors: Vec::new(),
        animations: Vec::new(),
        shield: None,
        decorator: true,
    })
}

/// The bitmap at `path` bound to the sampler `uniform`.
fn texture_of(
    reader: &TagReader,
    uniform: &str,
    path: &str,
) -> Result<Gen3Texture, String> {
    let (image, texels, mips) = read_gen3_bitmap(reader, path, 0, SamplerKind::Texture2D)
        .ok_or_else(|| format!("could not read {path}"))?;
    Ok(Gen3Texture::sampled(uniform, image, texels, mips, None))
}

/// `rasterizer_globals`' default bitmap `index`.
fn default_bitmap(reader: &TagReader, index: usize) -> Option<String> {
    let globals = reader
        .load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg")
        .ok()?;
    let defaults = elements(globals.root(), "default bitmaps");
    defaults
        .get(index)?
        .read_tag_ref_path("default bitmaps")
        .map(|path| path.trim().to_owned())
        .filter(|path| !path.is_empty())
}

/// Where Halo 4 keeps its decorator shaders, which its `rasterizer_globals`
/// name among its explicit shaders.
const HALO_4_DECORATORS: &str = "shaders\\material_shaders\\explicit_shaders\\decorators";

/// Halo 4's `file`, reflected from the source its `material_shader`
/// carries: `_default`'s `decorator` pass, its uniforms and textures (no
/// text; the wgpu decorator draws translate their own).
fn halo_4_pass(reader: &TagReader, file: &str) -> Result<Arc<Gen3Pass>, String> {
    let source = H4ShaderSource::read(reader, &format!("{HALO_4_DECORATORS}\\{file}"))?;
    let program = source.program(&H4_DEFINES)?;
    let vertex = reflect_pass(&program, "_default", "decorator", Stage::Vertex)?;
    let pixel = reflect_pass(&program, "_default", "decorator", Stage::Pixel)?;
    Ok(Arc::new(reflection_of(vertex, pixel, crate::app::model_preview::common::model_glsl::MAX_PREVIEW_BONES)))
}

/// What a Halo 4 decorator carries as its material's extension: nothing of
/// a material's own, as its pass is the set's and its values the set's.
#[derive(Debug)]
struct DecoratorExtension;

impl Gen3MaterialExtension for DecoratorExtension {
    fn moves(&self) -> bool {
        false
    }

    fn inputs(&self) -> Vec<&str> {
        Vec::new()
    }

    fn after_inputs(&self) -> Vec<&str> {
        Vec::new()
    }
}
