//! Halo 4's object frame on the wgpu renderer: the GL preview's gen3 pipeline
//! with Halo 4's hooks (`h4::render::H4Game`) as a [`FrameDesc`], and the
//! object preview's model built into a [`Scene`] of [`H4Material`]s, so the
//! GL preview is its pixel oracle (as B-5's Halo 3 and R-B's Reach object
//! frames).
//!
//! The stages are Halo 3's object frame (albedo, static lighting,
//! transparents) with Halo 4's entries, `opaque_alpha_blend`'s fringe after
//! the transparents [inferred order: the GL preview sorts the fringe among
//! the blended parts; a model whose fringe and blended parts overlap would
//! differ], and Halo 4's composite in place of Halo 3's:
//!
//! - **composite** (`H4Game::draw_composite`, `h4/shaders/composite.frag`,
//!   `final_composite_shared.fxh`): the accumulation × 8
//!   (`H4_DARK_MULTIPLIER`) plus the bloom (black: the gate's look has no
//!   bloom), the filmic curve at the preview's camera fx
//!   (`h4_filmic_params(H4_FILMIC_CURVE)`), `sqrt`, then the colour grading
//!   lookup (`globals\defaults\default`'s 16-cube, level 0, its texel centres
//!   by `h4_grading_scale_offset`; white where there is none, as the GL
//!   preview's `white_volume`). Alpha is 1 wherever the object laid depth,
//!   else the accumulation's. Laid premultiplied over the background. A
//!   full-screen stage binds only targets, and the lookup is a texture, so
//!   the composite is a material on the screen quad (H2-B's `screen_quad`),
//!   drawn by a stage selecting [`DrawableTags::SCREEN`].
//!
//! The GL steps past the plain look ([`H4ObjectFeatures`], SW-H4), each
//! added by [`H4ObjectScene::frame_desc`] where the GL preview runs it:
//!
//! - **self shadow** (`H4Game::self_shadow`, between the albedo and the
//!   static lighting): `super::object_shadow`, its mask read by the lit
//!   passes;
//! - **object lights** (`H4Game::screen_lights`, after the static lighting):
//!   the attached `light`s and `cheap_light`s, `super::object_lights`;
//! - **bloom** (`H4Game::bloom`, after everything that lights the scene):
//!   `super::object_bloom`, added by the composite;
//! - **shield** (`H4Game::draw_shield`, after the transparents):
//!   `super::object_shield` (SW-H4b);
//! - **particles** (the gen3 sprite steps' `Gen3Sprite::System`, after the
//!   shield): `super::object_effects` (SW-H4b);
//! - **active camo** (`H4Game::draw_camo`, after the composite): the
//!   `active_camo` entries ([`super::materials::CAMO`]) over a copy of the
//!   picture, `super::object_camo` (SW-H4b); fully transparent, the object
//!   itself draws nothing ([`H4ObjectScene::visible`] leaves it out).
//! - **light volumes and point-to-point tracers** (`H4Game::draw_own_sprite`'s
//!   `Gen3Sprite::Volume` and `Gen3Sprite::Tracer`): through their own
//!   materials' passes, in the particle stage among the particles,
//!   `super::object_strips` (S2-H4).
//! - **trailing tracers** and **lens flares**: `super::object_tracers`,
//!   `super::object_flares` (OF-H4).
//! - **holograms** (`RenderHolograms`: `after_albedo` → `generate_holograms`
//!   right after the albedo, `blended` → `composite_holograms` among the
//!   transparents): `super::object_holograms` (S4-H4). A hologram part is in
//!   the object's mesh with no sort point; only the hologram stages ask its
//!   material's entries.
//!
//! Not ported (the GL steps still missing; each named in notes-s2-h4.md):
//! gen3 cheap emitters and strips on the object; under full camo with no
//! lit base the GL preview draws the holograms as camo (`H4Game::split`),
//! which this frame does not (they are left out).

use crate::app::model_preview::h4::effects::light_volumes::H4LightVolume as _;
use std::collections::HashMap;
use std::sync::Arc;

use blam_tags::bitmap::SubresourceOrder;

use super::bloom::{H4BloomChain, H4BloomSettings, bloom_result, bloom_targets};
use super::materials::{ALBEDO_DECAL, FRINGE, H4_SKINNED_STRIDE, H4Material, H4ObjectValues, LIT, h4_skinned_layout, tangent_sign};
use super::object_bloom::{H4BloomCurve, OBJECT_BLOOM, h4_object_bloom_chain};
use super::object_camo::{H4ObjectCamo, H4ObjectLevel, camo_globals, camo_target};
use super::object_effects::{H4ObjectParticles, object_particle_stage};
use super::object_flares::{FLARE_STAGE, H4ObjectFlares, add_flares};
use super::object_holograms::{H4ObjectHolograms, hologram_targets};
use super::object_lights::{H4ObjectLights, lights_stage};
use super::object_shadow::{H4SelfShadow, SHADOWED_LIGHTMAP_SCALE, self_shadow_targets};
use super::object_shield::{H4ObjectShield, shield_stage, shows_shield};
use super::object_strips::H4ObjectStrips;
use super::object_tracers::H4ObjectTrails;
use super::shaders::H4Shaders;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::models::models::RenderModelVertex;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use blam_render::rasterizer::hlsl_constant_mapping_gen3::HALF_LENS;
use blam_render::rasterizer::hlsl_constant_mapping_gen3::camera_to_world;
use blam_render::rasterizer::hlsl_constant_mapping_gen3::view_projection;
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::h4::grading::h4_grading_scale_offset;
use crate::app::model_preview::h4::lighting::{H4_DARK_MULTIPLIER, H4_FILMIC_CURVE, h4_filmic_params, h4_frame_values};
use crate::app::model_preview::h4::matrices::h4_hologram_node;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::objects::cloth::ClothPatch;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo2::screen::{screen_instance, screen_layout, screen_quad};
use crate::app::model_preview::next::games::halo3::object_frame::{composite_state, halo3_object_frame};
use blam_render::render_methods::render_method_submit_reach::NodeMaps;
use blam_render::render::views::object_view_reach::split_by_node_maps;
use crate::app::model_preview::next::host::object_view::FramePass;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::TextureKind;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::SortPoint;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetSet;
use blam_shade::interface::{
    Attribute, SamplerBinding, TextureBinding, TextureKind as InterfaceTextureKind, UniformBlock, ValueType, WgpuInterface, sampler_binding,
    texture_binding,
};
use crate::core::source::TagSource;

/// The node slots `vs_model_skinning_matrices` holds when no pass reads it:
/// `float4 [70][3]`.
const DEFAULT_NODE_SLOTS: usize = 70;

/// The composite's entry, drawn by the frame's last stage on the screen quad.
pub const COMPOSITE: EntryName = EntryName("halo4_composite");

/// The block the composite's vertex stage reads: one row (its depth).
const COMPOSITE_BLOCK: usize = 16;

/// What Halo 4's composite reads.
#[derive(Debug, Clone, PartialEq)]
pub struct H4CompositeSettings {
    /// `SetFilmicToneCurveParameters`' five constants.
    pub filmic: [f32; 5],
    pub dark_multiplier: f32,
    pub view_scale: f32,
    /// Where the lookup's texel centres lie (`h4_grading_scale_offset`).
    pub grading_scale: [f32; 3],
    pub grading_offset: [f32; 3],
    /// The bloom's high-resolution scale ([`super::bloom::H4BloomSettings::resolution_scaled`]).
    pub bloom_resolution_scaled: bool,
}

impl H4CompositeSettings {
    /// At the preview's camera fx, `screen`'s lens, and a lookup of
    /// `grading` texels a side (`None`: no lookup, scale 1, offset 0).
    pub fn new(screen: &Gen3ScreenSettings, grading: Option<[usize; 3]>) -> Self {
        let (grading_scale, grading_offset) = grading.map_or(([1.0; 3], [0.0; 3]), h4_grading_scale_offset);
        Self {
            filmic: h4_filmic_params(H4_FILMIC_CURVE, false),
            dark_multiplier: H4_DARK_MULTIPLIER,
            view_scale: screen.view_scale(HALF_LENS),
            grading_scale,
            grading_offset,
            bloom_resolution_scaled: true,
        }
    }

    /// These settings as `game` draws them. Halo 2 Anniversary
    /// multiplayer sets one vector per lookup, `((N−1)/N, weight)`, with no
    /// half-texel offset (`SetColorGradingParameters`, H2AMP MCC Sapien
    /// 0x140C47F90, halo2a_tag_test 0x1408BAC90), and its `final_composite`
    /// samples `color · scale` alone where Halo 4's adds
    /// `ps_color_grading_half_texel_offset`; its bloom has no resolution
    /// scale.
    pub fn for_engine(self, game: crate::core::game::GameId) -> Self {
        if game != crate::core::game::GameId::Halo2Amp {
            return self;
        }
        Self { grading_offset: [0.0; 3], bloom_resolution_scaled: false, ..self }
    }
}

/// `value` as a WGSL float literal that reads back the same `f32`.
fn literal(value: f32) -> String {
    if value.is_finite() { format!("{value:?}") } else { "0.0".to_owned() }
}

fn vec3(values: [f32; 3]) -> String {
    format!("vec3<f32>({}, {}, {})", literal(values[0]), literal(values[1]), literal(values[2]))
}

/// The composite's vertex stage: the screen quad's corner `c` at
/// `(2c.x − 1, 1 − 2c.y)`, at the depth the block's first lane holds.
pub fn composite_vertex_stage() -> ShaderStage {
    let source = r#"
struct CompositeBlock {
    misc: vec4<f32>,
}
@group(0) @binding(0) var<uniform> block: CompositeBlock;

@vertex
fn vs_h4_composite(@location(0) corner: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(2.0 * corner.x - 1.0, 1.0 - 2.0 * corner.y, block.misc.x, 1.0);
}
"#;
    ShaderStage { label: "halo4 composite vertex", source: StageSource::Wgsl(Arc::from(source)), entry: "vs_h4_composite".to_owned() }
}

/// Halo 4's composite fragment stage for `settings` (see the module doc),
/// its constants written in, reading the accumulation and depth at the
/// texel the GL preview samples at its centre. Depth is reversed here
/// (cleared to 0), so "drawn" is depth above 0 where GL's is below 1.
#[cfg(test)]
pub fn composite_fragment_stage(settings: &H4CompositeSettings) -> ShaderStage {
    composite_fragment(settings, false)
}

/// [`composite_fragment_stage`], with the bloom (texture 3, bilinear, read
/// at the composite's coordinate: the GL preview's `texture(bloom, place)`)
/// added unscaled to the accumulation × 8 when `bloom` (the level frame,
/// [`H4Composite::with_bloom`]).
fn composite_fragment(settings: &H4CompositeSettings, bloom: bool) -> ShaderStage {
    let [f0, f1, f2, f3, f4] = settings.filmic.map(literal);
    let (bloom_bindings, bloom_term) = if bloom {
        (
            format!(
                "@group(1) @binding({}) var bloom: texture_2d<f32>;\n@group(1) @binding({}) var bloom_sampler: sampler;\n",
                texture_binding(3),
                sampler_binding(3)
            ),
            " + textureSampleLevel(bloom, bloom_sampler, place, 0.0).rgb",
        )
    } else {
        (String::new(), "")
    };
    let source = format!(
        r#"
@group(1) @binding({accumulation}) var accumulation: texture_2d<f32>;
@group(1) @binding({accumulation_sampler}) var accumulation_sampler: sampler;
@group(1) @binding({depth}) var scene_depth: texture_2d<f32>;
@group(1) @binding({depth_sampler}) var depth_sampler: sampler;
@group(1) @binding({grading}) var grading: texture_3d<f32>;
@group(1) @binding({grading_sampler}) var grading_sampler: sampler;
{bloom_bindings}
@fragment
fn fs_h4_composite(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let size = vec2<f32>(textureDimensions(accumulation));
    var place = frag.xy / size;
    place = (place - vec2<f32>(0.5)) * {view_scale} + vec2<f32>(0.5);
    let texel = clamp(vec2<i32>(floor(place * size)), vec2<i32>(0), vec2<i32>(size) - vec2<i32>(1));
    var accumulated = textureLoad(accumulation, texel, 0);
    if (place.x < 0.0 || place.x > 1.0 || place.y < 0.0 || place.y > 1.0) {{
        accumulated = vec4<f32>(0.0);
    }}
    // The object frame has no bloom (the GL preview binds black).
    var combined = max(accumulated.rgb, vec3<f32>(0.0)) * {dark}{bloom_term};
    combined = combined * (combined * {f0} + {f1}) / (combined * (combined * {f2} + {f3}) + {f4});
    let encoded = sqrt(max(combined, vec3<f32>(0.0)));
    let graded = textureSampleLevel(grading, grading_sampler, encoded * {scale} + {offset}, 0.0).rgb;
    let drawn = textureLoad(scene_depth, texel, 0).r > 0.0;
    return vec4<f32>(graded, select(accumulated.a, 1.0, drawn));
}}
"#,
        accumulation = texture_binding(0),
        accumulation_sampler = sampler_binding(0),
        depth = texture_binding(1),
        depth_sampler = sampler_binding(1),
        grading = texture_binding(2),
        grading_sampler = sampler_binding(2),
        view_scale = literal(settings.view_scale),
        dark = literal(settings.dark_multiplier),
        scale = vec3(settings.grading_scale),
        offset = vec3(settings.grading_offset),
    );
    ShaderStage { label: if bloom { "halo4 bloomed composite" } else { "halo4 composite" }, source: StageSource::Wgsl(Arc::from(source)), entry: "fs_h4_composite".to_owned() }
}

/// The composite pass's interface: the block, the three textures (the
/// accumulation, the depth, the lookup) each with its own sampler, the
/// corner at location 0.
#[cfg(test)]
fn composite_interface() -> WgpuInterface {
    composite_interface_with(false)
}

/// The interface, with the bloom as a fourth texture when `bloom`.
fn composite_interface_with(bloom: bool) -> WgpuInterface {
    let kinds = [InterfaceTextureKind::D2, InterfaceTextureKind::D2, InterfaceTextureKind::D3, InterfaceTextureKind::D2];
    let names = ["accumulation", "scene_depth", "grading", "bloom"];
    let count = if bloom { 4u32 } else { 3 };
    WgpuInterface {
        block: Some(UniformBlock { size: COMPOSITE_BLOCK as u32, members: Vec::new() }),
        textures: (0..count)
            .map(|k| TextureBinding { name: names[k as usize].to_owned(), kind: kinds[k as usize], binding: texture_binding(k), sampler_slot: k })
            .collect(),
        samplers: (0..count).map(|k| SamplerBinding { slot: k, binding: sampler_binding(k) }).collect(),
        buffers: Vec::new(),
        attributes: vec![Attribute { semantic: "POSITION0".to_owned(), location: 0, ty: ValueType::Vec2 }],
        varyings: Vec::new(),
    }
}

/// The lookup as the GL preview uploads it (`upload_image_linear`, linear
/// texels, one level read): its RGBA8 texels, or one white texel where
/// there is none (`white_volume`).
struct GradingSource {
    image: Option<Arc<Image>>,
}

impl TextureSource for GradingSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        let (width, height, depth, mut bytes) = match self.image.as_deref() {
            Some(Image::Volume { width, height, depth, rgba }) => (*width as u32, *height as u32, *depth as u32, rgba.to_vec()),
            Some(_) => return Err("the colour grading lookup is not a volume".to_owned()),
            None => (1, 1, 1, vec![255; 4]),
        };
        // The bitmap's stored levels, as GL's upload takes them (the game
        // never generates a chain): level after level, each a whole volume.
        let mut mips = 1;
        if let Some(image) = self.image.as_deref()
            && let Some(levels) = blam_render::rasterizer::rasterizer_textures::upload_levels(image, None)
        {
            for level in levels.iter() {
                let Image::Volume { rgba, .. } = level else { break };
                bytes.extend_from_slice(rgba);
                mips += 1;
            }
        }
        Ok(OwnedTexture::Raw { format: wgpu::TextureFormat::Rgba8Unorm, kind: TextureKind::D3(depth), width, height, mips, order: SubresourceOrder::ChainMajor, bytes })
    }
}

/// The lookup's sampler: `SetColorGradingParameters`' sampler 8, bilinear,
/// clamped.
const GRADING_SAMPLER: SamplerState = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };

/// The lookup as a texture (the composite's and the bloom curve's: one
/// cache key per image).
pub fn grading_texture(grading: Option<Arc<Image>>) -> MaterialTexture {
    let key = TextureKey::new(&format!("<halo4 grading {:x}>", grading.as_ref().map_or(0, |image| Arc::as_ptr(image) as usize)), 0);
    MaterialTexture { key, sampler: GRADING_SAMPLER, source: Arc::new(GradingSource { image: grading }) }
}

/// Halo 4's composite as a material on the screen quad.
pub struct H4Composite {
    vertex: ShaderStage,
    fragment: ShaderStage,
    pass: PassRef,
    textures: Vec<MaterialTexture>,
}

impl H4Composite {
    /// The composite for `settings`, its lookup `grading` (the preview's
    /// `H4Features::color_grading` image).
    pub fn new(settings: &H4CompositeSettings, grading: Option<Arc<Image>>) -> Self {
        Self::make(settings, grading, None)
    }

    /// The level frame's composite: [`Self::new`] adding the bloom chain's
    /// result, frame target `bloom` (`super::bloom::bloom_result`).
    pub fn with_bloom(settings: &H4CompositeSettings, grading: Option<Arc<Image>>, bloom: TargetRef) -> Self {
        Self::make(settings, grading, Some(bloom))
    }

    fn make(settings: &H4CompositeSettings, grading: Option<Arc<Image>>, bloom: Option<TargetRef>) -> Self {
        let vertex = composite_vertex_stage();
        let fragment = composite_fragment(settings, bloom.is_some());
        let pass = PassRef {
            vertex: vertex.id(),
            fragment: Some(fragment.id()),
            layout: screen_layout().id(),
            interface: Some(Arc::new(composite_interface_with(bloom.is_some()))),
            state: composite_state(),
        };
        let mut textures = vec![
            MaterialTexture::frame(TargetRef::Hdr, SamplerState::point_clamp()),
            MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()),
            grading_texture(grading),
        ];
        if let Some(bloom) = bloom {
            // The bloom surfaces are sampled linear and clamped.
            textures.push(MaterialTexture::frame(bloom, GRADING_SAMPLER));
        }
        Self { vertex, fragment, pass, textures }
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        cache.register(self.vertex.clone());
        cache.register(self.fragment.clone());
    }
}

impl MaterialPasses for H4Composite {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == COMPOSITE).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == COMPOSITE { self.textures.clone() } else { Vec::new() }
    }

    /// The whole block: the quad at the far plane (reversed depth's 0).
    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        let _ = draw;
        (entry == COMPOSITE).then(|| vec![0; COMPOSITE_BLOCK])
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// Halo 4's object frame: Halo 3's albedo, static lighting and transparents
/// stages with Halo 4's entries, the fringe, and the composite drawn on the
/// screen quad onto the LDR target over `background`.
pub fn h4_object_frame(background: [f32; 3]) -> FrameDesc {
    // Halo 3's composite stage is replaced below; its shader id is unused.
    let mut frame = halo3_object_frame(ShaderId(0), background);
    let mut fringe = None;
    for stage in &mut frame.stages {
        match stage.name {
            "static lighting" | "transparents" => stage.entry = LIT,
            "composite" => {
                let [r, g, b] = background.map(f64::from);
                *stage = StageDesc {
                    name: "composite",
                    kind: StageKind::Draw,
                    targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: Vec::new() },
                    clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: None, stencil: None }),
                    select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
                    entry: COMPOSITE,
                    order: DrawOrder::StateSorted,
                    ..StageDesc::default()
                };
            }
            _ => {}
        }
        if stage.name == "transparents" {
            fringe = Some(StageDesc { name: "fringe", entry: FRINGE, select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::Opaque }, ..stage.clone() });
        }
    }
    if let (Some(fringe), Some(at)) = (fringe, frame.stages.iter().position(|stage| stage.name == "transparents")) {
        frame.stages.insert(at + 1, fringe);
    }
    insert_after(&mut frame.stages, "albedo", vec![albedo_decal_stage()]);
    frame
}

/// `c_object_renderer::render_albedo_decals` (H2AMP M `0x1408F2810`, Halo 4
/// M `0x1408F50D0`), the last thing `c_player_view::render_albedo` draws:
/// each decal part's [`ALBEDO_DECAL`] over the albedo and normal targets,
/// on the albedo pass's depth, under stencil mode 29's reference. The game
/// draws the parts in mesh order (`sub_1409123C0` walks the regions'
/// meshes and parts in order). This stage sorts them by state, so two
/// overlapping blended decals of different materials could layer the other
/// way [not seen: storm_masterchief's decals are one material].
pub const ALBEDO_DECAL_STAGE: &str = "albedo decals";

fn albedo_decal_stage() -> StageDesc {
    StageDesc {
        name: ALBEDO_DECAL_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Frame(0), TargetRef::Frame(1)], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::All },
        entry: ALBEDO_DECAL,
        order: DrawOrder::StateSorted,
        stencil_reference: super::materials::ALBEDO_DECAL_STENCIL_REFERENCE,
        ..StageDesc::default()
    }
}

/// The preview's vertices as [`h4_skinned_layout`] records: the tangent's w
/// the handedness ([`tangent_sign`]); a vertex with no weight rides the spare
/// node `spare`; a weighted index past it is refused. Position w 1 (see
/// [`h4_skinned_vertices_with`]).
pub(in crate::app::model_preview) fn h4_skinned_vertices(vertices: &[RenderModelVertex], spare: usize) -> Result<Vec<u8>, String> {
    h4_skinned_vertices_with(vertices, &|_| H4VertexExtra::NONE, spare)
}

/// Vertex `index`'s position w: its raw `vertex color` red, saturated
/// (`H4Features::vertex_alpha`; 1 where the preview has none). The engine's
/// `rasterizer_vertex_write` (X `0x83ACD7C0`) writes every vertex type's
/// position register as `(position, saturate(raw vertex color.r))`, and the
/// kit's `deform.fxh` `apply_transform` reads `vertexColor = float4(1, 1, 1,
/// position.w)` for rigid and skinned vertices too: a `VERT_MASK` material
/// (ca_gore_valley's sky mist, `srf_ca_color_warp_vertmask`) fades its edges
/// by it. A test's control (`level_frame::vertex_alpha_control`) builds
/// them all with w 1, as before.
pub(in crate::app::model_preview) fn h4_vertex_alpha(preview: &blam_sim::models::models::LoadedRenderModel, index: usize) -> f32 {
    if let Some(w) = super::level_frame::vertex_alpha_control::forced() {
        return w;
    }
    preview.h4.vertex_alpha.get(index).copied().unwrap_or(1.0)
}

/// What a Halo 4 vertex carries beyond the preview's vertex: the position's
/// w ([`h4_vertex_alpha`]) and the second UV at `TEXCOORD5`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct H4VertexExtra {
    pub alpha: f32,
    pub texcoord1: [f32; 2],
}

impl H4VertexExtra {
    /// A vertex with no raw data behind it: opaque, second UV zero.
    pub const NONE: Self = Self { alpha: 1.0, texcoord1: [0.0; 2] };
}

/// Vertex `index`'s [`H4VertexExtra`]: its alpha ([`h4_vertex_alpha`]) and
/// its raw `texcoord1` (`H4Features::texcoord1`; zero where the preview has
/// none). The engine's `rasterizer_vertex_write` writes the second UV into
/// the skinned and rigid vertices' `texcoord1` (`TEXCOORD5`,
/// `core_vertex_types.fxh`), which `albedo.fxh` passes on as `texcoord.zw`:
/// detail, grime and water maps read it (`srf_pbr_rock_base.fx` `uv2`).
pub(in crate::app::model_preview) fn h4_vertex_extra(preview: &blam_sim::models::models::LoadedRenderModel, index: usize) -> H4VertexExtra {
    let texcoord1 = if second_uv_control::zero() { [0.0; 2] } else { preview.h4.texcoord1.get(index).copied().unwrap_or([0.0; 2]) };
    H4VertexExtra { alpha: h4_vertex_alpha(preview, index), texcoord1 }
}

/// A test's control: Halo 4 vertices (objects and level) built with the
/// second UV zero, as before `texcoord1` was read, on this thread only.
pub mod second_uv_control {
    #[cfg(test)]
    thread_local! {
        static ZERO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Whether this thread's Halo 4 vertices take a zero second UV.
    pub fn zero() -> bool {
        #[cfg(test)]
        return ZERO.with(std::cell::Cell::get);
        #[cfg(not(test))]
        false
    }

    /// Build (`true`) or stop building (`false`) this thread's Halo 4
    /// vertices with a zero second UV.
    #[cfg(test)]
    pub fn set_zero(zero: bool) {
        ZERO.with(|cell| cell.set(zero));
    }
}

/// [`h4_skinned_vertices`] with vertex `i`'s position w and second UV
/// `extra(i)`.
pub(in crate::app::model_preview) fn h4_skinned_vertices_with(vertices: &[RenderModelVertex], extra: &dyn Fn(usize) -> H4VertexExtra, spare: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(vertices.len() * H4_SKINNED_STRIDE as usize);
    let put = |bytes: &mut Vec<u8>, value: f32| bytes.extend_from_slice(&value.to_le_bytes());
    for (index, vertex) in vertices.iter().enumerate() {
        let H4VertexExtra { alpha, texcoord1 } = extra(index);
        for value in vertex.position.into_iter().chain([alpha]).chain(vertex.normal).chain([1.0]).chain(vertex.texcoord).chain(texcoord1).chain(vertex.tangent) {
            put(&mut bytes, value);
        }
        put(&mut bytes, tangent_sign(vertex.normal, vertex.tangent, vertex.binormal));
        let weights = vertex.node_weights;
        if weights.iter().sum::<f32>() <= 0.0 {
            for value in [spare as f32; 4].into_iter().chain([1.0, 0.0, 0.0, 0.0]) {
                put(&mut bytes, value);
            }
            continue;
        }
        for (index, weight) in vertex.node_indices.iter().zip(weights) {
            let node = index.max(0.0) as usize;
            if weight > 0.0 && node >= spare {
                return Err(format!("node {node} is past the {spare} nodes Halo 4's skinning matrices hold before their spare"));
            }
            put(&mut bytes, node.min(spare) as f32);
        }
        for value in weights {
            put(&mut bytes, value);
        }
    }
    Ok(bytes)
}

/// Whether any vertex weights a node at or past `spare`.
fn names_past(vertices: &[RenderModelVertex], spare: usize) -> bool {
    vertices.iter().any(|vertex| vertex.node_indices.iter().zip(vertex.node_weights).any(|(index, weight)| weight > 0.0 && index.max(0.0) as usize >= spare))
}

/// The `material_shader` a Halo 4 `material` names.
pub(super) fn material_shader(reader: &TagReader, path: &str) -> Result<String, String> {
    let tag = reader.load(path, "material", *b"mat ").map_err(|error| error.to_string())?;
    let material = blam_tags::material::Material::from_tag(&tag);
    if material.shader.is_empty() { Err("the material names no material shader".to_owned()) } else { Ok(material.shader) }
}

/// The object frame's own targets (albedo, normal) before a feature's.
pub const OBJECT_FRAME_TARGETS: u32 = 2;

/// Which of the GL preview's object steps past the plain look the scene
/// draws (see the module doc).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct H4ObjectFeatures {
    pub self_shadow: bool,
    pub lights: bool,
    pub bloom: bool,
    /// The full camo (SW-H4b).
    pub camo: bool,
    /// The shield impact (SW-H4b).
    pub shield: bool,
    /// The object's particle systems (SW-H4b).
    pub particles: bool,
    /// The object's Halo 4 light volumes and point-to-point tracers (S2-H4).
    pub strips: bool,
    /// The object's trailing tracers (OF-H4).
    pub trails: bool,
    /// The object's lens flares (OF-H4).
    pub flares: bool,
    /// The object's holograms (S4-H4).
    pub holograms: bool,
}

impl H4ObjectFeatures {
    /// The plain look: none of them.
    #[cfg(test)]
    pub const PLAIN: Self = Self { self_shadow: false, lights: false, bloom: false, camo: false, shield: false, particles: false, strips: false, trails: false, flares: false, holograms: false };

    /// As the GL preview decides them for `frame`: the self shadow when the
    /// preview's is on and the object casts one (`H4Game::self_shadow`:
    /// not under full camo, which leaves no lit base); the lights when the
    /// object has any (each is shown or hidden per frame); the bloom when
    /// the preview's is on (`Gen3Frame::bloomed`); the camo when the
    /// preview's is on and `globals` has one (`H4Game::split`); the shield
    /// when the object has one that shows at the frame's damage
    /// (`draw_shield`); the particles when the object has systems; the
    /// strips when it has a light volume with a Halo 4 material or a
    /// point-to-point tracer (`own_sorted_sprites`, `draw_own_sprite`); the
    /// holograms when a visible batch's material draws through
    /// `RenderHolograms` (`H4Game::split`'s `draws_as_hologram`) and full
    /// camo leaves a lit base (with none, `split` hands them to the camo).
    pub(in crate::app::model_preview) fn of(frame: &ModelGpuFrame) -> Self {
        let h4 = &frame.preview.h4;
        let camo_hides_base = frame.active_camo && h4.camo.as_ref().is_some_and(|camo| !camo.draw(1.0, frame.time).has_base);
        Self {
            self_shadow: frame.self_shadow && h4.shadow_caster.is_some() && !camo_hides_base,
            lights: !h4.lights.is_empty() || !h4.cheap_lights.is_empty(),
            bloom: frame.bloom,
            camo: frame.active_camo && h4.camo.is_some(),
            shield: shows_shield(frame),
            particles: !frame.preview.particles.is_empty(),
            strips: frame.preview.gen3.light_volumes.iter().any(|at| at.h4_material().is_some()) || h4.tracers.iter().any(|at| !at.trails()),
            trails: h4.tracers.iter().any(|at| at.trails()),
            // The GL preview draws none without explicit 46.
            flares: !h4.flares.is_empty() && frame.passes.h4_flare_pass.is_some(),
            holograms: !camo_hides_base && shows_holograms(frame),
        }
    }
}

/// Whether a visible batch of `frame` draws through `RenderHolograms`.
fn shows_holograms(frame: &ModelGpuFrame) -> bool {
    let Some(textures) = frame.textures.as_ref() else { return false };
    frame.visible_batches.iter().filter_map(|&batch| frame.preview.batches.get(batch)).any(|batch| {
        textures.get(usize::from(batch.material_index)).and_then(|resolved| resolved.gen3.as_deref()).is_some_and(crate::app::model_preview::h4::holograms::draws_as_hologram)
    })
}

/// The object frame's bloom: its chain from frame target `base`, and the
/// graded curve's material when the preview has a lookup.
pub struct H4ObjectBloom {
    pub base: u32,
    pub chain: H4BloomChain,
    pub curve: Option<Arc<H4BloomCurve>>,
}

/// An object preview's model as a scene of Halo 4 materials, the screen
/// quad and its composite, then what the features draw.
pub struct H4ObjectScene {
    pub scene: Scene,
    /// Each object material, with the preview material it draws.
    pub materials: Vec<(usize, Arc<H4Material>)>,
    pub composite: Arc<H4Composite>,
    pub notes: Vec<String>,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub features: H4ObjectFeatures,
    pub lights: Option<H4ObjectLights>,
    pub shadow: Option<H4SelfShadow>,
    pub bloom: Option<H4ObjectBloom>,
    pub shield: Option<H4ObjectShield>,
    pub particles: Option<H4ObjectParticles>,
    /// The light volumes and point-to-point tracers (S2-H4).
    pub strips: Option<H4ObjectStrips>,
    /// The trailing tracers, their trail simulated in the scene (OF-H4).
    pub trails: Option<H4ObjectTrails>,
    /// The lens flares, resolved against the frame's depth (OF-H4).
    pub flares: Option<H4ObjectFlares>,
    /// The holograms, their targets after every other feature's (S4-H4).
    pub holograms: Option<H4ObjectHolograms>,
    pub camo: Option<H4ObjectCamo>,
    /// Full camo leaves no lit base: the object itself draws nothing
    /// (`H4Game::split`).
    pub hides_object: bool,
    /// The features' scene instances (past the object and the screen quad).
    extra: Vec<u32>,
    /// The object's cloth in the mesh, stepped each bake (`effects::cloth`).
    pub(in crate::app::model_preview) cloth: Option<ClothPatch>,
}

/// The model `frame` shows as one skinned mesh placed once, tagged `OBJECT`,
/// each material an [`H4Material`] built for `depth`; a batch whose material
/// does not build is left out and noted. The screen quad (instance 1) draws
/// the composite for `settings`. The features are the GL preview's for
/// `frame` ([`H4ObjectFeatures::of`]).
pub(in crate::app::model_preview) fn h4_object_scene(
    source: &TagSource,
    frame: &ModelGpuFrame,
    shaders: &mut H4Shaders,
    depth: DepthConvention,
    settings: &H4CompositeSettings,
) -> Result<H4ObjectScene, String> {
    h4_object_scene_with(source, frame, shaders, depth, settings, H4ObjectFeatures::of(frame))
}

/// [`h4_object_scene`] drawing `features` (a gate's control turns one off).
pub(in crate::app::model_preview) fn h4_object_scene_with(
    source: &TagSource,
    frame: &ModelGpuFrame,
    shaders: &mut H4Shaders,
    depth: DepthConvention,
    settings: &H4CompositeSettings,
    features: H4ObjectFeatures,
) -> Result<H4ObjectScene, String> {
    let textures = frame.textures.as_ref().ok_or("the preview's materials are not resolved")?;
    let reader = TagReader::new(source);
    let mut notes = Vec::new();
    let mut materials: Vec<(usize, Arc<H4Material>)> = Vec::new();
    let mut by_preview: HashMap<usize, MaterialId> = HashMap::new();
    // The camo at full (`H4Game::split`'s `camo.draw(1.0, time)`).
    let camo_draw = if features.camo { frame.preview.h4.camo.as_ref().map(|camo| camo.draw(1.0, frame.time)) } else { None };
    let mut camo_notes = Vec::new();
    // The preview materials built as holograms.
    let mut hologram_materials = Vec::new();
    for (index, resolved) in textures.iter().enumerate() {
        let (Some(gen3), Some(preview)) = (resolved.gen3.clone(), frame.preview.materials.get(index)) else {
            continue;
        };
        let hologram = features.holograms && crate::app::model_preview::h4::holograms::draws_as_hologram(&gen3);
        let built = material_shader(&reader, &preview.shader_path).and_then(|shader| {
            let material = if hologram { H4Material::hologram(shaders, &shader, gen3, depth, frame.show_backfaces) } else { H4Material::object(shaders, &shader, gen3, depth, frame.show_backfaces) };
            material.map(|material| (shader, material))
        });
        match built {
            Ok((shader, material)) => {
                // The camo's entries, where the GL preview's material has a
                // camo pass.
                // A hologram takes no camo where the camo leaves a lit base
                // (`H4Game::split` copies the batches the holograms left).
                let material = match camo_draw {
                    Some(draw) if !material.is_hologram() => {
                        let (material, why) = material.with_camo(shaders, &shader, depth, frame.show_backfaces, draw.has_base);
                        if let Some(why) = why {
                            camo_notes.push(why);
                        }
                        material
                    }
                    _ => material,
                };
                if material.is_hologram() {
                    hologram_materials.push(index);
                }
                by_preview.insert(index, MaterialId(materials.len() as u32));
                materials.push((index, Arc::new(material)));
            }
            Err(why) => notes.push(format!("{}: {why}", preview.shader_path)),
        }
    }
    let mut parts = Vec::new();
    let mut left_out = 0;
    for &batch in &frame.visible_batches {
        let Some(batch) = frame.preview.batches.get(batch) else { continue };
        let Some(&material) = by_preview.get(&usize::from(batch.material_index)) else {
            left_out += 1;
            continue;
        };
        let (blended, hologram) = (materials[material.0 as usize].1.blended(), materials[material.0 as usize].1.is_hologram());
        parts.push(MeshPart {
            index_start: batch.index_start,
            index_count: batch.index_count,
            material,
            kind: if blended { PartKind::Transparent } else { PartKind::Opaque },
            // A hologram part draws in the holograms' passes in its order
            // (`object_holograms::hologram_stages`).
            sort: if hologram { None } else { batch.sort_position.map(|place| SortPoint { position: place.point, farther: 0.0, plane: None }) },
        });
    }
    if left_out > 0 {
        notes.push(format!("{left_out} visible batches have no Halo 4 material and are left out"));
    }
    let slots = materials.iter().find_map(|(_, material)| material.node_slots()).unwrap_or(DEFAULT_NODE_SLOTS);
    let spare = slots.saturating_sub(1);
    let mut node_maps = None;
    let mut cloth_origins: Option<Vec<u32>> = None;
    let (vertices, indices, parts) = if names_past(&frame.preview.vertices, spare) {
        // The preview names the skeleton's nodes; the skinning matrices
        // hold one mesh's map at a time, so each part gets its own map.
        let split = split_by_node_maps(&frame.preview.vertices, &frame.preview.indices, parts, spare)?;
        let maps: NodeMaps = split.maps.into_iter().enumerate().map(|(part, map)| ((0, part as u32), map)).collect();
        let maps = Arc::new(maps);
        for (_, material) in &materials {
            material.set_node_maps(Some(Arc::clone(&maps)));
        }
        node_maps = Some(maps);
        notes.push(format!("{} nodes: each part skinned through its own node map", frame.preview.nodes.len()));
        cloth_origins = Some(split.origins.clone());
        let extra = |i: usize| split.origins.get(i).map_or(H4VertexExtra::NONE, |&o| h4_vertex_extra(&frame.preview, o as usize));
        (h4_skinned_vertices_with(&split.vertices, &extra, spare)?, split.indices, split.parts)
    } else {
        (h4_skinned_vertices_with(&frame.preview.vertices, &|i| h4_vertex_extra(&frame.preview, i), spare)?, frame.preview.indices.clone(), parts)
    };
    let bounds = Aabb { min: frame.preview.bounds_min, max: frame.preview.bounds_max };
    let mesh = MeshDesc { layout: h4_skinned_layout(), vertices: Arc::from(vertices), indices: Arc::from(indices), parts, streams: Vec::new(), bounds };
    let cloth = {
        let preview = Arc::clone(&frame.preview);
        let encode = move |vertices: &[RenderModelVertex], origins: &[u32]| {
            h4_skinned_vertices_with(vertices, &|i| origins.get(i).map_or(H4VertexExtra::NONE, |&o| h4_vertex_extra(&preview, o as usize)), spare)
        };
        ClothPatch::new(frame, cloth_origins.as_deref(), u64::from(H4_SKINNED_STRIDE), Box::new(encode))
    };
    let grading = frame.preview.h4.color_grading.as_ref().map(|(image, ..)| Arc::clone(image));

    // The features' frame targets follow the frame's own: the self shadow's
    // four, then the bloom's seven.
    let mut next_target = OBJECT_FRAME_TARGETS;
    let mut shadow = None;
    let caster = |id: MaterialId| H4SelfShadow::caster_of(&materials, id);
    if features.self_shadow {
        if H4SelfShadow::casts(&mesh, &caster) {
            shadow = H4SelfShadow::new(frame, next_target, &mesh.layout, slots, node_maps.clone());
        } else {
            notes.push("the self shadow has no opaque part with a shadow_generate pass to cast".to_owned());
        }
        if shadow.is_some() {
            next_target += self_shadow_targets().len() as u32;
        }
    }
    let bloom_base = features.bloom.then_some(next_target);
    if features.bloom {
        next_target += bloom_targets().len() as u32;
    }
    // The camo's copy of the picture, where some part has a camo pass.
    let hides_object = camo_draw.is_some_and(|draw| !draw.has_base);
    let camo_draw = camo_draw.filter(|_| materials.iter().any(|(_, material)| material.has_camo()));
    if features.camo && camo_draw.is_none() {
        notes.push(format!("no part has a camo pass: {camo_notes:?}"));
    }
    let camo_target_index = camo_draw.map(|_| next_target);
    let composite = Arc::new(match bloom_base {
        Some(base) => H4Composite::with_bloom(settings, grading.clone(), bloom_result(base)),
        None => H4Composite::new(settings, grading.clone()),
    });
    let composite_id = MaterialId(materials.len() as u32);
    let mut scene_materials: Vec<MaterialEntry> = materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect();
    scene_materials.push(MaterialEntry { passes: composite.clone() });
    let mut meshes = vec![MeshEntry { desc: mesh }, MeshEntry { desc: screen_quad(&[composite_id]) }];
    let mut instances = vec![
        Instance {
            mesh: MeshId(0),
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::OBJECT,
            pick: PickId::object(0),
        },
        screen_instance(MeshId(1)),
    ];
    let mut extra = Vec::new();

    // The self shadow: the object's mirror for the generate, the apply's
    // quad, and the mask the lit passes read.
    if let Some(shadow) = shadow.as_mut() {
        let generate = MaterialId(scene_materials.len() as u32);
        scene_materials.push(MaterialEntry { passes: shadow.generate.clone() });
        let apply = MaterialId(scene_materials.len() as u32);
        scene_materials.push(MaterialEntry { passes: shadow.apply.clone() });
        let (mirror, quad) = H4SelfShadow::meshes(&meshes[0].desc, &caster, generate, apply);
        let first_mesh = meshes.len() as u32;
        meshes.push(MeshEntry { desc: mirror });
        meshes.push(MeshEntry { desc: quad });
        let at = instances.len() as u32;
        instances.extend(H4SelfShadow::instances(MeshId(first_mesh), MeshId(first_mesh + 1)));
        shadow.place(at, at + 1);
        extra.extend([at, at + 1]);
    }

    // What the passes read beyond their material: the mask, the camo's copy.
    let level = H4ObjectLevel { mask: shadow.as_ref().map(H4SelfShadow::mask), camo_scene: camo_target_index.map(TargetRef::Frame) };
    if level.answers() {
        let level = level.shared();
        // The holograms draw before the mask is made (`after_albedo` runs
        // before `self_shadow`), and read the stand-in.
        for (_, material) in materials.iter().filter(|(_, material)| !material.is_hologram()) {
            material.set_level(Arc::clone(&level));
        }
    }

    // The object's lights: a slot each on their quad.
    let lights = if features.lights { H4ObjectLights::new(shaders, source, frame, &mut notes) } else { None };
    if let Some(lights) = &lights {
        let first = scene_materials.len() as u32;
        scene_materials.extend(lights.slots.iter().map(|slot| MaterialEntry { passes: slot.clone() }));
        let mesh = MeshId(meshes.len() as u32);
        meshes.push(MeshEntry { desc: lights.quad(first) });
        extra.push(instances.len() as u32);
        instances.push(H4ObjectLights::instance(mesh));
        notes.push(format!("{} light slots, passes {:?}", lights.slots.len(), lights.keys()));
    }

    // The bloom: its chain, and the graded curve's quad where there is a
    // lookup (the GL preview's `graded` branch).
    let bloom = bloom_base.map(|base| {
        let graded = matches!(grading.as_deref(), Some(Image::Volume { .. }));
        let object_bloom = H4BloomSettings { resolution_scaled: settings.bloom_resolution_scaled, ..OBJECT_BLOOM };
        let chain = h4_object_bloom_chain(&object_bloom, base, graded);
        let curve = graded.then(|| Arc::new(H4BloomCurve::new(&object_bloom, base, grading_texture(grading.clone()), settings.grading_scale, settings.grading_offset)));
        if let Some(curve) = &curve {
            let id = MaterialId(scene_materials.len() as u32);
            scene_materials.push(MaterialEntry { passes: curve.clone() });
            let mesh = MeshId(meshes.len() as u32);
            meshes.push(MeshEntry { desc: screen_quad(&[id]) });
            extra.push(instances.len() as u32);
            instances.push(H4BloomCurve::instance(mesh));
        }
        H4ObjectBloom { base, chain, curve }
    });

    let mut scene = Scene { meshes, instances, objects: Vec::new(), materials: scene_materials, constants: Default::default(), bounds, moving: Default::default() };

    // The shield: its own mesh of the parts that take it.
    let shield = if features.shield { H4ObjectShield::new(source, frame, shaders, depth, MaterialId(scene.materials.len() as u32), &mut notes) } else { None };
    if let Some(shield) = &shield {
        scene.materials.push(MaterialEntry { passes: shield.material.clone() });
        let mesh = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry { desc: shield.mesh.clone() });
        extra.push(scene.instances.len() as u32);
        scene.instances.push(H4ObjectShield::instance(mesh));
        notes.push(format!("the shield on {} parts", shield.mesh.parts.len()));
    }

    // The particles: the layer's quads and the own-material slots.
    let particles = if features.particles { H4ObjectParticles::attach(frame, &mut scene, shaders, depth, &mut notes) } else { None };

    // The light volumes and tracers: a slot each, in the particle stage.
    let strips = if features.strips { H4ObjectStrips::attach(frame, &mut scene, shaders, depth, &mut notes) } else { None };
    let trails = if features.trails { H4ObjectTrails::attach(frame, &mut scene, shaders, depth, &mut notes) } else { None };

    // The camo: the object's mirror, its parts drawing their camo entries.
    let camo = match (camo_draw, camo_target_index) {
        (Some(draw), Some(scene_target)) => {
            let mesh = scene.meshes.len() as u32;
            scene.meshes.push(MeshEntry { desc: H4ObjectCamo::mirror_mesh(&scene.meshes[0].desc) });
            let mirror = scene.instances.len() as u32;
            scene.instances.push(H4ObjectCamo::instance(MeshId(mesh)));
            extra.push(mirror);
            // The mirror's parts take the object's node maps.
            if let Some(maps) = &node_maps {
                let mut extended: NodeMaps = (**maps).clone();
                extended.extend(maps.iter().filter(|((owner, _), _)| *owner == 0).map(|((_, part), map)| ((mesh, *part), Arc::clone(map))));
                let extended = Arc::new(extended);
                for (_, material) in &materials {
                    material.set_node_maps(Some(Arc::clone(&extended)));
                }
            }
            notes.push(format!("camo: {} parts with a camo pass, lit base {}", materials.iter().filter(|(_, material)| material.has_camo()).count(), draw.has_base));
            Some(H4ObjectCamo { draw, scene_target, mirror })
        }
        _ => None,
    };

    // The flares' resolve results: the frame target after the camo's copy.
    let flare_target = TargetRef::Frame(camo_target_index.map_or(next_target, |at| at + 1));
    let flares = if features.flares { H4ObjectFlares::attach(frame, &mut scene, flare_target, &mut notes) } else { None };

    // The holograms' targets after the flares' result.
    let hologram_base = camo_target_index.map_or(next_target, |at| at + 1) + u32::from(flares.is_some());
    let holograms = if hologram_materials.is_empty() { None } else { H4ObjectHolograms::attach(source, frame, &mut scene, shaders, hologram_base, &hologram_materials, &mut notes) };
    if let Some(holograms) = &holograms {
        extra.extend(holograms.instances);
    } else if features.holograms {
        notes.push(format!("holograms: none drawn ({} hologram materials built)", hologram_materials.len()));
    }

    Ok(H4ObjectScene { scene, materials, composite, notes, features, lights, shadow, bloom, shield, particles, strips, trails, flares, holograms, camo, hides_object, extra, cloth })
}

/// `new` inserted into `stages` right after the stage named `after` (at the
/// end when there is none).
fn insert_after(stages: &mut Vec<StageDesc>, after: &str, new: Vec<StageDesc>) {
    let at = stages.iter().position(|stage| stage.name == after).map_or(stages.len(), |at| at + 1);
    stages.splice(at..at, new);
}

/// `new` inserted into `stages` right before the stage named `before`.
fn insert_before(stages: &mut Vec<StageDesc>, before: &str, new: Vec<StageDesc>) {
    let at = stages.iter().position(|stage| stage.name == before).unwrap_or(stages.len());
    stages.splice(at..at, new);
}

impl H4ObjectScene {
    pub fn register(&self, cache: &mut ShaderCache) {
        for (_, material) in &self.materials {
            material.register(cache);
        }
        self.composite.register(cache);
        if let Some(lights) = &self.lights {
            lights.register(cache);
        }
        if let Some(shadow) = &self.shadow {
            shadow.register(cache);
        }
        if let Some(curve) = self.bloom.as_ref().and_then(|bloom| bloom.curve.as_ref()) {
            curve.register(cache);
        }
        if let Some(shield) = &self.shield {
            shield.material.register(cache);
        }
        if let Some(particles) = &self.particles {
            particles.register(cache);
        }
        if let Some(strips) = &self.strips {
            strips.register(cache);
        }
        if let Some(trails) = &self.trails {
            trails.register(cache);
        }
        if let Some(flares) = &self.flares {
            flares.register(cache);
        }
        if let Some(holograms) = &self.holograms {
            holograms.register(cache);
        }
    }

    /// The object (unless full camo hides it), the screen quad, and the
    /// features' instances.
    pub fn visible(&self) -> VisibleSet {
        let mut instances = if self.hides_object { vec![(1, 1.0)] } else { vec![(0, 1.0), (1, 1.0)] };
        instances.extend(self.extra.iter().map(|&at| (at, 1.0)));
        if let Some(particles) = &self.particles {
            instances.extend(particles.instances());
        }
        if let Some(strips) = &self.strips {
            instances.extend(strips.instances());
        }
        if let Some(trails) = &self.trails {
            instances.extend(trails.instances());
        }
        if let Some(flares) = &self.flares {
            instances.extend(flares.instances());
        }
        VisibleSet { instances, objects: Vec::new() }
    }

    /// The frame this scene draws over `background`: [`h4_object_frame`]
    /// with the features' stages where the GL preview runs them (the self
    /// shadow after the albedo, the lights after the static lighting, the
    /// shield then the particles after the fringe, the bloom before the
    /// composite, the camo after it) and their targets and full-screen
    /// shaders. With no feature it is [`h4_object_frame`].
    pub fn frame_desc(&self, background: [f32; 3]) -> FrameDesc {
        let mut frame = h4_object_frame(background);
        if let Some(shadow) = &self.shadow {
            debug_assert_eq!(frame.targets.len() as u32, shadow.base, "the self shadow's targets follow the frame's own");
            frame.targets.extend(self_shadow_targets());
            frame.shaders.extend(shadow.shaders());
            insert_after(&mut frame.stages, ALBEDO_DECAL_STAGE, shadow.stages());
        }
        if self.lights.is_some() {
            insert_after(&mut frame.stages, "static lighting", vec![lights_stage()]);
        }
        if let Some(bloom) = &self.bloom {
            debug_assert_eq!(frame.targets.len() as u32, bloom.base, "the bloom's targets follow the self shadow's");
            frame.targets.extend(bloom_targets());
            frame.shaders.extend(bloom.chain.shaders.iter().cloned());
            insert_before(&mut frame.stages, "composite", bloom.chain.stages.clone());
        }
        let mut late = Vec::new();
        if self.shield.is_some() {
            late.push(shield_stage());
        }
        // The trailing tracers draw in the particle stage (their material
        // answers its entry).
        if self.particles.is_some() || self.trails.is_some() {
            late.push(object_particle_stage());
        }
        // The light volumes and tracers sort among the transparent parts
        // (`object_strips`' module doc): their passes sample the depth, which
        // the stage then attaches read only (GL's blended parts write none).
        if self.strips.is_some()
            && let Some(transparents) = frame.stages.iter_mut().find(|stage| stage.name == "transparents")
        {
            transparents.depth_read_only = true;
        }
        insert_after(&mut frame.stages, "fringe", late);
        if let Some(camo) = &self.camo {
            debug_assert_eq!(frame.targets.len() as u32, camo.scene_target, "the camo's copy follows the bloom's targets");
            frame.targets.push(camo_target());
            insert_after(&mut frame.stages, "composite", camo.stages());
        }
        if let Some(flares) = &self.flares {
            add_flares(&mut frame, flares.result());
        }
        // The holograms' generate right after the albedo (and its decals:
        // `render_albedo` ends with them), ahead of the self shadow
        // (`after_albedo` runs before `self_shadow`); their composite
        // is a part of the transparents.
        if let Some(holograms) = &self.holograms {
            debug_assert_eq!(frame.targets.len() as u32, holograms.base, "the holograms' targets follow every other feature's");
            frame.targets.extend(hologram_targets());
            frame.shaders.extend(holograms.shaders());
            insert_after(&mut frame.stages, ALBEDO_DECAL_STAGE, holograms.stages());
        }
        frame
    }

    /// The flares' resolve, encoded just before their stage (FL-CORE's
    /// `ObjectDraw::frame_passes`).
    pub(in crate::app::model_preview) fn frame_passes(&self, background: [f32; 3]) -> Vec<(usize, Arc<dyn FramePass>)> {
        let Some(flares) = &self.flares else { return Vec::new() };
        let desc = self.frame_desc(background);
        let at = desc.stages.iter().position(|stage| stage.name == FLARE_STAGE).unwrap_or(desc.stages.len());
        vec![(at, flares.resolve_pass())]
    }

    /// Every material's values for `frame` drawn at `size`, as `draw_pass`
    /// resolves them for Halo 4: the engine's globals (`h4_frame_values`;
    /// under a self shadow the GL preview's `lit_values` floor), the camera's
    /// matrices, the pose, the owner's change colours and functions, the
    /// hologram rig's node, the camo's constants; then the lights, the self
    /// shadow's pose and camera, the shield's values, the particles run to
    /// the frame's time, the light volumes' and tracers' draws.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        let pixels = size;
        let size = size.map(|side| side as i32);
        let pose = frame.bones.as_deref().cloned().unwrap_or_default();
        let node = h4_hologram_node(frame);
        let camo = self.camo.as_ref().map(|camo| camo_globals(&camo.draw, pixels));
        for (index, material) in &self.materials {
            let mut globals: HashMap<String, Gen3Value> =
                material.uniform_names().into_iter().filter_map(|name| h4_frame_values(frame, name, size, 0.0).map(|value| (name.to_owned(), value))).collect();
            // `lit_values` sets the shadowed floor after the self shadow,
            // which the holograms draw before.
            if self.shadow.is_some() && !material.is_hologram() {
                globals.insert("ps_bsp_lightmap_scale_constants".to_owned(), Gen3Value::Floats(SHADOWED_LIGHTMAP_SCALE));
            }
            // `draw_camo`'s constants, which only the camo passes name.
            for (name, value) in camo.iter().flatten() {
                globals.insert((*name).to_owned(), value.clone());
            }
            material.set_object(H4ObjectValues {
                view_projection: view_projection(&frame.camera),
                camera_to_world: camera_to_world(frame),
                pose: pose.clone(),
                transform: None,
                globals,
                change_colors: frame.change_colors_of(*index),
                change_color_count: frame.preview.h4.change_color_count,
                time: frame.time,
                owner: frame.preview.materials.get(*index).map_or(0, |material| material.object),
                functions: frame.function_values_of(*index).cloned(),
                hologram_node: node,
            });
        }
        if let Some(lights) = &self.lights {
            lights.bake(frame);
        }
        if let Some(shadow) = &self.shadow {
            shadow.bake(frame);
        }
        if let Some(shield) = &self.shield {
            shield.material.bake(frame, pixels);
        }
        if let Some(particles) = &self.particles {
            particles.bake(frame, pixels);
        }
        if let Some(strips) = &self.strips {
            strips.bake(frame, pixels);
        }
        if let Some(trails) = &self.trails {
            trails.bake(frame, pixels);
        }
        if let Some(flares) = &self.flares {
            flares.bake(frame, pixels);
        }
        if let Some(holograms) = &self.holograms {
            holograms.bake(frame, pixels);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Halo 3's order with Halo 4's entries, the albedo decals right after
    /// the albedo (`render_albedo` ends with them), the fringe after the
    /// transparents, and the composite a draw of the screen quad onto the
    /// LDR target (the control: Halo 3's composite is a full-screen stage).
    #[test]
    fn the_h4_object_frame_composites_on_the_screen_quad() {
        let frame = h4_object_frame([0.1, 0.2, 0.3]);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["albedo", ALBEDO_DECAL_STAGE, "static lighting", "transparents", "fringe", "composite"]);
        assert_eq!((frame.stages[1].entry, frame.stages[2].entry, frame.stages[3].entry, frame.stages[4].entry), (ALBEDO_DECAL, LIT, LIT, FRINGE));
        assert_eq!(frame.stages[4].select.pass, PassFilter::Opaque);
        let composite = &frame.stages[5];
        assert!(matches!(composite.kind, StageKind::Draw));
        assert_eq!((composite.entry, composite.select.tags), (COMPOSITE, DrawableTags::SCREEN));
        assert_eq!(composite.targets.color, [TargetRef::Ldr]);
        let halo3 = halo3_object_frame(ShaderId(9), [0.1, 0.2, 0.3]);
        assert!(matches!(halo3.stages[3].kind, StageKind::FullScreen(_)));
    }

    /// The composite's text holds the dark multiplier, the curve and the
    /// lookup's centres; a lookup of another size is another stage; there is
    /// no sRGB encode (the lookup's output is what displays).
    #[test]
    fn the_h4_composite_grades_after_the_curve() {
        let settings = H4CompositeSettings::new(&Gen3ScreenSettings::default(), Some([16, 16, 16]));
        assert_eq!(settings.view_scale, 1.0);
        assert_eq!(settings.grading_scale, [15.0 / 16.0; 3]);
        // H2AMP: one vector per lookup, no half texel, no bloom resolution
        // scale (`H4CompositeSettings::for_engine`); Halo 4 unchanged (the
        // control).
        let h2a = settings.clone().for_engine(crate::core::game::GameId::Halo2Amp);
        assert_eq!((h2a.grading_scale, h2a.grading_offset, h2a.bloom_resolution_scaled), ([15.0 / 16.0; 3], [0.0; 3], false));
        assert_eq!(settings.clone().for_engine(crate::core::game::GameId::Halo4), settings, "control");
        assert_eq!(settings.grading_offset, [1.0 / 32.0; 3], "control: Halo 4's half texel");
        let stage = composite_fragment_stage(&settings);
        let StageSource::Wgsl(text) = &stage.source else { panic!("a WGSL stage") };
        assert!(text.contains("* 8.0") && text.contains("sqrt(") && text.contains("textureSampleLevel(grading"), "{text}");
        assert!(text.contains("0.03125"), "the lookup's half-texel offset: {text}");
        assert!(!text.contains("12.92"));
        let none = H4CompositeSettings::new(&Gen3ScreenSettings::default(), None);
        assert_ne!(composite_fragment_stage(&none).id(), stage.id());
        let interface = composite_interface();
        assert_eq!(interface.textures.iter().map(|t| t.kind).collect::<Vec<_>>(), [InterfaceTextureKind::D2, InterfaceTextureKind::D2, InterfaceTextureKind::D3]);
    }

    /// The level's composite adds the bloom (a fourth texture, the frame
    /// target named) and parses and validates; the object frame's has
    /// neither (the control: it stays the GL preview's black-bloom look).
    #[test]
    fn the_level_composite_adds_the_bloom() {
        let settings = H4CompositeSettings::new(&Gen3ScreenSettings::default(), Some([16, 16, 16]));
        let bloomed = H4Composite::with_bloom(&settings, None, TargetRef::Frame(9));
        let plain = H4Composite::new(&settings, None);
        assert_eq!(bloomed.textures.len(), 4);
        assert_eq!(bloomed.textures[3].frame_target(), Some(TargetRef::Frame(9)));
        assert_eq!(plain.textures.len(), 3);
        assert_ne!(bloomed.fragment.id(), plain.fragment.id());
        let StageSource::Wgsl(text) = &bloomed.fragment.source else { panic!("a WGSL stage") };
        assert!(text.contains("textureSampleLevel(bloom, bloom_sampler, place"), "{text}");
        let StageSource::Wgsl(plain_text) = &plain.fragment.source else { panic!("a WGSL stage") };
        assert!(!plain_text.contains("bloom_sampler"));
        let module = naga::front::wgsl::parse_str(text).unwrap_or_else(|e| panic!("{}", e.emit_to_string(text)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("the bloomed composite validates");
        assert_eq!(composite_interface_with(true).textures.len(), 4);
    }

    /// No lookup uploads one white texel (the GL preview's `white_volume`);
    /// a volume uploads as it is; an image of another kind is refused.
    #[test]
    fn a_missing_lookup_is_white() {
        let Ok(OwnedTexture::Raw { kind, bytes, .. }) = (GradingSource { image: None }).load() else { panic!("a raw volume") };
        assert_eq!((kind, bytes), (TextureKind::D3(1), vec![255; 4]));
        let volume = Image::volume_of(2, 2, 2, vec![7; 32]);
        let Ok(OwnedTexture::Raw { kind, width, bytes, .. }) = (GradingSource { image: Some(Arc::new(volume)) }).load() else { panic!("a raw volume") };
        assert_eq!((kind, width, bytes.len()), (TextureKind::D3(2), 2, 32));
        let cube = Image::Cube { size: 1, faces: Default::default() };
        assert!((GradingSource { image: Some(Arc::new(cube)) }).load().is_err());
    }

    /// The features' stages go where the GL preview runs them: after the
    /// stage named, or before it (the shield then the particles after the
    /// fringe, before the bloom; the camo after the composite); a missing
    /// name puts them last (the control: the plain frame keeps its order). The frame's own targets
    /// are the two the features' bases count from.
    /// The light volumes and tracers draw in the transparents stage, sorted
    /// with the object's transparent parts, as the GL preview interleaves
    /// its sprites with the blended parts (`object_strips`' module doc), and
    /// in no other stage: the particles' stage does not select them, and no
    /// other stage asks their entry of a transparent part (the control: the
    /// static lighting asks it, of opaque parts only).
    #[test]
    fn strips_sort_among_the_transparent_parts() {
        use super::super::object_strips::{STRIP_ENTRY, STRIP_TAGS};
        let frame = h4_object_frame([0.0; 3]);
        let drawing: Vec<_> = frame
            .stages
            .iter()
            .filter(|stage| stage.select.tags.intersects(STRIP_TAGS) && stage.entry == STRIP_ENTRY && stage.select.pass.admits(PartKind::Transparent))
            .map(|stage| stage.name)
            .collect();
        assert_eq!(drawing, ["transparents"]);
        let transparents = frame.stages.iter().find(|stage| stage.name == "transparents").unwrap();
        assert_eq!(transparents.order, DrawOrder::BackToFront);
        assert!(!object_particle_stage().select.tags.intersects(STRIP_TAGS));
        let lighting = frame.stages.iter().find(|stage| stage.name == "static lighting").unwrap();
        assert_eq!(lighting.entry, STRIP_ENTRY);
        assert!(!lighting.select.pass.admits(PartKind::Transparent));
    }

    /// Each feature's stages where `frame_desc` puts them: the self shadow
    /// after the albedo decals (`render_albedo` ends with them), then the
    /// GL preview's order for the rest.
    #[test]
    fn feature_stages_go_where_the_game_runs_them() {
        let frame = h4_object_frame([0.0; 3]);
        assert_eq!(frame.targets.len() as u32, OBJECT_FRAME_TARGETS);
        let named = |name: &'static str| StageDesc { name, ..StageDesc::default() };
        let mut stages = frame.stages;
        insert_after(&mut stages, ALBEDO_DECAL_STAGE, vec![named("shadow a"), named("shadow b")]);
        insert_after(&mut stages, "static lighting", vec![named("lights")]);
        insert_before(&mut stages, "composite", vec![named("bloom")]);
        insert_after(&mut stages, "fringe", vec![shield_stage(), object_particle_stage()]);
        insert_after(&mut stages, "composite", vec![named("camo")]);
        insert_after(&mut stages, "nowhere", vec![named("last")]);
        let names: Vec<_> = stages.iter().map(|stage| stage.name).collect();
        assert_eq!(
            names,
            ["albedo", ALBEDO_DECAL_STAGE, "shadow a", "shadow b", "static lighting", "lights", "transparents", "fringe", "halo4 shield", "particles", "bloom", "composite", "camo", "last"]
        );
        assert_eq!(H4ObjectFeatures::default(), H4ObjectFeatures::PLAIN);
    }

    fn vertex(binormal: [f32; 3], indices: [f32; 4], weights: [f32; 4]) -> RenderModelVertex {
        RenderModelVertex {
            position: [1.0, 2.0, 3.0],
            normal: [0.0, 0.0, 1.0],
            texcoord: [0.5, 0.25],
            tangent: [1.0, 0.0, 0.0],
            binormal,
            node_indices: indices,
            node_weights: weights,
        }
    }

    /// 96-byte records: w 1 on the position and normal, the second UV zero,
    /// the tangent's w the handedness (−1 mirrored); a weightless vertex rides
    /// the spare; a weighted index past it is refused.
    #[test]
    fn h4_vertices_carry_handedness_in_the_tangent() {
        let bytes = h4_skinned_vertices(&[vertex([0.0, 1.0, 0.0], [3.0, 1.0, 0.0, 0.0], [0.75, 0.25, 0.0, 0.0]), vertex([0.0, -1.0, 0.0], [0.0; 4], [0.0; 4])], 69).unwrap();
        let stride = H4_SKINNED_STRIDE as usize;
        assert_eq!(bytes.len(), 2 * stride);
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(&bytes, 8), float(&bytes, 12)), (3.0, 1.0), "z, then w = 1");
        assert_eq!((float(&bytes, 24), float(&bytes, 28)), (1.0, 1.0), "normal z, then w = 1");
        assert_eq!((float(&bytes, 32), float(&bytes, 40)), (0.5, 0.0), "texcoord, then the second UV zero");
        assert_eq!(float(&bytes, 60), 1.0, "the tangent's w");
        assert_eq!((float(&bytes, 64), float(&bytes, 80)), (3.0, 0.75));
        let second = &bytes[stride..];
        assert_eq!(float(second, 60), -1.0, "mirrored");
        assert_eq!((float(second, 64), float(second, 80)), (69.0, 1.0));
        assert!(h4_skinned_vertices(&[vertex([0.0, 1.0, 0.0], [69.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0])], 69).is_err());
    }

    /// An object's vertices carry each one's raw second UV
    /// (`H4Features::texcoord1`) at `TEXCOORD5`, offset 40, beside the
    /// texcoord at 32; a vertex past the side vector reads zero. The
    /// control: under `second_uv_control`, the same preview writes zero
    /// there, as before.
    #[test]
    fn h4_vertices_carry_the_raw_second_uv() {
        let mut preview = blam_sim::models::models::LoadedRenderModel {
            vertices: vec![
                vertex([0.0, 1.0, 0.0], [0.0; 4], [1.0, 0.0, 0.0, 0.0]),
                vertex([0.0, 1.0, 0.0], [0.0; 4], [1.0, 0.0, 0.0, 0.0]),
                vertex([0.0, 1.0, 0.0], [0.0; 4], [1.0, 0.0, 0.0, 0.0]),
            ],
            ..Default::default()
        };
        preview.h4.texcoord1 = vec![[0.125, 0.75], [2.5, -1.0]];
        let stride = H4_SKINNED_STRIDE as usize;
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let build = || h4_skinned_vertices_with(&preview.vertices, &|i| h4_vertex_extra(&preview, i), 69).unwrap();
        let bytes = build();
        assert_eq!((float(&bytes, 32), float(&bytes, 36)), (0.5, 0.25), "the texcoord");
        assert_eq!((float(&bytes, 40), float(&bytes, 44)), (0.125, 0.75), "the raw second UV");
        assert_eq!((float(&bytes, stride + 40), float(&bytes, stride + 44)), (2.5, -1.0));
        assert_eq!((float(&bytes, 2 * stride + 40), float(&bytes, 2 * stride + 44)), (0.0, 0.0), "past the side vector");
        second_uv_control::set_zero(true);
        let control = build();
        second_uv_control::set_zero(false);
        assert_eq!((float(&control, 40), float(&control, stride + 40)), (0.0, 0.0), "control: the zero second UV");
    }
}

/// The gate: Halo 4 objects drawn by the GL preview and by this frame from
/// the same loaded frame and camera, in the plain look (the object's Halo 4
/// lights, cheap lights, flares, tracers, particles, gen3 effects and screen
/// effects dropped from both; no
/// bloom, shadow or camo), compared pixel by pixel as B-5's and R-B's gates
/// compare: a pixel matches when every channel is within one 8-bit step;
/// over the pixels either picture draws at least [`DRAWN_MATCH`] must match.
/// The control, which must fail it, is the frame from a camera turned 0.3
/// radians.
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::gates::compare;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::FrameStats;
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;

    const OBJECTS: [(&str, &str); 2] =
        [("objects\\characters\\storm_masterchief\\storm_masterchief", "biped"), ("objects\\vehicles\\human\\storm_warthog\\storm_warthog", "vehicle")];

    /// What the plain look leaves out of both pictures.
    const PLAIN_DROPPED: [&str; 10] =
        ["h4.lights", "h4.cheap_lights", "h4.flares", "h4.tracers", "particles", "gen3.cheap_emitters", "gen3.flares", "gen3.light_volumes", "gen3.strips", "gen3.screen_effects"];

    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, usize) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0, 0);
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                if a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE) {
                    matched += 1;
                }
            }
        }
        (union, matched)
    }

    /// The pixels where `a` and `b` differ past the tolerance in a channel.
    fn changed(a: &[u8], b: &[u8]) -> Vec<usize> {
        let tolerance = TOLERANCE * 255.0;
        (0..a.len().min(b.len()) / 4).filter(|&at| a[at * 4..at * 4 + 4].iter().zip(&b[at * 4..at * 4 + 4]).any(|(x, y)| f32::from(x.abs_diff(*y)) > tolerance)).collect()
    }

    /// Over `pixels`: the share where `ours` is within the tolerance of
    /// `gl`, and the mean signed difference (ours − GL, 8-bit steps) per
    /// channel over the rest.
    fn match_over(gl: &[u8], ours: &[u8], pixels: &[usize]) -> (f64, [f64; 4]) {
        let missed = changed(gl, ours);
        let missed: std::collections::HashSet<usize> = missed.into_iter().collect();
        let mut sums = [0.0f64; 4];
        let mut misses = 0usize;
        for &at in pixels {
            if missed.contains(&at) {
                misses += 1;
                for (channel, sum) in sums.iter_mut().enumerate() {
                    *sum += f64::from(ours[at * 4 + channel]) - f64::from(gl[at * 4 + channel]);
                }
            }
        }
        let share = if pixels.is_empty() { 1.0 } else { 1.0 - misses as f64 / pixels.len() as f64 };
        (share, sums.map(|sum| sum / misses.max(1) as f64))
    }

    /// The fewest pixels a feature's own stages must change for its
    /// own-stages control to say anything.
    const FEWEST_FEATURE_PIXELS: usize = 100;

    /// Per object material, how many drawn pixels differ where removing that
    /// material changes the wgpu picture (what to look at first).
    #[allow(clippy::too_many_arguments)]
    fn breakdown(model: &str, built: &H4ObjectScene, frame: &ModelGpuFrame, gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, view: &View, gl: &[u8], ours: &[u8]) {
        let tolerance = (TOLERANCE * 255.0).floor() as u8;
        let differs = |at: usize| gl[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).any(|(x, y)| x.abs_diff(*y) > tolerance);
        let mut counted = vec![false; ours.len() / 4];
        for material in 0..built.materials.len() as u32 {
            let desc_mesh = &built.scene.meshes[0].desc;
            let parts = desc_mesh.parts.iter().filter(|part| part.material.0 != material).cloned().collect();
            let mut materials: Vec<MaterialEntry> = built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect();
            materials.push(MaterialEntry { passes: built.composite.clone() });
            let scene = Scene {
                meshes: vec![MeshEntry { desc: MeshDesc { parts, ..desc_mesh.clone() } }, MeshEntry { desc: built.scene.meshes[1].desc.clone() }],
                instances: built.scene.instances.clone(),
                objects: Vec::new(),
                materials,
                constants: Default::default(),
                bounds: built.scene.bounds,
                moving: Default::default(),
            };
            let (missing, _) = draw_scene(gpu, caches, desc, &scene, &built.visible(), view);
            let mut owned_differing = 0;
            for (at, seen) in counted.iter_mut().enumerate() {
                if !*seen && ours[at * 4..at * 4 + 4] != missing[at * 4..at * 4 + 4] {
                    *seen = true;
                    if differs(at) {
                        owned_differing += 1;
                    }
                }
            }
            if owned_differing > 0 {
                let (index, material) = &built.materials[material as usize];
                let path = frame.preview.materials.get(*index).map_or("?", |known| known.shader_path.as_str());
                eprintln!("NOTE {model}:   {owned_differing} differing pixels: {path} {:?}", material.entries());
            }
        }
    }

    #[test]
    fn halo4_objects_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_objects_match_the_gl_preview: kit skipped (no Halo 4 kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("halo4_objects_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        for (model, kind) in OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::Halo4);
            options.dropped = PLAIN_DROPPED.map(str::to_owned).to_vec();
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let mut shaders = H4Shaders::new(&source);
            let grading = frame.preview.h4.color_grading.as_ref().and_then(|(image, ..)| match &**image {
                Image::Volume { width, height, depth, .. } => Some([*width, *height, *depth]),
                _ => None,
            });
            let settings = H4CompositeSettings::new(&Gen3ScreenSettings::default(), grading);
            let built = match h4_object_scene(&source, frame, &mut shaders, DepthConvention::GlFixup, &settings) {
                Ok(built) => built,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            for note in &built.notes {
                eprintln!("NOTE {model}: {note}");
            }
            eprintln!("NOTE {model}: {} materials, {} parts, grading {grading:?}", built.materials.len(), built.scene.meshes[0].desc.parts.len());
            built.bake(frame, SHOT_SIZE);
            let background = frame.background;
            let view = View::of_orbit(&frame.camera, SHOT_SIZE);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            built.register(&mut caches.shaders);
            let desc = h4_object_frame(background);
            let visible = built.visible();
            let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &visible, &view);
            let gl = golden_pixels("halo4_objects", &shot, &options, &ours);
            eprintln!(
                "NOTE {model}: {} draws, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
                stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
            );
            let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
            let whole = compare(&gl, &ours, TOLERANCE);
            let (union, matched) = drawn_match(&gl, &ours, background_bytes);
            let drawn = matched as f64 / union.max(1) as f64;
            eprintln!(
                "NOTE {model}: {} of {} pixels within {TOLERANCE}, largest {:.4}; drawn: {matched} of {union} ({:.2}%)",
                whole.pixels - whole.differing,
                whole.pixels,
                whole.max,
                100.0 * drawn
            );
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            built.bake(&turned, SHOT_SIZE);
            let (control, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &visible, &View::of_orbit(&turned.camera, SHOT_SIZE));
            built.bake(frame, SHOT_SIZE);
            let (control_union, control_matched) = drawn_match(&gl, &control, background_bytes);
            let control_drawn = control_matched as f64 / control_union.max(1) as f64;
            eprintln!("NOTE {model}: control (turned 0.3 rad) drawn match {:.2}%", 100.0 * control_drawn);
            if stats.draws > 0 && drawn < DRAWN_MATCH {
                breakdown(model, &built, frame, gpu, &mut caches, &desc, &view, &gl, &ours);
            }
            if stats.draws == 0 {
                failures.push(format!("{model}: the wgpu picture drew nothing"));
                continue;
            }
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if union < 1000 {
                failures.push(format!("{model}: only {union} pixels drawn"));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if control_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control_drawn));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The composite's settings for `frame`'s lookup, as the plain gate's.
    fn composite_settings(frame: &ModelGpuFrame) -> H4CompositeSettings {
        let grading = frame.preview.h4.color_grading.as_ref().and_then(|(image, ..)| match &**image {
            Image::Volume { width, height, depth, .. } => Some([*width, *height, *depth]),
            _ => None,
        });
        H4CompositeSettings::new(&Gen3ScreenSettings::default(), grading)
    }

    /// One feature's gate (SW-H4): over `candidates`, the GL preview's
    /// picture with the feature on against this frame's with it on (it must
    /// match as the plain gate's does), with it off (the control: it must
    /// not, on at least one candidate, or no candidate shows the feature)
    /// and from a camera turned 0.3 radians (it must not match). A
    /// candidate the feature is not on for (`holds`) is skipped and said.
    struct FeatureGate {
        name: &'static str,
        candidates: &'static [(&'static str, &'static str)],
        /// The shot's options with the feature on, given the kit and the
        /// shot (a gate that frames its candidate reads it first).
        on: fn(&TagSource, &Shot, &mut ShotOptions),
        off: fn(H4ObjectFeatures) -> H4ObjectFeatures,
        holds: fn(&H4ObjectFeatures) -> bool,
        /// The feature's own stages: a second control draws the feature-on
        /// frame without them, and it too must disagree, or the matching
        /// picture does not show the feature (a feature that only shows what
        /// lies behind it, the camo, would match by drawing nothing).
        /// Empty: no such control.
        own_stages: &'static [&'static str],
    }

    /// One picture of this frame: its pixels, stats, and the scene's notes
    /// with how many light slots drew; the stages named in `without` left
    /// out. With the frame's grid shown, the GL preview's ground grid is
    /// drawn first, as `begin_drawing` lays it in the scene target before
    /// the game's passes, and the composite is laid over it rather than over
    /// a fresh clear (`premultiplied_over`).
    ///
    /// The grid's depth stays (S2-H4): the GL preview's gen3 targets are
    /// made on the scene's depth (`Gen3Targets::new`) and its gen3 passes
    /// clear no depth (`Gen3State::albedo`: "the depth it shares with the
    /// scene is kept"), so the grid's lines hide what lies behind them, and
    /// the composite's coverage test (`drawn = scene_depth < 1`, the depth
    /// copied from the lit target, `object_depth`) counts the lines as drawn:
    /// it lays the graded accumulation there (the lookup's black) at alpha
    /// 1 over them. At the switch round the albedo stage cleared the depth,
    /// so the lines stayed grey here and every drawn pixel differed (0.00%
    /// with and without the camo's stages).
    fn feature_picture(
        source: &TagSource,
        gpu: &Gpu,
        caches: &mut ResourceCaches,
        frame: &ModelGpuFrame,
        features: H4ObjectFeatures,
        without: &[&str],
    ) -> Result<(Vec<u8>, FrameStats, Vec<String>), String> {
        use blam_render::render::render_plain_object::PLAIN_GRID;
        use blam_render::render::render_plain_object::clear_stage;
        use blam_render::render::render_plain_object::grid_stage;
        use blam_render::render::render_plain_object::plain_object_scene;
        let mut shaders = H4Shaders::new(source);
        let settings = composite_settings(frame);
        let built = h4_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, &settings, features)?;
        built.register(&mut caches.shaders);
        built.bake(frame, SHOT_SIZE);
        let mut desc = built.frame_desc(frame.background);
        let mut scene = Scene {
            meshes: built.scene.meshes.clone(),
            instances: built.scene.instances.clone(),
            objects: Vec::new(),
            materials: built.scene.materials.iter().map(|entry| MaterialEntry { passes: Arc::clone(&entry.passes) }).collect(),
            constants: Default::default(),
            bounds: built.scene.bounds,
            moving: Default::default(),
        };
        let mut visible = built.visible();
        if frame.show_grid {
            let plain = plain_object_scene(frame);
            plain.bake(frame);
            let base = scene.instances.len() as u32;
            plain.merge_into(&mut scene, &mut visible);
            // The grid alone of the plain scene.
            visible.instances.retain(|&(at, _)| at < base || scene.instances[at as usize].tags == PLAIN_GRID);
            if let Some(composite) = desc.stages.iter_mut().find(|stage| stage.name == "composite") {
                composite.clear = None;
            }
            // The albedo keeps clearing its own targets, not the depth.
            if let Some(albedo) = desc.stages.iter_mut().find(|stage| stage.name == "albedo")
                && let Some(clear) = albedo.clear.as_mut()
            {
                clear.depth = None;
                clear.stencil = None;
            }
            desc.stages.splice(0..0, [clear_stage(frame.background), grid_stage()]);
        }
        desc.stages.retain(|stage| !without.contains(&stage.name));
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let (pixels, stats) = draw_scene(gpu, caches, &desc, &scene, &visible, &view);
        let mut notes = built.notes.clone();
        if let Some(lights) = &built.lights {
            notes.push(format!("{} of {} light slots drew", lights.slots.iter().filter(|slot| slot.light().is_some()).count(), lights.slots.len()));
        }
        notes.push(format!("{} stages: {:?}", desc.stages.len(), desc.stages.iter().map(|stage| stage.name).collect::<Vec<_>>()));
        Ok((pixels, stats, notes))
    }

    fn run_feature_gate(gate: &FeatureGate) {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("{}: kit skipped (no Halo 4 kit)", gate.name);
            return;
        };
        let Some(gpu) = device::gpu_for(gate.name) else {
            return;
        };
        let mut failures = Vec::new();
        let mut shown = 0;
        for &(model, kind) in gate.candidates {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::Halo4);
            options.dropped = PLAIN_DROPPED.map(str::to_owned).to_vec();
            (gate.on)(&source, &shot, &mut options);
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let features = H4ObjectFeatures::of(frame);
            if !(gate.holds)(&features) {
                eprintln!("NOTE {}: {model}: the feature is not on for it ({features:?}): skipped", gate.name);
                continue;
            }
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let (ours, stats, notes) = match feature_picture(&source, gpu, &mut caches, frame, features, &[]) {
                Ok(picture) => picture,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let gl = golden_pixels(gate.name, &shot, &options, &ours);
            let share = |pixels: &[u8]| {
                let (union, matched) = drawn_match(&gl, pixels, background);
                (union, matched as f64 / union.max(1) as f64)
            };
            for note in &notes {
                eprintln!("NOTE {} {model}: {note}", gate.name);
            }
            eprintln!(
                "NOTE {} {model}: {} draws, {} waiting, {} failed, {} without pass, {} missing textures, errors {:?}",
                gate.name, stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.missing_textures, stats.errors
            );
            let off = feature_picture(&source, gpu, &mut caches, frame, (gate.off)(features), &[]).map(|(pixels, ..)| pixels);
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            let turned = feature_picture(&source, gpu, &mut caches, &turned, features, &[]).map(|(pixels, ..)| pixels);
            // The feature-on frame without the feature's own stages.
            let bare = (!gate.own_stages.is_empty()).then(|| feature_picture(&source, gpu, &mut caches, frame, features, gate.own_stages).map(|(pixels, ..)| pixels));
            let (union, drawn) = share(&ours);
            let off_drawn = off.as_deref().map_or(1.0, |pixels| share(pixels).1);
            let turned_drawn = turned.as_deref().map_or(1.0, |pixels| share(pixels).1);
            // The own-stages control over the pixels those stages change:
            // there the picture without them must not match GL (S2-H4: over
            // the whole picture a grid behind a small object matches anyway).
            let bare_drawn = bare.as_ref().map(|bare| {
                bare.as_deref().map_or((0, 1.0, 1.0), |pixels| {
                    let own = changed(&ours, pixels);
                    (own.len(), match_over(&gl, pixels, &own).0, match_over(&gl, &ours, &own).0)
                })
            });
            eprintln!(
                "NOTE {} {model}: drawn match {:.2}% of {union}; feature off {:.2}%; turned 0.3 rad {:.2}%; without its own stages {}",
                gate.name,
                100.0 * drawn,
                100.0 * off_drawn,
                100.0 * turned_drawn,
                bare_drawn.map_or_else(
                    || "(no such control)".to_owned(),
                    |(count, bare, ours)| format!("they change {count} pixels: there {:.2}% match without them, {:.2}% with", 100.0 * bare, 100.0 * ours)
                )
            );
            // Where the mismatches lie: on the pixels the feature changes
            // (ours on against ours off) or elsewhere, and which way.
            if let Ok(off_pixels) = &off {
                let feature = changed(&ours, off_pixels);
                let in_feature: std::collections::HashSet<usize> = feature.iter().copied().collect();
                let drawn_px = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
                let rest: Vec<usize> = (0..ours.len() / 4).filter(|at| !in_feature.contains(at) && (drawn_px(&gl[at * 4..at * 4 + 4]) || drawn_px(&ours[at * 4..at * 4 + 4]))).collect();
                let (on_feature, feature_mean) = match_over(&gl, &ours, &feature);
                let (on_rest, rest_mean) = match_over(&gl, &ours, &rest);
                eprintln!(
                    "NOTE {} {model}: the feature changes {} pixels, {:.2}% match there (misses ours−GL {:.2?} steps); {} other drawn pixels, {:.2}% match (misses {:.2?})",
                    gate.name,
                    feature.len(),
                    100.0 * on_feature,
                    feature_mean,
                    rest.len(),
                    100.0 * on_rest,
                    rest_mean
                );
            }
            if stats.draws == 0 {
                failures.push(format!("{model}: the wgpu picture drew nothing"));
                continue;
            }
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if union < 1000 {
                failures.push(format!("{model}: only {union} pixels drawn"));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match with the feature on, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * turned_drawn));
            }
            if off.is_err() || turned.is_err() || bare.as_ref().is_some_and(Result::is_err) {
                failures.push(format!("{model}: a control did not build"));
            }
            if let Some((count, share, _)) = bare_drawn
                && (count < FEWEST_FEATURE_PIXELS || share >= DRAWN_MATCH)
            {
                failures.push(format!(
                    "{model}: the feature's own stages {:?} change {count} pixels, where the picture without them matches {:.2}%: the gate cannot see the feature",
                    gate.own_stages,
                    100.0 * share
                ));
            }
            if off_drawn < DRAWN_MATCH {
                shown += 1;
            } else {
                eprintln!("NOTE {} {model}: with the feature off the picture still matches: it shows too little here", gate.name);
            }
        }
        if shown == 0 {
            failures.push("no candidate shows the feature: its off control never disagreed".to_owned());
        }
        assert!(failures.is_empty(), "{}: {}", gate.name, failures.join("\n"));
    }

    /// H2AMP's storm_masterchief, variant `spartan_iv` (the user's report).
    /// Its `h2a_spartan_var1_decals` material (`decals\base`, alpha blend)
    /// was refused, and its 5 visible batches were left out. They now draw as
    /// [`ALBEDO_DECAL`] in the albedo decals stage
    /// (`c_object_renderer::render_albedo_decals`). The notes no longer
    /// refuse the decal or leave batches out.
    ///
    /// The control is the same frame without [`ALBEDO_DECAL_STAGE`]. The
    /// decals must change some pixels, all on the object except one-pixel
    /// cracks between its meshes that a decal bridges (see the check).
    ///
    /// `H2AOBJ_OUT=<folder>` writes both pictures there.
    #[test]
    fn h2amp_object_decals_draw_in_the_albedo_decals_stage() {
        const NAME: &str = "h2amp_object_decals_draw_in_the_albedo_decals_stage";
        let Some(source) = kit_source(GameId::Halo2Amp) else { return };
        let Some(gpu) = device::gpu_for(NAME) else { return };
        let shot = Shot {
            model: "objects\\characters\\storm_masterchief\\storm_masterchief".to_owned(),
            shaders: true,
            lights: true,
            yaw: 0.0,
            pitch: 0.1,
            kind: Some("biped".to_owned()),
        };
        let mut options = ShotOptions::new(GameId::Halo2Amp);
        options.variant = Some("spartan_iv".to_owned());
        options.dropped = PLAIN_DROPPED.map(str::to_owned).to_vec();
        let loaded = shot_frame(&source, &shot, &options);
        let frame = &loaded.frame;
        let features = H4ObjectFeatures::of(frame);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let (ours, stats, notes) = feature_picture(&source, gpu, &mut caches, frame, features, &[]).expect("the scene builds");
        let (bare, ..) = feature_picture(&source, gpu, &mut caches, frame, features, &[ALBEDO_DECAL_STAGE]).expect("the control builds");
        for note in &notes {
            eprintln!("NOTE {NAME}: {note}");
        }
        if let Some(folder) = std::env::var_os("H2AOBJ_OUT").map(std::path::PathBuf::from) {
            let _ = std::fs::create_dir_all(&folder);
            crate::app::model_preview::next::harness::object_shot::save_png(&folder.join("decals.png"), &ours, SHOT_SIZE);
            crate::app::model_preview::next::harness::object_shot::save_png(&folder.join("no_decals.png"), &bare, SHOT_SIZE);
        }
        assert!(stats.pipelines_failed == 0 && stats.errors.is_empty(), "{} pipelines failed: {:?}", stats.pipelines_failed, stats.errors);
        assert!(!notes.iter().any(|note| note.contains("a decal draws into the albedo target")), "the decal is still refused: {notes:?}");
        assert!(!notes.iter().any(|note| note.contains("have no Halo 4 material")), "batches are still left out: {notes:?}");
        let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
        let drawn = |pixels: &[u8], at: usize| pixels[at * 4..at * 4 + 3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let own = changed(&ours, &bare);
        eprintln!("NOTE {NAME}: the decals change {} pixels", own.len());
        assert!(own.len() >= 100, "the decals change only {} pixels", own.len());
        // A decal mesh can bridge a one-pixel crack between armour meshes
        // (binary 14:55: (478, 196), background inside armour on all sides).
        // The game draws it there too: depth passes over the cleared far
        // plane, and stencil mode 29 tests only bit 7, which the background
        // lacks as well. So a changed pixel off the object must be such a
        // crack, mostly surrounded by object, and such pixels must be rare.
        let width = SHOT_SIZE[0] as usize;
        let enclosed = |at: usize| {
            let (x, y) = ((at % width) as i64, (at / width) as i64);
            let around = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];
            around
                .iter()
                .filter(|(dx, dy)| {
                    let (nx, ny) = (x + dx, y + dy);
                    nx >= 0 && ny >= 0 && (nx as usize) < width && ((ny as usize) * width + nx as usize) * 4 < bare.len() && drawn(&bare, (ny as usize) * width + nx as usize)
                })
                .count()
                >= 6
        };
        let off: Vec<usize> = own.iter().copied().filter(|&at| !drawn(&bare, at)).collect();
        eprintln!("NOTE {NAME}: {} of them off the object: {:?}", off.len(), off.iter().map(|at| (at % width, at / width)).collect::<Vec<_>>());
        assert!(off.iter().all(|&at| enclosed(at)), "a decal pixel lies off the object, outside any crack");
        assert!(off.len() * 100 <= own.len(), "{} of {} decal pixels lie off the object", off.len(), own.len());
    }

    /// The self shadow (`H2_SHOT_SHADOW`): a biped (normal test), a weapon
    /// (the blob), a vehicle.
    #[test]
    fn halo4_object_self_shadow_matches_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_self_shadow_matches_the_gl_preview",
            candidates: &[
                ("objects\\characters\\storm_masterchief\\storm_masterchief", "biped"),
                ("objects\\weapons\\rifle\\storm_assault_rifle\\storm_assault_rifle", "weapon"),
                ("objects\\vehicles\\human\\storm_warthog\\storm_warthog", "vehicle"),
            ],
            on: |_, _, options| options.shadow = true,
            off: |features| H4ObjectFeatures { self_shadow: false, ..features },
            holds: |features| features.self_shadow,
            own_stages: &[],
        });
    }

    /// The bloom (`H2_SHOT_BLOOM`), its curve graded by the lookup.
    #[test]
    fn halo4_object_bloom_matches_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_bloom_matches_the_gl_preview",
            candidates: &[("objects\\characters\\storm_masterchief\\storm_masterchief", "biped"), ("objects\\vehicles\\human\\storm_warthog\\storm_warthog", "vehicle")],
            on: |_, _, options| options.bloom = true,
            off: |features| H4ObjectFeatures { bloom: false, ..features },
            holds: |features| features.bloom,
            own_stages: &[],
        });
    }

    /// The object's own lights, with the plain look's other drops: the
    /// forge's white light (a physically correct point, lit from the first
    /// frame: `h4::lights`' kit test) and red light, and two objects whose
    /// lights sit off their surfaces. At the switch round both forge lights
    /// changed no pixel in either picture (white: its one slot drew, the
    /// feature-off picture matched GL 100%; red: its light is off at rest),
    /// so no candidate showed the feature: the gun rack (its `cheaplight`
    /// marker's `crate_h_gunrack_sidelight` light and its `interior_light`
    /// marker's cheap light, attached by `crate_h_gun_rack_1.crate`) and the
    /// large generator (`fx_core_light`'s `core_light`) are added.
    #[test]
    fn halo4_object_lights_match_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_lights_match_the_gl_preview",
            candidates: &[
                ("objects\\levels\\forge\\ff_light_white\\ff_light_white", "crate"),
                ("objects\\levels\\forge\\ff_light_red\\ff_light_red", "crate"),
                ("objects\\gear\\human\\military\\crate_h_gun_rack_1\\crate_h_gun_rack_1", "crate"),
                ("objects\\props\\human\\unsc\\generator_x_large\\generator_x_large", "machine"),
            ],
            on: |_, _, options| options.dropped.retain(|name| name != "h4.lights" && name != "h4.cheap_lights"),
            off: |features| H4ObjectFeatures { lights: false, ..features },
            holds: |features| features.lights,
            own_stages: &[],
        });
    }

    /// Full camo (`H2_SHOT_CAMO`): the kit's camo at full is fully
    /// transparent, so the object draws only as camo over the picture
    /// behind it, the nearest part alone (the depth stage). Over the flat
    /// background that picture is the background (switch round: 0 pixels
    /// drawn in GL and here), so the ground grid is drawn behind it in both
    /// (`H2_SHOT_GRID`): the camo bends the grid's lines. The feature-off
    /// control draws the object lit; the second control leaves the camo's
    /// stages out (the object hidden, the grid straight) and must disagree
    /// too.
    #[test]
    fn halo4_object_camo_matches_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_camo_matches_the_gl_preview",
            candidates: &[("objects\\characters\\storm_masterchief\\storm_masterchief", "biped"), ("objects\\characters\\storm_elite_ai\\storm_elite_ai", "biped")],
            on: |_, _, options| {
                options.camo = true;
                options.grid = true;
            },
            off: |features| H4ObjectFeatures { camo: false, ..features },
            holds: |features| features.camo,
            own_stages: &["halo4 camo copy", "halo4 camo depth", "halo4 camo"],
        });
    }

    /// The shield impact at half damage (`current_shield_damage` forced to
    /// 0.5: `h4::shield`'s kit test shows both bipeds' shields there).
    #[test]
    fn halo4_object_shield_matches_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_shield_matches_the_gl_preview",
            candidates: &[("objects\\characters\\storm_masterchief\\storm_masterchief", "biped"), ("objects\\characters\\storm_elite_ai\\storm_elite_ai", "biped")],
            on: |_, _, options| options.forced.push((blam_sim::objects::damage_reach::SHIELD_DAMAGE.to_owned(), 0.5)),
            off: |features| H4ObjectFeatures { shield: false, ..features },
            holds: |features| features.shield,
            own_stages: &[],
        });
    }

    /// The object's light volumes and point-to-point tracers (S2-H4), with
    /// the plain look's other drops, at one second: the mounted plasma
    /// turret's tripod light volume (`tripod_light_volume.effect` at its
    /// `fx_light_volume` marker; `h4::effects::light_volumes`' kit test
    /// draws that volume at rest) and the pawn's hard-light tracer
    /// (`pawn_tracer.effect`, the biped's attachment; skipped, said, if it
    /// trails).
    #[test]
    fn halo4_object_strips_match_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_strips_match_the_gl_preview",
            candidates: &[
                ("objects\\vehicles\\covenant\\turrets\\plasma_turret\\plasma_turret_mounted", "vehicle"),
                ("objects\\characters\\storm_pawn\\storm_pawn", "biped"),
            ],
            on: |_, _, options| {
                options.dropped.retain(|name| name != "gen3.light_volumes" && name != "h4.tracers");
                options.time = 1.0;
            },
            off: |features| H4ObjectFeatures { strips: false, ..features },
            holds: |features| features.strips,
            own_stages: &[],
        });
    }

    /// The holograms (S4-H4): Cortana's biped (its scenery hangs a missing
    /// effect, `objects\characters\cortana\fx\cortana_active`), in the
    /// plain look (the GL preview always draws holograms; `holds` skips one
    /// whose materials do not draw as holograms, and says so). Her four
    /// materials' shaders carry `material_shader_flags` `is_hologram`
    /// (`xsrf_cortana_default`, `_eyes`) and `is_blended_hologram`
    /// (`xsrf_cortana_hair_blend`), so `RenderHolograms` draws all of her,
    /// the hair in the blend pass too. F5-H4RE: the round-4 candidates
    /// (`objects\cinematics\hologram_{pelican,knight,halo_ring}`) are
    /// `srf_halogram`, whose kit `flags` are 0: the game draws them as
    /// ordinary opaque materials, and so did both previews (`holds` skipped
    /// all three). The kit's hologram shaders are the six named in
    /// `notes-f5-h4re.md`; Cortana is the one object drawn by them alone.
    /// The feature-off control leaves the holograms out; the second control drops the
    /// combine, so the composite adds nothing, and must disagree too.
    #[test]
    fn halo4_object_holograms_match_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_holograms_match_the_gl_preview",
            candidates: &[("objects\\characters\\storm_cortana\\storm_cortana", "biped")],
            on: |_, _, _| {},
            off: |features| H4ObjectFeatures { holograms: false, ..features },
            holds: |features| features.holograms,
            own_stages: &[super::super::object_holograms::COMBINE_STAGE],
        });
    }

    /// The object's particles: FX-4's gated smoke (`effects::halo4_material`'s
    /// object gate), at 2 s, framed as that gate frames it (8 units out from
    /// a focus two units up), with the plain look's other drops. FX-4's
    /// reported sparks are not a candidate: at 2 s neither picture draws a
    /// particle of them (switch round: 3 systems, 0 slots, 0 particles, 0
    /// pixels in GL and here), which FX-4's gate reports and does not gate.
    #[test]
    fn halo4_object_particles_match_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_particles_match_the_gl_preview",
            candidates: &[("fx\\reach\\fx_library\\ambient\\smoke\\smoke_light_large\\smoke_light_large", "effect_scenery")],
            on: |source, shot, options| {
                use crate::app::model_preview::common::camera::{PERSPECTIVE_FOV_Y, preview_center_radius};
                options.dropped.retain(|name| name != "particles");
                options.time = 2.0;
                let probe = shot_frame(source, shot, options);
                let (_, radius) = preview_center_radius(&probe.frame.preview);
                let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
                options.scale = Some(fit / 8.0);
                options.focus = Some([0.0, 0.0, 2.0]);
            },
            off: |features| H4ObjectFeatures { particles: false, ..features },
            holds: |features| features.particles,
            own_stages: &[],
        });
    }
}
