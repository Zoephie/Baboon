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
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_render::render_methods::render_method_submit_dx9::PASS_GLSL_VERSION;
use blam_sim::render::pass_animation_dx9::animation_function;
use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
use crate::app::model_preview::load::TagReader;
use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::materials::decode_image;
use blam_tags::bitmap::SamplerKind;
use blam_shade::translate::translate_halo2::{PixelShaderOptions, translate};

/// A part's lightmap mode: render layer 3's implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::app::model_preview) enum H2LightmapMode {
    PerPixel,
    PerVertex,
    /// An object's own lighting record (`lightmap_dynamic_*`).
    Dynamic,
    /// No lightmap: the structure's NULL record, or the fallback.
    Default,
}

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
pub(in crate::app::model_preview) enum H2LevelUse {
    /// A cluster's or an instance's part: the opaque layers with the
    /// lightmap layer at `Dx9Layer::Lightmap`, and the transparent layer.
    Structure,
    /// An object: the lightmap layer at `Dx9Layer::ObjectLightmap`.
    Object,
    /// A sky's part: render layer 15 alone (1-h2-level §4.3).
    Sky,
    /// A model's `hologram shader` laid over every section of an object in
    /// a hologram group (H2-HOLO): its template layer `hologram` alone,
    /// which only `render_hologram_group` draws (render layer 21).
    Hologram,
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
            // `sh prt` (render layer 5) after the lightmap: a model with
            // `PRT info` draws its PRT template layer there
            // (`rasterizer_visible_section_render` M `0x949950` →
            // `prt_setup_draw` M `0x6CC030`; F16 H2-MAT).
            Self::Object => &[
                Dx9Layer::Texaccum,
                Dx9Layer::LightAlbedo,
                Dx9Layer::ObjectLightmap,
                Dx9Layer::Prt,
                Dx9Layer::Environment,
                Dx9Layer::SelfIllumination,
                Dx9Layer::Overlay,
                Dx9Layer::Bloom,
                Dx9Layer::Transparent,
            ],
            Self::Sky => &[Dx9Layer::Transparent],
            // `render_hologram_group`'s last layer (render layer 21).
            Self::Hologram => &[Dx9Layer::Hologram],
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
    /// The pixel shader's constants declared under their own name
    /// (`float4 distortion_scale : register(C1);`): the translated stage
    /// keeps the name, so the draw fills it from that register (F16 H2-MAT).
    pub(in crate::app::model_preview) named: Vec<(String, u32)>,
    /// Stages whose bitmap's image follows a `bitmap index` animation
    /// ([`H2LevelFlipbook`]).
    pub(in crate::app::model_preview) flipbooks: Vec<H2LevelFlipbook>,
    /// The `bumpenv1..3` registers (c0–c2) the pass declares and never
    /// fills (no parameter of its own feeds them): the draw reads what is
    /// left in the pixel constant cache (`rasterizer_dx11.h`'s shadow bank,
    /// halo2_mcc_tool `sub_8D9FF0`, which writes only what changes), by then
    /// `render_water`'s bump turns (`sub_8D9FF0(0, …, 3)`). H2-TUNNEL: the
    /// pylon pond's ripples.
    pub(in crate::app::model_preview) carried_bumpenv: Vec<u32>,
}

/// A shader parameter's `bitmap index` animation, as MCC Sapien runs it
/// (`rasterizer_dx11_shader_submit_new.cpp`):
///
/// - the value (`sub_A80370` → `sub_A7D2C0`): the property's function at
///   the time over its period, wrapped unless the function is periodic (the
///   input every shader animation takes, `Dx9Animation::input`), stored in
///   the stage's index slot (parameter struct `+824`, copied to the stage by
///   `sub_A806E0`);
/// - the image (`sub_A7F050`, line 2155): 0 below 1, else `floor(fmod(value,
///   image count))` (`sub_5E58B0` rounds down): it steps, never blends.
///
/// Only where the template's parameter lets the compiler apply it
/// ([`super::passes::template_takes_animation`], the `index` flag).
#[derive(Clone)]
pub(in crate::app::model_preview) struct IndexAnimation {
    function: blam_tags::TagFunction,
    period: f32,
}

impl IndexAnimation {
    /// `name`'s `bitmap index` property in the shader, if the template takes
    /// it (with no template, as authored).
    pub(in crate::app::model_preview) fn read(shader: TagStruct<'_>, template: Option<TagStruct<'_>>, name: &str) -> Option<Self> {
        let parameter = shader.field("parameters").and_then(|f| f.as_block())?.iter().find(|p| p.read_string_id("name").as_deref() == Some(name))?;
        let property = parameter.field("animation properties").and_then(|f| f.as_block())?.iter().find(|p| p.read_enum_option("type").as_deref() == Some("bitmap index"))?;
        if let Some(template) = template
            && !super::passes::template_takes_animation(super::passes::template_parameter(template, name), "bitmap index")
        {
            return None;
        }
        let function = blam_sim::render::pass_animation_dx9::animation_function(&property)?;
        Some(Self { function, period: property.read_real("time period").unwrap_or(0.0) })
    }

    /// The value at `time` seconds.
    pub(in crate::app::model_preview) fn value(&self, time: f32) -> f32 {
        let input = if self.period > 0.0 {
            let input = time / self.period;
            if self.function.function_type() == blam_tags::tag_function::FunctionType::Periodic { input } else { input.rem_euclid(1.0) }
        } else {
            time
        };
        self.function.evaluate(input, 1.0)
    }

    /// The image of `count` bound at `time`.
    pub(in crate::app::model_preview) fn frame_at(&self, time: f32, count: usize) -> usize {
        index_frame(self.value(time), count)
    }
}

/// `sub_A7F050`'s image of `count` for an index value: 0 below 1 (and for
/// NaN), else `floor(fmod(value, count))`.
#[allow(clippy::neg_cmp_op_on_partial_ord, reason = "the negated compare is meant: NaN takes the other branch")]
pub(in crate::app::model_preview) fn index_frame(value: f32, count: usize) -> usize {
    if count == 0 || !(value >= 1.0) {
        return 0;
    }
    ((value % count as f32).floor() as usize).min(count - 1)
}

/// One stage's flipbook on the level path: every image of its bitmap (with
/// its stored levels) and the animation choosing among them.
#[derive(Clone)]
#[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
pub(in crate::app::model_preview) struct H2LevelFlipbook {
    pub(in crate::app::model_preview) slot: u32,
    pub(in crate::app::model_preview) frames: Vec<(Arc<Image>, Option<Arc<[Image]>>)>,
    pub(in crate::app::model_preview) animation: IndexAnimation,
}

/// A shader resolved for one use and lightmap mode.
#[derive(Clone, Default)]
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
pub(in crate::app::model_preview) fn is_object_lighting_extern(name: &str) -> bool {
    name.starts_with("LIGHTMAP object") || name == "GLOBAL lightmap shadow darkening"
}

/// The value externs a level draw fills itself: an object's lighting record
/// and the view's fog (`FOG …`, `rasterizer_get_color_extern` M `0x951B00`,
/// `rasterizer_get_value_extern` M `0x9525F0`).
pub(in crate::app::model_preview) fn is_runtime_extern(name: &str) -> bool {
    is_object_lighting_extern(name) || name.starts_with("FOG ")
}

/// The per-geometry planar fog pass (1-h2-level §5.4 C, 3-h2-carryover §2.3).
pub(in crate::app::model_preview) const FOG_PLANAR_PASS: &str = "shaders\\shader_passes\\fog\\fog_planar";

/// The fog pass's vertex stage, world classification (`fog_planar.vertex_
/// shader` `[tag]`): `oT0 = (P·c12, P·c16)`, `oT1 = (P·c14, P·c13)` with
/// `P = (position, 1)`; here `u_fog_rows` = c12, c16, c14, c13, and the
/// position the draw's placement of the vertex (bone 0).
pub(in crate::app::model_preview) fn fog_planar_stage_source() -> String {
    let prelude = blam_render::render::render_mesh::model_vertex_prelude(PASS_GLSL_VERSION);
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
pub(in crate::app::model_preview) struct H2ShadowLayers {
    pub(in crate::app::model_preview) generate: bool,
    pub(in crate::app::model_preview) apply: bool,
}

/// Resolves level shaders, each (path, use, mode) once.
pub(in crate::app::model_preview) struct H2LevelResolver {
    reader: TagReader,
    /// Each pass map and its stored levels (`h2_stored_mips`), by path and shape.
    images: HashMap<(String, SamplerKind), Option<H2Map>>,
    shaders: HashMap<(String, H2LevelUse, H2LightmapMode), Arc<H2LevelShader>>,
    /// Each shader's shadow layers, by lowercase path (G-H2b).
    shadow_layers: HashMap<String, H2ShadowLayers>,
}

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
        let kit = self.reader.source().loose_root().map(std::path::Path::to_path_buf).ok_or("not a loose kit: no pixel shader sources")?;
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
        let Some(kit) = self.reader.source().loose_root().map(std::path::Path::to_path_buf) else {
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
                let vertex = water_pool_static_stage(&self.reader, &pass.vertex_shader);
                match self.prepare(pass, layer, &directory, &cases, specular, &scales, vertex) {
                    Ok(mut level_pass) => {
                        level_pass.flipbooks = self.flipbooks(pass, &level_pass.pass, root, template.as_ref().map(|t| t.root()));
                        prepared.push(level_pass);
                    }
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

    /// `pass`'s stages whose bitmap parameter animates its `bitmap index`
    /// ([`IndexAnimation`]), with every image of the bitmap decoded as the
    /// stage's first is.
    fn flipbooks(&self, pass: &Dx9Pass, drawn: &Dx9DrawPass, shader: TagStruct<'_>, template: Option<TagStruct<'_>>) -> Vec<H2LevelFlipbook> {
        let mut out = Vec::new();
        for (slot, texture) in pass.textures.iter().enumerate() {
            let Dx9ParameterValue::Bitmap(path) = &texture.value else { continue };
            let Some(animation) = IndexAnimation::read(shader, template, &texture.parameter) else { continue };
            let Some(kind) = drawn.textures.iter().find(|unit| unit.slot == slot as u32).map(|unit| unit.kind) else { continue };
            let Ok(tag) = self.reader.load(path, "bitmap", *b"bitm") else { continue };
            let count = tag.root().field("bitmaps").and_then(|f| f.as_block()).map_or(0, |b| b.len());
            if count < 2 {
                continue;
            }
            #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
            let frames: Vec<(Arc<Image>, Option<Arc<[Image]>>)> = (0..count)
                .filter_map(|index| {
                    let image = Arc::new(decode_image(&self.reader, path, kind, index)?);
                    let mips = blam_sim::bitmaps::bitmap_stored::stored_levels(&image).unwrap_or_else(|| crate::app::model_preview::materials::bitmap_stored_levels_lazy(&self.reader, path, &tag, index, &image));
                    Some((image, Some(mips)))
                })
                .collect();
            if frames.len() == count {
                out.push(H2LevelFlipbook { slot: slot as u32, frames, animation });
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
        let vertex = vertex
            .or_else(|| world_lightmap_stage(&pass.vertex_shader).map(|(stage, source)| (stage, Arc::<str>::from(source))))
            .or_else(|| level_prt_stage(&pass.vertex_shader).map(|(stage, source)| (stage, Arc::<str>::from(source))));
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
        let mut drawn = prepare_draw_pass_stored(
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
        fill_shader_value_externs(&mut drawn.constants, &bindings, &pass.parameters, specular_brightness);
        let named = named_constant_registers(&psh);
        let carried_bumpenv = named
            .iter()
            .filter(|(name, register)| {
                matches!(name.as_str(), "bumpenv1" | "bumpenv2" | "bumpenv3")
                    && *register < 3
                    && !bindings.iter().any(|binding| binding.register == *register && pass.parameters.iter().any(|(parameter, _)| *parameter == binding.source))
            })
            .map(|(_, register)| *register)
            .collect();
        Ok(H2LevelPass { layer, pass: drawn, lightmap_slot, object_externs, extern_textures, named, flipbooks: Vec::new(), carried_bumpenv })
    }
}

/// A `.psh`'s constants declared by a name other than their register's
/// (`float4 distortion_scale : register(C1);` → `("distortion_scale", 1)`;
/// `float4 c1 : register(C1);` is left out): `shader_translate::h2` keeps
/// the declared name as the uniform's, so a draw that fills registers by
/// `cN` must route these by the table (F16 H2-MAT; the parse is
/// `games::halo2::water::named_registers`').
pub(in crate::app::model_preview) fn named_constant_registers(psh: &str) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = Vec::new();
    for line in psh.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some((declaration, binding)) = code.split_once(':') else { continue };
        let mut words = declaration.split_whitespace();
        let (Some(kind), Some(name), None) = (words.next(), words.next(), words.next()) else { continue };
        if !matches!(kind, "float" | "float2" | "float3" | "float4") {
            continue;
        }
        let Some(register) = binding.trim().strip_prefix("register(").and_then(|rest| rest.split(')').next()) else { continue };
        let Some(index) = register.strip_prefix(['c', 'C']).and_then(|n| n.parse::<u32>().ok()) else { continue };
        if name == format!("c{index}") || out.iter().any(|(known, _)| known == name) {
            continue;
        }
        out.push((name.to_owned(), index));
    }
    out
}

/// The value extern a pass reads off its own shader (F16 H2-MAT): `SHADER
/// lightmap specular brightness` (shader-pass extern 53), the shader's
/// `lightmap specular brightness`. `c_shader_submit_update_externs` (M
/// `0x919810`) asks `rasterizer_get_value_extern` (M `0x9525F0`), whose
/// case 21 returns `dword_1B9D364`, which the pass setup (M `0x915AC0`)
/// loads from the shader's `+100` (`lightmap specular brightness`, after
/// `+94` specular type and `+96` lightmap type). The shared constants
/// (`constants::extern_value`) answer it with the unknown extern's
/// `(0, 0, 0, 1)`, so every lightmap pass's `c1.a` read 1 (ten times
/// `cliff_walls`' 0.1): the glossy blotches on 05b's stone. Filled here
/// for the level's passes only (the object preview's GL path is left as it
/// is).
pub(in crate::app::model_preview) const SHADER_LIGHTMAP_SPECULAR_BRIGHTNESS: &str = "SHADER lightmap specular brightness";

/// Writes the shader's own value externs ([`SHADER_LIGHTMAP_SPECULAR_BRIGHTNESS`])
/// into `constants` at the components `bindings` bind them to.
pub(in crate::app::model_preview) fn fill_shader_value_externs(
    constants: &mut Vec<(u32, [f32; 4])>,
    bindings: &[blam_shade::translate::translate_halo2::ConstantBinding],
    parameters: &[(String, Dx9ParameterValue)],
    specular_brightness: f32,
) {
    for binding in bindings {
        let Some((_, Dx9ParameterValue::Extern(name))) = parameters.iter().find(|(parameter, _)| *parameter == binding.source) else { continue };
        if name != SHADER_LIGHTMAP_SPECULAR_BRIGHTNESS {
            continue;
        }
        let at = match constants.iter().position(|(register, _)| *register == binding.register) {
            Some(at) => at,
            None => {
                constants.push((binding.register, [0.0, 0.0, 0.0, 1.0]));
                constants.len() - 1
            }
        };
        for component in binding.components.chars() {
            let index = match component {
                'r' | 'x' => 0,
                'g' | 'y' => 1,
                'b' | 'z' => 2,
                _ => 3,
            };
            constants[at].1[index] = specular_brightness;
        }
    }
}

/// Each parameter's tiling: the shader's animation over the template's
/// default (`h2_bitmap_scale`'s rule in `resolve.rs`).
struct BitmapScales {
    /// The shader's own per-axis values, by parameter name.
    authored: HashMap<String, [Option<f32>; 2]>,
    /// The template's `bitmap scale`, by parameter name.
    defaults: HashMap<String, f32>,
}

impl BitmapScales {
    fn read(shader: TagStruct<'_>, template: Option<TagStruct<'_>>) -> Self {
        let mut authored = HashMap::new();
        if let Some(block) = shader.field("parameters").and_then(|f| f.as_block()) {
            for parameter in block.iter() {
                let Some(name) = parameter.read_string_id("name") else { continue };
                if authored.contains_key(&name) {
                    continue;
                }
                // Only what the template's parameter lets the compiler
                // apply (`passes::template_takes_animation`); without a
                // template, everything the shader authors.
                let takes = |property: &str| template.is_none_or(|t| super::passes::template_takes_animation(super::passes::template_parameter(t, &name), property));
                if let Some(axes) = scale_animation(&parameter, takes) {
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
/// function at rest (`h2_scale_animation`'s rule), of the property types
/// `takes` lets through.
fn scale_animation(parameter: &TagStruct<'_>, takes: impl Fn(&str) -> bool) -> Option<[Option<f32>; 2]> {
    let block = parameter.field("animation properties")?.as_block()?;
    let value_of = |kind: &str| {
        if !takes(kind) {
            return None;
        }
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
pub(in crate::app::model_preview) const WORLD_ATTRIBUTES: [&str; 3] = ["a_lightmap_texcoord", "a_incident_radiosity", "a_lightmap_color"];

/// Whether `vertex_shader` (a pass's reference) is a world lightmap stage,
/// and which: per-vertex or per-pixel.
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
pub(in crate::app::model_preview) fn world_lightmap_stage(vertex_shader: &str) -> Option<(Dx9VertexStage, String)> {
    let (per_vertex, twin) = world_lightmap_kind(vertex_shader)?;
    let stage = Dx9VertexStage::from_path(&twin).filter(|stage| stage.is_lightmap()).unwrap_or(Dx9VertexStage::Lightmap);
    Some((stage, world_stage_source(stage, per_vertex)))
}

/// A `water_pool` or `water_pool_static` pass's level stage (H2-TUNNEL,
/// 03b's pylon pond `park_pond` and pools `nm_nonrefrac_water`): the kit's
/// own vertex shader (classification 0, translated, reading the engine
/// bank), not the written-out [`Dx9VertexStage::Water`], which reads the
/// reflection at the screen position. Both kit shaders write `oT1 =
/// n·(n·(c7 − p))·c6.w − (c7 − p)`: the eye vector reflected about the
/// normal, in world units, so it moves with the eye, not with the view's
/// turn, and with the reflection stage clamped (its address state) reads
/// the map's edge. `water_pool`'s `oT2` is the screen projection of its
/// clip position (the frame copy, extern 20), `water_pool_static`'s the
/// mask over the surface's own texture coordinates (`c172`, `c18`). The
/// stage links turned in its bank (`shaders::level_pass_stages`). `None`
/// for any other vertex shader, or when the kit's cannot be read.
pub(in crate::app::model_preview) fn water_pool_static_stage(reader: &TagReader, vertex_shader: &str) -> Option<(Dx9VertexStage, Arc<str>)> {
    use super::decorator_stage::{decorator_vertex_source};
    use blam_sim::decorators::decorators_halo2::DecoratorSlot;
    let leaf = vertex_shader.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
    if !matches!(leaf.trim_end_matches(".vertex_shader"), "water_pool" | "water_pool_static") {
        return None;
    }
    decorator_vertex_source(reader, vertex_shader, DecoratorSlot::World).ok().map(|source| (Dx9VertexStage::Water, source))
}

/// A PRT pass's level stage (F16 H2-MAT): the GL preview's `prt` /
/// `prt_lightmap` stage, its cluster and weights read from the level
/// vertex's world-lightmap slots, which an object's dynamic stages never
/// read: the cluster and the first weight in `a_lightmap_texcoord`
/// (`TEXCOORD1`), the other three in `a_incident_radiosity` (`TEXCOORD2`),
/// as `level::model_vertex_bytes` packs them. `None` for any other vertex
/// shader.
pub(in crate::app::model_preview) fn level_prt_stage(vertex_shader: &str) -> Option<(Dx9VertexStage, String)> {
    let leaf = vertex_shader.rsplit(['\\', '/']).next()?;
    let stage = Dx9VertexStage::from_path(leaf).filter(|s| matches!(s, Dx9VertexStage::Prt | Dx9VertexStage::PrtDetail))?;
    let text = stage.source(PASS_GLSL_VERSION);
    if !text.contains("in float a_prt_cluster;") || !text.contains("in vec4 a_prt_weights;") {
        return None;
    }
    let text = text
        .replacen("in float a_prt_cluster;", "in vec2 a_lightmap_texcoord;", 1)
        .replacen("in vec4 a_prt_weights;", "in vec3 a_incident_radiosity;", 1)
        .replace("a_prt_cluster", "a_lightmap_texcoord.x")
        .replace("a_prt_weights", "vec4(a_lightmap_texcoord.y, a_incident_radiosity)");
    Some((stage, text))
}

/// `stage`'s GL text with the world outputs: per-pixel (`oT3` the lightmap
/// UV, `oD1` the incident radiosity) or per-vertex (`oT3` the incident
/// radiosity, `oD1` the bucket colour); `oD0` from `c[6]` either way.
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

    /// F16 H2-MAT: `SHADER lightmap specular brightness` takes the shader's
    /// value at the components bound to it; the control: a binding to any
    /// other extern keeps what the shared constants gave it.
    #[test]
    fn shader_specular_brightness_fills_its_binding() {
        use blam_shade::translate::translate_halo2::ConstantBinding;
        let bindings = [
            ConstantBinding { register: 1, components: "a".to_owned(), source: "lightmap_specular_brightness".to_owned() },
            ConstantBinding { register: 3, components: "rgb".to_owned(), source: "specular_color".to_owned() },
            ConstantBinding { register: 4, components: "rgb".to_owned(), source: "lightmap_specular_color".to_owned() },
        ];
        let parameters = vec![
            ("lightmap_specular_brightness".to_owned(), Dx9ParameterValue::Extern(SHADER_LIGHTMAP_SPECULAR_BRIGHTNESS.to_owned())),
            ("specular_color".to_owned(), Dx9ParameterValue::Color([0.38, 0.4, 0.44])),
            ("lightmap_specular_color".to_owned(), Dx9ParameterValue::Extern("LIGHTMAP object specular color".to_owned())),
        ];
        // What the shared constants give: the unknown extern's (0, 0, 0, 1).
        let mut constants = vec![(1, [0.0, 0.0, 0.0, 1.0]), (3, [0.38, 0.4, 0.44, 0.0]), (4, [0.5, 0.5, 0.5, 1.0])];
        fill_shader_value_externs(&mut constants, &bindings, &parameters, 0.1);
        assert_eq!(constants[0], (1, [0.0, 0.0, 0.0, 0.1]), "c1.a is the shader's brightness, its rgb untouched");
        assert_eq!(constants[1], (3, [0.38, 0.4, 0.44, 0.0]), "control: a colour parameter is untouched");
        assert_eq!(constants[2], (4, [0.5, 0.5, 0.5, 1.0]), "control: another extern is untouched");
    }

    /// F16 H2-MAT, the kit: 05b's `cliff_walls` (lightmap specular
    /// brightness 0.1) and `rock_a` (0) put their own brightness in the
    /// per-pixel lightmap pass's `c1.a` (`lightmap_tex_detail`'s `#const
    /// C1.a= $lightmap_specular_brightness`); the control, `temple_stone`
    /// (1, same template), reads 1 as before.
    #[test]
    fn kit_lightmap_passes_read_their_shaders_specular_brightness() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_lightmap_passes_read_their_shaders_specular_brightness: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&source);
        for (shader, brightness) in [
            ("scenarios\\shaders\\solo\\deltatemple\\cliff_walls", 0.1f32),
            ("scenarios\\shaders\\solo\\deltatemple\\rock_a", 0.0),
            ("scenarios\\shaders\\solo\\deltatemple\\temple_stone", 1.0),
        ] {
            let resolved = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
            let pass = resolved.passes.iter().find(|p| p.layer == Dx9Layer::Lightmap).unwrap_or_else(|| panic!("{shader}: no lightmap pass ({:?})", resolved.notes));
            let c1 = pass.pass.constants.iter().find(|(register, _)| *register == 1).unwrap_or_else(|| panic!("{shader}: no c1")).1;
            assert!((c1[3] - brightness).abs() < 1e-6, "{shader}: c1.a {} is not the shader's lightmap specular brightness {brightness}", c1[3]);
        }
    }

    /// F16 H2-MAT: a PRT pass's level stage reads the cluster and weights
    /// from the level vertex's world-lightmap slots (the GL stage's own
    /// inputs gone); the control: any other vertex shader has none.
    /// The kit, level path: coagulation's cave pool (`coag_water_pool`,
    /// water_pool_cube, its template's `bump_map` flagged `index`) resolves
    /// its transparent pass with a 17-image bump flipbook on stage 0 whose
    /// image moves with the time and holds at one time; `temple_stone` (no
    /// `bitmap index` authored) has none (the control). `index_frame`
    /// steps: 0 below 1, the floor of the value modulo the count.
    #[test]
    fn kit_level_flipbooks_follow_the_bitmap_index() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        assert_eq!((index_frame(0.5, 17), index_frame(1.0, 17), index_frame(16.6, 17), index_frame(17.0, 17), index_frame(f32::NAN, 17)), (0, 1, 16, 0, 0));
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_level_flipbooks_follow_the_bitmap_index: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&source);
        let pool = resolver.shader("scenarios\\shaders\\multi\\halo\\coagulation\\coag_water_pool", H2LevelUse::Structure, H2LightmapMode::PerPixel);
        let flipbook = pool.passes.iter().flat_map(|p| &p.flipbooks).next().unwrap_or_else(|| panic!("no flipbook ({:?})", pool.notes));
        assert_eq!(flipbook.slot, 0);
        assert_eq!(flipbook.frames.len(), 17);
        let count = flipbook.frames.len();
        let frames: Vec<usize> = (0..8).map(|k| flipbook.animation.frame_at(k as f32 * 0.06, count)).collect();
        eprintln!("NOTE coag_water_pool frames {frames:?}");
        assert!(frames.windows(2).any(|w| w[0] != w[1]), "{frames:?}");
        assert_eq!(flipbook.animation.frame_at(0.2, count), flipbook.animation.frame_at(0.2, count));
        let stone = resolver.shader("scenarios\\shaders\\solo\\deltatemple\\temple_stone", H2LevelUse::Structure, H2LightmapMode::PerPixel);
        assert!(!stone.passes.is_empty() && stone.passes.iter().all(|p| p.flipbooks.is_empty()));
    }

    /// F16 H2-ZANZ, the kit: zanzibar's beach (`tex_bump_detail_blend`)
    /// authors `bitmap scale x/y` 0.04 on `base_map`, whose template
    /// parameter sets no `bitmap animation flags`, so the compiler never
    /// applies it (`passes::template_takes_animation`): the texture pass's
    /// base row is the template's untiled 1 and nothing animates it. The
    /// control: `detail_map` and `secondary_detail_map` (flag `scale`) keep
    /// their own 128 × 64 and 32 × 16, animated as before.
    #[test]
    fn kit_template_flags_gate_the_shaders_bitmap_scales() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_template_flags_gate_the_shaders_bitmap_scales: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&source);
        let shader = "scenarios\\shaders\\multi\\zanzibar\\zanzibar_ground_beach";
        let resolved = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
        let pass = resolved.passes.iter().find(|p| p.layer == Dx9Layer::Texaccum).unwrap_or_else(|| panic!("{shader}: no texture pass ({:?})", resolved.notes));
        // `detail_blend_texture_zwrite`: base_map in row 0, detail_map 1, secondary_detail_map 2.
        let rows = pass.pass.texture_rows;
        assert_eq!(&rows[0][..2], &[1.0, 1.0], "base_map: the template's scale, not the shader's 0.04");
        assert_eq!(&rows[1][..2], &[128.0, 64.0], "control: detail_map keeps its own");
        assert_eq!(&rows[2][..2], &[32.0, 16.0], "control: secondary_detail_map keeps its own");
        let animated: Vec<usize> = pass.pass.animated_rows.iter().map(|row| row.register).collect();
        assert!(!animated.contains(&0), "base_map's refused animations drive no row: {animated:?}");
        assert!(animated.contains(&1) && animated.contains(&2), "control: the detail maps' rows still animate: {animated:?}");
    }

    /// F16 H2-MAT: constants declared by their own name route by register
    /// (each once, as every `#case` repeats them); the control: `cN`, the
    /// samplers and the textures are left out.
    #[test]
    fn named_constants_map_to_their_registers() {
        let psh = "DX11_sampler2D(0);\nfloat4 bumpenv : register(C0);    // .r=m00\nfloat4 c1 : register(C1);\nfloat4 distortion_scale : register(C1);\nfloat4 zwriteout : register(c16);\nTexture2D s0tex : register(t0);\nfloat4 bumpenv : register(C0);\n";
        assert_eq!(named_constant_registers(psh), vec![("bumpenv".to_owned(), 0), ("distortion_scale".to_owned(), 1), ("zwriteout".to_owned(), 16)]);
    }

    #[test]
    fn prt_passes_take_a_level_stage() {
        let (stage, text) = level_prt_stage("rasterizer\\vertex_shaders_dx9\\prt").expect("prt has a level stage");
        assert_eq!(stage, Dx9VertexStage::Prt);
        assert!(text.contains("in vec2 a_lightmap_texcoord;") && text.contains("in vec3 a_incident_radiosity;"));
        assert!(!text.contains("a_prt_cluster") && !text.contains("a_prt_weights"), "the GL inputs are gone");
        assert!(text.contains("int(a_lightmap_texcoord.x + 0.5)") && text.contains("vec4(a_lightmap_texcoord.y, a_incident_radiosity)"));
        assert_eq!(level_prt_stage("PRT_LIGHTMAP").map(|(s, _)| s), Some(Dx9VertexStage::PrtDetail));
        assert!(level_prt_stage("rasterizer\\vertex_shaders_dx9\\lightmap_dynamic_tex_detail").is_none());
        assert!(H2LevelUse::Object.layers().contains(&Dx9Layer::Prt) && !H2LevelUse::Structure.layers().contains(&Dx9Layer::Prt));
    }

    /// F16 H2-MAT, the kit: 05b's gondola (`prt_simple`) resolves an object
    /// `sh prt` pass through its level stage, and that stage links on the
    /// level path; the control: the structure use resolves no PRT pass.
    #[test]
    fn kit_gondola_resolves_a_prt_pass() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_gondola_resolves_a_prt_pass: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&source);
        let shader = "scenarios\\objects\\solo\\deltatemple\\gondola\\shaders\\gondola_wall";
        let object = resolver.shader(shader, H2LevelUse::Object, H2LightmapMode::Dynamic);
        let prt: Vec<&H2LevelPass> = object.passes.iter().filter(|p| p.layer == Dx9Layer::Prt).collect();
        assert!(!prt.is_empty(), "no PRT pass: {:?}", object.notes);
        for pass in &prt {
            assert!(pass.pass.vertex_source.as_deref().is_some_and(|s| s.contains("vec4(a_lightmap_texcoord.y, a_incident_radiosity)")));
            crate::app::model_preview::next::games::halo2::shaders::level_pass_stages(&pass.pass).expect("the level PRT stage links");
        }
        let structure = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
        assert!(!structure.passes.iter().any(|p| p.layer == Dx9Layer::Prt));
    }

    /// H2-TUNNEL (03b's pylon pools, earthcity_4 cluster 195), the kit:
    /// `nm_nonrefrac_water` (`water_pool_static`) draws through the kit's own
    /// vertex shader, which reflects the eye vector about the normal in the
    /// world (`c[7]` the eye, `c[6].w` the scale) and places the mask by the
    /// texture coordinates (`c[172]`, `c[18]`), and that stage links on the
    /// level path. The control: the written-out `Water` stage reads both at
    /// the screen position (`gl_Position.xy / gl_Position.w`), so its
    /// reflection turned with the view. The pass's address states come
    /// through per stage: the reflection (stage 1) clamped, the bump, mask
    /// and fresnel wrapped.
    #[test]
    fn kit_pool_water_reads_its_own_vertex_shader_and_address_states() {
        use blam_sim::render_methods::render_state_dx9::Dx9Address;
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_pool_water_reads_its_own_vertex_shader_and_address_states: kit skipped (no Halo 2 kit)");
            return;
        };
        let written = Dx9VertexStage::Water.source("#version 330\n");
        assert!(written.contains("gl_Position.xy / gl_Position.w"), "the control reads the screen position");
        let mut resolver = H2LevelResolver::new(&source);
        let shader = "scenarios\\shaders\\solo\\earthcity\\new_mombassa\\nm_nonrefrac_water";
        let water = resolver.shader(shader, H2LevelUse::Structure, H2LightmapMode::PerPixel);
        let pass = water.passes.iter().find(|p| p.layer == Dx9Layer::Transparent).unwrap_or_else(|| panic!("no transparent pass: {:?}", water.notes));
        let vertex = "rasterizer\\vertex_shaders_dx9\\water_pool_static";
        let direct = super::super::decorator_stage::decorator_vertex_source(&resolver.reader, vertex, blam_sim::decorators::decorators_halo2::DecoratorSlot::World);
        assert!(direct.is_ok(), "the kit's stage translates: {direct:?}");
        let translated = pass.pass.vertex_source.as_deref().unwrap_or_else(|| panic!("the kit's stage is carried ({:?})", pass.pass.stage));
        assert!(translated.contains("c[7]") && !translated.contains("gl_Position.xy / gl_Position.w"), "{translated}");
        crate::app::model_preview::next::games::halo2::shaders::level_pass_stages(&pass.pass).expect("the pool's stage links");
        let (wrap, clamp) = ([Dx9Address::Wrap; 3], [Dx9Address::Clamp; 3]);
        let addresses: Vec<(u32, Option<[Dx9Address; 3]>)> = pass.pass.textures.iter().map(|unit| (unit.slot, unit.address)).collect();
        assert_eq!(addresses, vec![(0, Some(wrap)), (1, Some(clamp)), (2, Some(wrap)), (3, Some(wrap))]);
        // `park_pond` (`water_pool`, the pylons' pond): the same stage, its
        // refraction the frame copy read at the screen projection, linked
        // turned in its bank (the reflection read by the world reflect).
        let pond = resolver.shader("scenarios\\shaders\\solo\\earthcity\\park_pond", H2LevelUse::Structure, H2LightmapMode::PerPixel);
        let pond = pond.passes.iter().find(|p| p.layer == Dx9Layer::Transparent).unwrap_or_else(|| panic!("no transparent pass: {:?}", pond.notes));
        assert!(pond.pass.vertex_source.as_deref().is_some_and(|s| s.contains("c[7]")), "park_pond carries the kit's stage");
        // Its `bumpenv1..3` (c0–c2) have no parameter of the pass: the draw
        // reads `render_water`'s turns from the constant cache. The control:
        // a plain structure shader leaves none to it.
        assert_eq!(pond.carried_bumpenv, vec![0, 1, 2]);
        assert_eq!(pass.carried_bumpenv, vec![0, 1, 2], "nm_nonrefrac_water's too");
        let stone = resolver.shader("scenarios\\shaders\\solo\\deltatemple\\temple_stone", H2LevelUse::Structure, H2LightmapMode::PerPixel);
        assert!(!stone.passes.is_empty() && stone.passes.iter().all(|p| p.carried_bumpenv.is_empty()));
        {
            assert!(crate::app::model_preview::next::games::halo2::shaders::level_bank_is_turned(&pond.pass));
            crate::app::model_preview::next::games::halo2::shaders::level_pass_stages(&pond.pass).expect("the pond's stage links");
        }
    }

    /// F15 H2-BRIDGE (05a's bridge, "too bright"), the kit: what the game
    /// defines of the bridge's two object passes. `prt_simple`'s vertex
    /// shader scales the transfer by `PRT_SCALE` = `c[18 + 3].x`, the
    /// pass's `vs constants[2]` (`prt_diffuse_scale`, bank Cn, register 3,
    /// mask `x (value)`), which `delta_bridge` sets to 0.6. Control: the
    /// template's and the pass's default is 1. `default_texture_zwrite`'s
    /// texaccum is `2 · base · detail · diffuse_color`, so both maps must
    /// decode (a unit without its image draws white): the base map's
    /// stored DXT5 colour averages (0.338, 0.327, 0.292) and the detail map
    /// (`metal_crackle`, DXT1) about 0.5. Control: white reads 1.
    #[test]
    fn kit_05a_bridge_passes_carry_the_shaders_values() {
        use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_05a_bridge_passes_carry_the_shaders_values: kit skipped (no Halo 2 kit)");
            return;
        };
        let mut resolver = H2LevelResolver::new(&source);
        let shader = "scenarios\\objects\\solo\\deltatemple\\bridge\\shaders\\delta_bridge";
        let object = resolver.shader(shader, H2LevelUse::Object, H2LightmapMode::Dynamic);
        eprintln!("delta_bridge layers {:?} notes {:?}", object.passes.iter().map(|p| p.layer).collect::<Vec<_>>(), object.notes);
        let prt = object.passes.iter().find(|p| p.layer == Dx9Layer::Prt).expect("a PRT pass");
        eprintln!("prt rows {:?} constants {:?}", prt.pass.texture_rows, prt.pass.constants);
        for unit in &prt.pass.textures {
            let what = match &unit.source {
                Dx9TextureSource::Image(Some(image)) => match &**image {
                    blam_sim::bitmaps::bitmap_images::Image::Cube { size, faces } => {
                        let texels = faces.iter().map(|f| f.len() / 4).sum::<usize>().max(1);
                        let sum: [f32; 4] = std::array::from_fn(|c| faces.iter().flat_map(|f| f.as_chunks::<4>().0.iter().map(move |t| f32::from(t[c]))).sum::<f32>() / texels as f32 / 255.0);
                        format!("cube {size} mean {sum:?}")
                    }
                    blam_sim::bitmaps::bitmap_images::Image::Flat(flat) => format!("flat {}x{}", flat.width, flat.height),
                    blam_sim::bitmaps::bitmap_images::Image::Volume { .. } => "volume".to_owned(),
                },
                other => format!("{other:?}"),
            };
            eprintln!("prt unit {} {:?}: {what}", unit.slot, unit.kind);
        }
        assert!((prt.pass.texture_rows[3][0] - 0.6).abs() < 1e-6, "PRT_SCALE is the shader's prt_diffuse_scale: {:?}", prt.pass.texture_rows[3]);
        assert!((prt.pass.texture_rows[3][0] - 1.0).abs() > 0.1, "control: not the template's default");
        let mean = |image: &blam_sim::bitmaps::bitmap_images::Image| -> [f32; 3] {
            let blam_sim::bitmaps::bitmap_images::Image::Flat(flat) = image else { panic!("a 2D map") };
            let texels = flat.rgba.len() / 4;
            std::array::from_fn(|c| flat.rgba.as_chunks::<4>().0.iter().map(|t| f32::from(t[c])).sum::<f32>() / texels as f32 / 255.0)
        };
        let texaccum = object.passes.iter().find(|p| p.layer == Dx9Layer::Texaccum).expect("a texaccum pass");
        eprintln!("texaccum stage {:?} rows {:?} constants {:?}", texaccum.pass.stage, texaccum.pass.texture_rows, texaccum.pass.constants);
        let means: Vec<[f32; 3]> = texaccum
            .pass
            .textures
            .iter()
            .map(|unit| match &unit.source {
                Dx9TextureSource::Image(Some(image)) => mean(image),
                other => panic!("texaccum unit {} has no image: {other:?}", unit.slot),
            })
            .collect();
        eprintln!("texaccum unit means {means:?}");
        let [base, detail] = means[..] else { panic!("two units: {means:?}") };
        for (got, want) in base.iter().zip([0.338, 0.327, 0.292]) {
            assert!((got - want).abs() < 0.03, "base map {base:?}");
        }
        assert!(detail.iter().all(|c| (c - 0.5).abs() < 0.06), "detail map {detail:?}");
        assert!(detail.iter().all(|c| (c - 1.0).abs() > 0.3), "control: not a white placeholder");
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
