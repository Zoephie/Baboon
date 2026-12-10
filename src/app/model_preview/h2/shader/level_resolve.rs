//! Halo 2 shaders resolved for a level (package LV-2): a structure part's or
//! a level model's passes on the layers the level frame draws, with render
//! layer 3's implementation chosen by the part's lightmap mode
//! (`render_visible_section_get_lightmap_mode` M `0x6C2830`,
//! `rasterizer_visible_section_build_rendered_geometry` M `0x9493D0`;
//! 1-h2-level §2.4): 0 per-pixel, 1 per-vertex, 2 an object's own record,
//! 3 default lighting. Every other layer draws implementation 0
//! (`[inferred]`, as the engine's `render_primitive_halo2::implementation`).
//!
//! The world's lightmap passes (implementations 0 and 1) draw through vertex
//! shaders the object preview never needed, `lightmap_perpixel_*` and
//! `lightmap_pervertex_*`. Each has a `lightmap_dynamic_*` twin of the same
//! suffix, and the kit's HLSL (`geometry classifications dx9[0]` and `[1]`,
//! read for `_tex_detail` and `_tex_env`) shows the twins agree on every
//! output but three:
//!
//! | Output | dynamic (objects) | per-pixel | per-vertex |
//! |---|---|---|---|
//! | `oT3` | direct light, tangent space | `secondary texcoord` (the lightmap UV) | `incident radiosity`, tangent space, unnormalised |
//! | `oD0.xyz` | eye vector, tangent space | `c[6]` in tangent space ×½+½ | the same |
//! | `oD1` | indirect light ×½+½ | normalised incident radiosity in tangent space ×½+½, `w` its length | `color`, `w` the incident length |
//!
//! So a world stage is its twin's GL stage (`Dx9VertexStage::source`, which
//! the object preview draws and the gate checks) with those three outputs
//! written last. `c[6]` is a per-view constant whose meaning was not read: in
//! `lightmap_dynamic_tex_detail` `c[7]` is the eye and `c[6].w` the
//! reflection scale; it is taken as the vector toward the viewer
//! (`u_view_back`), which makes the combine's `2((N·L)(N·E) − ½ L·E)` the
//! reflected light toward the eye `[inferred]`.
//!
//! What the level binds that the object preview does not: texture extern 11
//! `LIGHTMAP` (recorded per pass, [`H2LevelPass::lightmap_slot`]), and an
//! object's lighting record in place of the `LIGHTMAP object …` defaults
//! (recorded per constant component, [`H2LevelPass::object_externs`];
//! 2-h2-placed §2.1).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use blam_tags::{TagFile, TagStruct};

use super::template::{Dx9ParameterValue, Dx9Pass};
use super::resolve::h2_stored_mips;
use super::{H2Map, prepare_draw_pass_stored, resolve_h2_layer_passes};
use crate::app::model_preview::dx9::passes::{Dx9DrawPass, Dx9Layer, PASS_GLSL_VERSION, animation_function};
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::decode_image;
use crate::core::shader_translate::SamplerKind;
use crate::core::shader_translate::h2::{PixelShaderOptions, translate};

/// A part's lightmap mode: render layer 3's implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) enum H2LightmapMode {
    PerPixel,
    PerVertex,
    /// An object's own lighting record (`lightmap_dynamic_*`).
    Dynamic,
    /// No lightmap: the structure's NULL record, or the fallback.
    Default,
}

#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
impl H2LightmapMode {
    /// From the engine's mode number (`SectionPartDraw::lightmap_mode`).
    pub(in crate::app::model_preview) fn from_mode(mode: u8) -> Self {
        match mode {
            0 => Self::PerPixel,
            1 => Self::PerVertex,
            2 => Self::Dynamic,
            _ => Self::Default,
        }
    }

    /// The implementation it draws on layer 3.
    pub(in crate::app::model_preview) fn implementation(self) -> usize {
        match self {
            Self::PerPixel => 0,
            Self::PerVertex => 1,
            Self::Dynamic => 2,
            Self::Default => 3,
        }
    }
}

/// What a resolve is for: which layers it reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) enum H2LevelUse {
    /// A cluster's or an instance's part: the opaque layers with the
    /// lightmap layer at `Dx9Layer::Lightmap`, and the transparent layer.
    Structure,
    /// An object: the lightmap layer at `Dx9Layer::ObjectLightmap`.
    Object,
    /// A sky's part: render layer 15 alone (1-h2-level §4.3).
    Sky,
    /// A part a dynamic light reaches (W9d, `rasterizer_render_light` M
    /// `0x6B9840`): render layer 12 (`lightaccum diffuse`, template layer
    /// `diffuse`) of the light's `diffuse contrast` (0 default, 1 high, 2
    /// low, 3 very low), at a sphere light's implementation. Layer 13
    /// (specular) is never drawn for a sphere outside a cinematic
    /// (`rasterizer_light_begin` M `0x947870` zeroes its colour). Layer 14
    /// (`lightaccum albedo`, template layer `light albedo`, into the
    /// texaccum target) comes first (G-H2).
    Light { contrast: u8 },
}

#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
impl H2LevelUse {
    /// The layers drawn, in `render_scene`'s order.
    pub(in crate::app::model_preview) fn layers(self) -> &'static [Dx9Layer] {
        match self {
            Self::Structure => &[
                Dx9Layer::Texaccum,
                Dx9Layer::LightAlbedo,
                Dx9Layer::Lightmap,
                Dx9Layer::Environment,
                Dx9Layer::SelfIllumination,
                Dx9Layer::Overlay,
                Dx9Layer::Bloom,
                Dx9Layer::Transparent,
            ],
            Self::Object => &[
                Dx9Layer::Texaccum,
                Dx9Layer::LightAlbedo,
                Dx9Layer::ObjectLightmap,
                Dx9Layer::Environment,
                Dx9Layer::SelfIllumination,
                Dx9Layer::Overlay,
                Dx9Layer::Bloom,
                Dx9Layer::Transparent,
            ],
            Self::Sky => &[Dx9Layer::Transparent],
            Self::Light { contrast } => match contrast {
                1 => &[Dx9Layer::LightAlbedo, Dx9Layer::LightDiffuseHigh],
                2 => &[Dx9Layer::LightAlbedo, Dx9Layer::LightDiffuseLow],
                3 => &[Dx9Layer::LightAlbedo, Dx9Layer::LightDiffuseVeryLow],
                _ => &[Dx9Layer::LightAlbedo, Dx9Layer::LightDiffuse],
            },
        }
    }
}

/// One resolved pass of a level shader.
#[derive(Clone)]
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) struct H2LevelPass {
    pub(in crate::app::model_preview) layer: Dx9Layer,
    pub(in crate::app::model_preview) pass: Dx9DrawPass,
    /// The texture stage bound to extern `LIGHTMAP` (extern 11).
    pub(in crate::app::model_preview) lightmap_slot: Option<u32>,
    /// Pixel constant components filled at draw (an object's lighting
    /// record, a view's fog): register, component, the extern's name.
    pub(in crate::app::model_preview) object_externs: Vec<(u32, usize, String)>,
    /// Every texture stage bound to an extern, with the extern's name.
    pub(in crate::app::model_preview) extern_textures: Vec<(u32, String)>,
}

/// A shader resolved for one use and lightmap mode.
#[derive(Clone, Default)]
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) struct H2LevelShader {
    /// In layer order, each layer's passes in template order. A layer whose
    /// passes did not all prepare is left out whole (`dx9_material_ready`).
    pub(in crate::app::model_preview) passes: Vec<H2LevelPass>,
    pub(in crate::app::model_preview) specular_brightness: f32,
    /// The transparent sort layer from the shader's flags (M `0x6BD3F0`):
    /// `water` + `sort first` 0, `water` 1, `sort first` 2, else 3.
    pub(in crate::app::model_preview) sort_layer: u8,
    /// Layers left out, and why.
    pub(in crate::app::model_preview) notes: Vec<String>,
}

/// The texture externs the level binds; any other draws its unit's
/// placeholder (noted).
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
const BOUND_EXTERNS: [&str; 12] = [
    "GLOBAL gradient separate",
    "GLOBAL gradient product",
    "GLOBAL vector-normalization",
    "LIGHTMAP",
    "GLOBAL target texaccum",
    "GLOBAL active camo",
    "GLOBAL water refraction",
    "GLOBAL texture camera",
    "FIRST-PERSON scope",
    "SHADER active camo bump",
    "LIGHT falloff",
    "LIGHT gel",
];

/// The externs an object's lighting record fills (2-h2-placed §2.1).
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) fn is_object_lighting_extern(name: &str) -> bool {
    name.starts_with("LIGHTMAP object") || name == "GLOBAL lightmap shadow darkening"
}

/// The value externs a level draw fills itself: an object's lighting record
/// and the view's fog (`FOG …`, `rasterizer_get_color_extern` M `0x951B00`,
/// `rasterizer_get_value_extern` M `0x9525F0`).
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) fn is_runtime_extern(name: &str) -> bool {
    is_object_lighting_extern(name) || name.starts_with("FOG ")
}

/// The per-geometry planar fog pass (1-h2-level §5.4 C, 3-h2-carryover §2.3).
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) const FOG_PLANAR_PASS: &str = "shaders\\shader_passes\\fog\\fog_planar";

/// The fog pass's vertex stage, world classification (`fog_planar.vertex_
/// shader` `[tag]`): `oT0 = (P·c12, P·c16)`, `oT1 = (P·c14, P·c13)` with
/// `P = (position, 1)`; here `u_fog_rows` = c12, c16, c14, c13, and the
/// position the draw's placement of the vertex (bone 0).
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) fn fog_planar_stage_source() -> String {
    let prelude = crate::app::model_preview::renderer::model_vertex_prelude(PASS_GLSL_VERSION);
    let mut text = prelude;
    text.push_str("invariant gl_Position;\n");
    for name in ["v_color0", "v_color1", "v_tc0", "v_tc1", "v_tc2", "v_tc3", "v_tc4", "v_tc5", "v_tc6", "v_tc7"] {
        let _ = writeln!(text, "out vec4 {name};");
    }
    text.push_str(
        "out float v_fog;
uniform vec4 u_fog_rows[4];
void main() {
    vec3 position;
    vec3 normal_in;
    vec3 tangent;
    vec3 binormal;
    skinned_pose(position, normal_in, tangent, binormal);
    gl_Position = clip_position(position);
    vec4 p = vec4(position, 1.0);
    v_color0 = vec4(1.0);
    v_color1 = vec4(1.0);
    v_tc0 = vec4(dot(p, u_fog_rows[0]), dot(p, u_fog_rows[1]), 0.0, 1.0);
    v_tc1 = vec4(dot(p, u_fog_rows[2]), dot(p, u_fog_rows[3]), 0.0, 1.0);
    v_tc2 = vec4(0.0, 0.0, 0.0, 1.0);
    v_tc3 = v_tc2;
    v_tc4 = v_tc2;
    v_tc5 = v_tc2;
    v_tc6 = v_tc2;
    v_tc7 = v_tc2;
    v_fog = 1.0;
}
",
    );
    text
}

/// Which of the lightmap shadows' layers a shader's template draws
/// (G-H2b): template layer `shadow generate` (render layer 10, through
/// `shadow_generate`) and `shadow apply` (render layer 11, through
/// `shadow_apply_combined`). Read off the template's `LODs[0]` pass list;
/// the level draws their passes through its own stages
/// (`next::games::halo2::shadows`), so no pass is resolved here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) struct H2ShadowLayers {
    pub(in crate::app::model_preview) generate: bool,
    pub(in crate::app::model_preview) apply: bool,
}

/// Resolves level shaders, each (path, use, mode) once.
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) struct H2LevelResolver {
    reader: TagReader,
    /// Each pass map and its stored levels (`h2_stored_mips`), by path and shape.
    images: HashMap<(String, SamplerKind), Option<H2Map>>,
    shaders: HashMap<(String, H2LevelUse, H2LightmapMode), Arc<H2LevelShader>>,
    /// Each shader's shadow layers, by lowercase path (G-H2b).
    shadow_layers: HashMap<String, H2ShadowLayers>,
}

#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
impl H2LevelResolver {
    pub(in crate::app::model_preview) fn new(source: &crate::core::source::TagSource) -> Self {
        Self { reader: TagReader::new(source), images: HashMap::new(), shaders: HashMap::new(), shadow_layers: HashMap::new() }
    }

    /// `path`'s (a `shader` tag) shadow layers ([`H2ShadowLayers`]); none for
    /// a tag or template that does not read.
    pub(in crate::app::model_preview) fn shadow_layers(&mut self, path: &str) -> H2ShadowLayers {
        let key = path.to_ascii_lowercase();
        if let Some(known) = self.shadow_layers.get(&key) {
            return *known;
        }
        let layers = self.read_shadow_layers(path).unwrap_or_default();
        self.shadow_layers.insert(key, layers);
        layers
    }

    fn read_shadow_layers(&self, path: &str) -> Option<H2ShadowLayers> {
        let shader = self.reader.load(path, "shader", *b"shad").ok()?;
        let template_path = shader.root().read_tag_ref_path("template").filter(|p| !p.is_empty())?;
        let template = self.reader.load(&template_path, "shader_template", *b"stem").ok()?;
        let lods = template.root().field("LODs")?.as_block()?;
        let lod = lods.element(0)?;
        let passes = lod.field("pass")?.as_block()?;
        let mut out = H2ShadowLayers::default();
        for entry in passes.iter() {
            let pass = entry.read_tag_ref_path("pass").unwrap_or_default().to_ascii_lowercase();
            match entry.read_enum_option("layer").as_deref() {
                Some("shadow generate") if pass.ends_with("shadow_generate") => out.generate = true,
                Some("shadow apply") if pass.ends_with("shadow_apply_combined") => out.apply = true,
                _ => {}
            }
        }
        Some(out)
    }

    /// The reader, for a model load sharing its reads.
    pub(in crate::app::model_preview) fn reader(&self) -> &TagReader {
        &self.reader
    }

    /// `path` (a `shader` tag) resolved for `level_use` in `mode`.
    pub(in crate::app::model_preview) fn shader(&mut self, path: &str, level_use: H2LevelUse, mode: H2LightmapMode) -> Arc<H2LevelShader> {
        let key = (path.to_ascii_lowercase(), level_use, mode);
        if let Some(known) = self.shaders.get(&key) {
            return Arc::clone(known);
        }
        let resolved = Arc::new(match self.reader.load(path, "shader", *b"shad") {
            Ok(tag) => self.resolve(path, &tag, level_use, mode),
            Err(error) => H2LevelShader { notes: vec![format!("{path}: {error}")], ..H2LevelShader::default() },
        });
        self.shaders.insert(key, Arc::clone(&resolved));
        resolved
    }

    /// The planar fog pass's `implementation` (0 atmospheric and planar, 1
    /// atmospheric only, 2 planar only) with its world stage.
    pub(in crate::app::model_preview) fn fog_planar(&mut self, implementation: usize) -> Result<H2LevelPass, String> {
        let tag = self.reader.load(FOG_PLANAR_PASS, "shader_pass", *b"spas").map_err(|error| format!("{FOG_PLANAR_PASS}: {error}"))?;
        let none = super::passes::Parameters::new();
        let pass = super::passes::read_pass(FOG_PLANAR_PASS, tag.root(), implementation, &none, &none)?;
        let kit = self.reader.source.loose_root().map(std::path::Path::to_path_buf).ok_or("not a loose kit: no pixel shader sources")?;
        let directory = kit.join("rasterizer").join("pixel_shaders_dx9");
        let scales = BitmapScales { authored: HashMap::new(), defaults: HashMap::new() };
        let vertex = (Dx9VertexStage::Default, Arc::<str>::from(fog_planar_stage_source()));
        self.prepare(&pass, Dx9Layer::Transparent, &directory, &HashMap::new(), 1.0, &scales, Some(vertex))
    }

    fn resolve(&mut self, path: &str, shader: &TagFile, level_use: H2LevelUse, mode: H2LightmapMode) -> H2LevelShader {
        let root = shader.root();
        let mut out = H2LevelShader {
            specular_brightness: root.read_real("lightmap specular brightness").unwrap_or(1.0),
            sort_layer: {
                let flags: Vec<String> = root.read_flag_names("flags").unwrap_or_default().into_iter().map(|(_, n)| n.to_ascii_lowercase()).collect();
                let has = |name: &str| flags.iter().any(|n| n == name);
                match (has("water"), has("sort first")) {
                    (true, true) => 0,
                    (true, false) => 1,
                    (false, true) => 2,
                    (false, false) => 3,
                }
            },
            ..H2LevelShader::default()
        };
        let Some(kit) = self.reader.source.loose_root().map(std::path::Path::to_path_buf) else {
            out.notes.push(format!("{path}: not a loose kit: no pixel shader sources"));
            return out;
        };
        let template_path = root.read_tag_ref_path("template").filter(|p| !p.is_empty());
        let template = template_path.as_deref().and_then(|t| self.reader.load(t, "shader_template", *b"stem").ok());
        let scales = BitmapScales::read(root, template.as_ref().map(|t| t.root()));
        let directory = kit.join("rasterizer").join("pixel_shaders_dx9");
        let mut cases = HashMap::from(["specular", "lightmap"].map(|name| (format!("{name}_type"), root.read_int_any(&format!("{name} type")).unwrap_or(0) as i32)));
        cases.insert("light_definition_specular_enabled".to_owned(), 1);
        let specular = out.specular_brightness;
        for &layer in level_use.layers() {
            let implementation = match layer {
                Dx9Layer::Lightmap | Dx9Layer::ObjectLightmap => mode.implementation(),
                // A sphere light's diffuse implementation (the light layers
                // are only in `H2LevelUse::Light`'s lists).
                Dx9Layer::LightDiffuse | Dx9Layer::LightDiffuseHigh | Dx9Layer::LightDiffuseLow | Dx9Layer::LightDiffuseVeryLow => layer.implementation(),
                _ => 0,
            };
            let reader = &self.reader;
            let load = |p: &str, extension: &str, group: &[u8; 4]| reader.load(p, extension, *group).ok();
            let passes = match resolve_h2_layer_passes(shader, load, layer.tag_name(), implementation) {
                Ok(passes) => passes,
                Err(why) => {
                    out.notes.push(format!("{path} {layer:?}: {why}"));
                    continue;
                }
            };
            let mut cases = cases.clone();
            cases.insert("light_diffuse_contrast".to_owned(), layer.diffuse_contrast());
            let mut prepared = Vec::with_capacity(passes.len());
            let mut failure = None;
            for pass in &passes {
                match self.prepare(pass, layer, &directory, &cases, specular, &scales, None) {
                    Ok(level_pass) => prepared.push(level_pass),
                    Err(why) => {
                        failure = Some(why);
                        break;
                    }
                }
            }
            match failure {
                Some(why) => out.notes.push(format!("{path} {layer:?}: {why}")),
                None => out.passes.extend(prepared),
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare(
        &mut self,
        pass: &Dx9Pass,
        layer: Dx9Layer,
        directory: &std::path::Path,
        cases: &HashMap<String, i32>,
        specular_brightness: f32,
        scales: &BitmapScales,
        vertex: Option<(Dx9VertexStage, Arc<str>)>,
    ) -> Result<H2LevelPass, String> {
        let file = directory.join(pass.pixel_shader_file());
        let bytes = std::fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        let psh = String::from_utf8_lossy(&bytes).into_owned();
        let vertex = vertex.or_else(|| world_lightmap_stage(&pass.vertex_shader).map(|(stage, source)| (stage, Arc::<str>::from(source))));
        // The constants' bindings, read once more to learn which components
        // an object's record fills (`prepare_draw_pass` keeps only values).
        let options = PixelShaderOptions { cases: cases.clone(), alpha_test: pass.alpha_test };
        let bindings = translate(&psh, PASS_GLSL_VERSION, &options)?.constants;
        let mut object_externs = Vec::new();
        for binding in &bindings {
            let Some((_, Dx9ParameterValue::Extern(name))) = pass.parameters.iter().find(|(parameter, _)| *parameter == binding.source) else { continue };
            if !is_runtime_extern(name) {
                continue;
            }
            for component in binding.components.chars() {
                let index = match component {
                    'r' | 'x' => 0,
                    'g' | 'y' => 1,
                    'b' | 'z' => 2,
                    _ => 3,
                };
                object_externs.push((binding.register, index, name.clone()));
            }
        }
        let lightmap_slot = pass.textures.iter().position(|t| matches!(&t.value, Dx9ParameterValue::Extern(name) if name == "LIGHTMAP")).map(|i| i as u32);
        let extern_textures = pass
            .textures
            .iter()
            .enumerate()
            .filter_map(|(i, t)| match &t.value {
                Dx9ParameterValue::Extern(name) => Some((i as u32, name.clone())),
                _ => None,
            })
            .collect();
        if let Some(name) = pass.textures.iter().find_map(|t| match &t.value {
            Dx9ParameterValue::Extern(name) if !BOUND_EXTERNS.contains(&name.as_str()) => Some(name.clone()),
            _ => None,
        }) {
            return Err(format!("{}: texture extern {name} has no level source", pass.path));
        }
        let images = &mut self.images;
        let reader = &self.reader;
        let drawn = prepare_draw_pass_stored(
            pass,
            &psh,
            cases.clone(),
            specular_brightness,
            |p, kind| {
                let decode = || {
                    let image = Arc::new(decode_image(reader, p, kind, 0)?);
                    let mips = h2_stored_mips(reader, p, &image);
                    Some((image, mips))
                };
                images.entry((p.to_owned(), kind)).or_insert_with(decode).clone()
            },
            |name| scales.scale(name),
            vertex,
        )
        .map_err(|error| format!("{}: {error}", pass.path))?;
        Ok(H2LevelPass { layer, pass: drawn, lightmap_slot, object_externs, extern_textures })
    }
}

/// Each parameter's tiling: the shader's animation over the template's
/// default (`h2_bitmap_scale`'s rule in `resolve.rs`).
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
struct BitmapScales {
    /// The shader's own per-axis values, by parameter name.
    authored: HashMap<String, [Option<f32>; 2]>,
    /// The template's `bitmap scale`, by parameter name.
    defaults: HashMap<String, f32>,
}

#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
impl BitmapScales {
    fn read(shader: TagStruct<'_>, template: Option<TagStruct<'_>>) -> Self {
        let mut authored = HashMap::new();
        if let Some(block) = shader.field("parameters").and_then(|f| f.as_block()) {
            for parameter in block.iter() {
                let Some(name) = parameter.read_string_id("name") else { continue };
                if authored.contains_key(&name) {
                    continue;
                }
                if let Some(axes) = scale_animation(&parameter) {
                    authored.insert(name, axes);
                }
            }
        }
        let mut defaults = HashMap::new();
        if let Some(categories) = template.and_then(|t| t.field("categories")).and_then(|f| f.as_block()) {
            for category in categories.iter() {
                let Some(block) = category.field("parameters").and_then(|f| f.as_block()) else { continue };
                for parameter in block.iter() {
                    if let Some(name) = parameter.read_string_id("name") {
                        defaults.entry(name).or_insert_with(|| parameter.read_real("bitmap scale").unwrap_or(0.0));
                    }
                }
            }
        }
        Self { authored, defaults }
    }

    fn scale(&self, name: &str) -> [f32; 2] {
        let positive = |scale: f32| (scale.is_finite() && scale > 0.0).then_some(scale);
        let inherited = self.defaults.get(name).copied().and_then(positive).unwrap_or(1.0);
        match self.authored.get(name) {
            Some([x, y]) => [x.and_then(positive).unwrap_or(inherited), y.and_then(positive).unwrap_or(inherited)],
            None => [inherited, inherited],
        }
    }
}

/// A parameter's own tiling per axis from its animation properties, each
/// function at rest (`h2_scale_animation`'s rule).
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
fn scale_animation(parameter: &TagStruct<'_>) -> Option<[Option<f32>; 2]> {
    let block = parameter.field("animation properties")?.as_block()?;
    let value_of = |kind: &str| {
        (0..block.len())
            .filter_map(|index| block.element(index))
            .find(|property| property.read_enum_option("type").as_deref() == Some(kind))
            .and_then(|property| Some(animation_function(&property)?.evaluate(0.0, 0.0)))
            .filter(|value| value.is_finite())
    };
    let uniform = value_of("bitmap scale uniform");
    let axes = [value_of("bitmap scale x").or(uniform), value_of("bitmap scale y").or(uniform)];
    axes.iter().any(Option::is_some).then_some(axes)
}

/// The attributes a world stage reads beyond the object vertex: the
/// lightmap UV (`secondary texcoord`), the incident radiosity direction and
/// the per-vertex bucket colour.
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) const WORLD_ATTRIBUTES: [&str; 3] = ["a_lightmap_texcoord", "a_incident_radiosity", "a_lightmap_color"];

/// Whether `vertex_shader` (a pass's reference) is a world lightmap stage,
/// and which: per-vertex or per-pixel.
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
fn world_lightmap_kind(vertex_shader: &str) -> Option<(bool, String)> {
    let leaf = vertex_shader.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
    if let Some(rest) = leaf.strip_prefix("lightmap_perpixel") {
        return Some((false, format!("lightmap_dynamic{rest}")));
    }
    leaf.strip_prefix("lightmap_pervertex").map(|rest| (true, format!("lightmap_dynamic{rest}")))
}

/// A world lightmap pass's stage (see the module doc): its dynamic twin's
/// stage and GL text with the three world outputs written last; `None` for
/// any other vertex shader.
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) fn world_lightmap_stage(vertex_shader: &str) -> Option<(Dx9VertexStage, String)> {
    let (per_vertex, twin) = world_lightmap_kind(vertex_shader)?;
    let stage = Dx9VertexStage::from_path(&twin).filter(|stage| stage.is_lightmap()).unwrap_or(Dx9VertexStage::Lightmap);
    Some((stage, world_stage_source(stage, per_vertex)))
}

/// `stage`'s GL text with the world outputs: per-pixel (`oT3` the lightmap
/// UV, `oD1` the incident radiosity) or per-vertex (`oT3` the incident
/// radiosity, `oD1` the bucket colour); `oD0` from `c[6]` either way.
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) fn world_stage_source(stage: Dx9VertexStage, per_vertex: bool) -> String {
    let text = stage.source(PASS_GLSL_VERSION);
    let mut inputs = String::new();
    for (name, ty) in WORLD_ATTRIBUTES.iter().zip(["vec2", "vec3", "vec3"]) {
        let _ = writeln!(inputs, "in {ty} {name};");
    }
    let text = text.replacen("invariant gl_Position;", &format!("{inputs}invariant gl_Position;"), 1);
    // Classification 0 reads the vertex frame as stored, classification 1
    // through the node matrix (`skinned_pose` here, as the HLSL's `_XFORM`);
    // neither normalises it, and the incident direction is never moved.
    let world = if per_vertex {
        "    vec3 world_eye = tangent_space(u_view_back, tangent, binormal, normal_in);
    v_color0 = vec4(world_eye * 0.5 + 0.5, 1.0);
    v_tc3 = vec4(tangent_space(a_incident_radiosity, tangent, binormal, normal_in), 1.0);
    v_color1 = vec4(a_lightmap_color, length(a_incident_radiosity));
"
    } else {
        "    vec3 world_eye = tangent_space(u_view_back, tangent, binormal, normal_in);
    v_color0 = vec4(world_eye * 0.5 + 0.5, 1.0);
    vec3 world_incident = tangent_space(a_incident_radiosity, tangent, binormal, normal_in);
    float world_length = length(world_incident);
    vec3 world_unit = world_length > 0.0 ? world_incident / world_length : vec3(0.0);
    v_color1 = vec4(world_unit * 0.5 + 0.5, length(a_incident_radiosity));
    v_tc3 = vec4(a_lightmap_texcoord, 1.0, 1.0);
"
    };
    match text.rfind('}') {
        Some(end) => format!("{}{world}{}", &text[..end], &text[end..]),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Per-pixel and per-vertex stages take their twin's stage and write
    /// their own outputs after it; any other vertex shader is not a world
    /// stage (the control).
    #[test]
    fn world_stages_follow_their_dynamic_twin() {
        let (stage, source) = world_lightmap_stage("rasterizer\\vertex_shaders_dx9\\lightmap_perpixel_tex_env").expect("a world stage");
        assert_eq!(stage, Dx9VertexStage::LightmapEnv);
        let twin = stage.source(PASS_GLSL_VERSION);
        assert!(source.contains("v_tc3 = vec4(a_lightmap_texcoord, 1.0, 1.0);"));
        assert!(source.find("v_tc3 = vec4(a_lightmap_texcoord").unwrap() > source.find("v_tc3.xyz = tangent_space(-u_light_direct").unwrap(), "written last");
        assert!(source.contains("in vec2 a_lightmap_texcoord;") && !twin.contains("a_lightmap_texcoord"));
        let (vertex_stage, per_vertex) = world_lightmap_stage("rasterizer\\vertex_shaders_dx9\\LIGHTMAP_PERVERTEX_TEX_DETAIL").unwrap();
        assert_eq!(vertex_stage, Dx9VertexStage::Lightmap);
        assert!(per_vertex.contains("v_color1 = vec4(a_lightmap_color, length(a_incident_radiosity));"));
        assert!(!per_vertex.contains("v_tc3 = vec4(a_lightmap_texcoord"));
        // `lightmap_pervertex` alone pairs with `lightmap_dynamic`.
        assert_eq!(world_lightmap_stage("lightmap_pervertex").unwrap().0, Dx9VertexStage::LightmapTargetEye);
        assert!(world_lightmap_stage("rasterizer\\vertex_shaders_dx9\\lightmap_dynamic_tex_detail").is_none());
        assert!(world_lightmap_stage("transparent_generic_default").is_none());
    }

    #[test]
    fn modes_choose_layer_three_implementations() {
        assert_eq!([0, 1, 2, 3, 7].map(|m| H2LightmapMode::from_mode(m).implementation()), [0, 1, 2, 3, 3]);
        assert!(H2LevelUse::Structure.layers().contains(&Dx9Layer::Lightmap) && !H2LevelUse::Structure.layers().contains(&Dx9Layer::ObjectLightmap));
        assert!(H2LevelUse::Object.layers().contains(&Dx9Layer::ObjectLightmap));
        assert_eq!(H2LevelUse::Sky.layers(), [Dx9Layer::Transparent]);
        // The light uses list the albedo layer (14) then their contrast's
        // diffuse layer; the control: no other use lists a light layer (the
        // GL dump's lists stay as they were).
        assert_eq!(H2LevelUse::Light { contrast: 0 }.layers(), [Dx9Layer::LightAlbedo, Dx9Layer::LightDiffuse]);
        assert_eq!(H2LevelUse::Light { contrast: 3 }.layers(), [Dx9Layer::LightAlbedo, Dx9Layer::LightDiffuseVeryLow]);
        let light_layer = |l: &Dx9Layer| matches!(l, Dx9Layer::LightDiffuse | Dx9Layer::LightDiffuseHigh | Dx9Layer::LightDiffuseLow | Dx9Layer::LightDiffuseVeryLow | Dx9Layer::LightSpecular);
        assert!(![H2LevelUse::Structure, H2LevelUse::Object, H2LevelUse::Sky].iter().any(|u| u.layers().iter().any(light_layer)));
        assert!(is_object_lighting_extern("LIGHTMAP object direct color") && !is_object_lighting_extern("LIGHTMAP"));
    }

    /// The kit's ascension structure shaders resolve: a per-pixel lightmap
    /// pass carries its world stage and the `LIGHTMAP` stage; per-vertex
    /// takes the per-vertex stage; default lighting draws the dynamic stage
    /// with no lightmap texture (the control).
    #[test]
    fn kit_structure_shaders_resolve_per_mode() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_structure_shaders_resolve_per_mode: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&source);
        // Ascension's sbsp materials 1, 3 and 4.
        let alternatives = [
            "scenarios\\shaders\\multi\\ascension\\ascension_cliff",
            "scenarios\\shaders\\forerunner\\industrial\\metals\\panels_generic_ext",
            "scenarios\\shaders\\forerunner\\industrial\\metals\\flat_dark_scratchy",
        ];
        let mut checked = 0;
        for shader in alternatives {
            let pixel = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
            let lightmap: Vec<&H2LevelPass> = pixel.passes.iter().filter(|p| p.layer == Dx9Layer::Lightmap).collect();
            eprintln!("NOTE {shader}: {} passes, {} lightmap, notes {:?}", pixel.passes.len(), lightmap.len(), pixel.notes);
            if lightmap.is_empty() {
                continue;
            }
            checked += 1;
            assert!(lightmap.iter().any(|p| p.pass.vertex_source.is_some() && p.lightmap_slot.is_some()), "{shader}: a per-pixel pass binds LIGHTMAP");
            let vertex = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerVertex);
            assert!(vertex.passes.iter().filter(|p| p.layer == Dx9Layer::Lightmap).all(|p| p.pass.vertex_source.as_deref().is_some_and(|s| s.contains("a_lightmap_color"))));
            let fallback = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::Default);
            assert!(fallback.passes.iter().filter(|p| p.layer == Dx9Layer::Lightmap).all(|p| p.pass.vertex_source.is_none() && p.lightmap_slot.is_none()));
        }
        assert!(checked > 0, "no shader of {alternatives:?} had a lightmap layer");
        // W9d: the light use resolves the diffuse layer at a sphere's
        // implementation, binding `LIGHT falloff`; the control: the
        // structure use resolves no light layer.
        let mut lit = 0;
        for shader in alternatives {
            let light = resolver.shader(shader, H2LevelUse::Light { contrast: 0 }, H2LightmapMode::Default);
            eprintln!("NOTE {shader} light: {} passes, notes {:?}", light.passes.len(), light.notes);
            assert!(light.passes.iter().all(|p| matches!(p.layer, Dx9Layer::LightDiffuse | Dx9Layer::LightAlbedo)));
            if light.passes.iter().any(|p| p.extern_textures.iter().any(|(_, name)| name == "LIGHT falloff")) {
                lit += 1;
            }
            let structure = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
            assert!(!structure.passes.iter().any(|p| p.layer == Dx9Layer::LightDiffuse));
        }
        assert!(lit > 0, "no shader of {alternatives:?} had a diffuse light pass binding LIGHT falloff");
    }
}
