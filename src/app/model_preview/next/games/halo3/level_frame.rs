//! Halo 3's level frame on the wgpu renderer: the stage table of the
//! digest's §2 as data, the structure's materials (the kit's own render
//! methods, translated by S-2), the per-draw blocks they read, the vertex
//! records they draw, and the slots other layers (placements, decals,
//! water, decorators, transparents) add their stages to. Owned by B-6.
//!
//! The frame (`c_player_view::render`, MCC `0x180285378`; 1-h3-level.md
//! §1.2), as [`halo3_frame`] lays it out:
//!
//! | # | Stage | Targets | Draws |
//! |---|---|---|---|
//! | 0 | clear | HDR, albedo, normal, dark, depth | — |
//! | 1 | albedo (`render_albedo` `0x180284D34`) | albedo + normal, depth written | structure, instances, objects, sky: entry `albedo`; then [`Halo3Slot::Albedo`] (decorators, decals pass 0) |
//! | 4 | static lighting (`render_static_lighting` `0x180284A08`) | HDR + dark, depth read | the same, each part's lit entry ([`STATIC_LIGHTING`]); then [`Halo3Slot::StaticLighting`] (decals pass 1) |
//! | 5–6 | shadows, lights | layers' | [`Halo3Slot::Shadows`], [`Halo3Slot::Lights`] |
//! | 8 | water | layers' | [`Halo3Slot::Water`] |
//! | 10 | transparents (`render_transparents` `0x180283B84`) | HDR + dark | [`Halo3Slot::Transparents`], then the sorted transparent parts ([`TRANSPARENT`]), then [`Halo3Slot::AfterTransparents`] (flares, patchy fog) |
//! | 1b | SSAO (`render_ssao`, only with the console's `ssao_enable`) | bloom source, bloom b, albedo (multiply) | `camera_fx::SsaoChain` |
//! | 16 | post (`postprocess_player_view`) | frame targets → LDR | `camera_fx::PostChain` (the grading LUT in the composite) |
//! | 16b | lightshafts (when the tag enables them) | composite → albedo, bloom source/a, scene copy → LDR | `camera_fx::LightshaftChain` |
//!
//! Choices a reader should know:
//! - An opaque method's lit passes read the albedo stage's targets back
//!   (`albedo_texture`, `normal_texture`: [`albedo_stage_texture`]), as the
//!   game does; that is how the post-albedo decals reach the picture. Only
//!   blended methods compute their own albedo (`maybe_calc_albedo` with
//!   `actually_calc_albedo` = 1).
//! - The HDR target is `Rgba16Float`: it holds the lit pass's RT0 (`E·L`)
//!   unclamped, so the composite clamps it for "LDR" and the threshold reads
//!   it for "HDR"; RT1 (`E·L/128`) still has a target so the pass's second
//!   output is bound.
//! - Each frame target has its own format ([`frame_targets`]): B-2 shares a
//!   frame's targets by format.
//! - Vertices are decompressed floats ([`base_layout`]): the passes see
//!   identity compression (`Position_Compression_Scale` 1, offset 0,
//!   `UV_Compression_Scale_Offset` (1, 1, 0, 0)), and a rigid draw's node 0
//!   is its instance's matrix.
//! - `View_Projection` is the camera's with y turned over (B-2's plain
//!   shaders turn clip y the same way: the clip space keeps OpenGL's
//!   orientation under `FrontFace::Cw`) and, under direct depth, no GL z
//!   fix-up.

use blam_sim::render::render_blend::RenderMethodDefinitionBlend;
use blam_sim::bitmaps::bitmap_images::LodBias;
use crate::app::model_preview::next::games::halo4::materials::LOD_BIAS_SUFFIX;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, RwLock};

use blam_sim::scenario::scenario_lightmap::PerVertexBlock;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::scenario::scenario_level_assembly::Halo3LevelAssembly;
use blam_sim::tag_files::TagRef;
use blam_tags::bitmap::{BitmapCurve, BitmapType, SubresourceOrder};
use blam_tags::math::RealPoint2d;
use blam_tags::render_method::{
    BitmapAddressMode, BitmapFilterMode, GlobalRenderMethodFlags, GlobalSortLayer, ParameterSource,
    RenderMethod, RenderMethodAnimatedParameterType, ResolvedRenderMethod, ResolvedValue,
};

use blam_sim::sky_atm::atmosphere::{self, AtmosphereConstants, LevelAtmosphere};
use super::camera_fx::{PostChain, PostShader};
use blam_sim::render::camera_fx_settings::{CameraFxLayer, CameraFxValues, PaletteOverride, SsaoConsole, camera_fx_values};
use super::cubemaps::{CubemapSource, cubemap_sampler};
use blam_sim::cubemaps::cubemap::{CubemapChoice, Halo3Cubemaps};
use blam_sim::render::lighting_interface::{Halo3Lighting, PerPixelLightmap, ProbeLighting};
use super::shaders::{Halo3Shaders, Halo3Vertex};
use blam_sim::sky_atm::atmosphere::{SkyLight, camera_bsp_sun, sky_lights};
use blam_sim::scenario::scenario_sky::visible_sky;
use crate::app::model_preview::gen3::materials::parameter_animations;
use blam_sim::render::parameter_animation_gen3::Gen3Animated;
use blam_sim::render::parameter_animation_gen3::Gen3Animation;
use blam_sim::render::render_blend::Gen3Blend;
use blam_tags::render_method::RenderMethodDefinition;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::{DepthConvention, Mat4};
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::StencilKey;
use blam_render::rasterizer::TextureKind;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_objects::ObjectInstance;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_plain::PlainMaterial;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_shade::hlsl::emit::Stage;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, UniformMember, ValueType, WgpuInterface};
use crate::core::source::TagSource;
#[cfg(test)]
use crate::app::model_preview::next::games::halo3::camera_fx::PostChainOf as _;

// ---------------------------------------------------------------------------
// Entries, slots, layers

/// Stage 1's entry: depth and the albedo/normal targets.
pub const ALBEDO: EntryName = EntryName("albedo");
/// Stage 4's entry: each material answers with the Halo 3 entry its part
/// draws its static lighting with (`static_per_pixel` rewritten per part,
/// `render_cluster_mesh_part` / `render_instance_mesh_part`).
pub const STATIC_LIGHTING: EntryName = EntryName("halo3_static_lighting");
/// Stage 10's entry for transparent parts: the same rewritten
/// `static_per_pixel` (`render_cluster_parts` callbacks, MCC `0x1802800D8`).
pub const TRANSPARENT: EntryName = EntryName("halo3_transparent");
/// The sky object's transparent parts' entry: their own sort, drawn first
/// in the transparents (`submit_and_render_sky(_render_sky_transparents)`
/// at the start of `c_player_view::render_transparents`, Ares
/// `render_player_view.cpp:746`, before the misc transparents, the effects
/// and the scene's sort). Only the sky's materials answer it, and they do
/// not answer [`TRANSPARENT`].
pub const SKY_TRANSPARENT: EntryName = EntryName("halo3_sky_transparent");

/// The stage drawing the sky's transparents ([`SKY_TRANSPARENT`]).
pub const SKY_TRANSPARENTS_STAGE: &str = "halo3 sky transparents";

/// What the default stages draw.
pub const SCENE_DRAWABLES: DrawableTags =
    DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE).union(DrawableTags::OBJECT).union(DrawableTags::SKY);

/// The stage of the shared transparent sort ([`TRANSPARENT`]).
pub const TRANSPARENTS_STAGE: &str = "halo3 transparents";

/// What the shared transparent sort draws: the scene's transparent parts,
/// patchy fog (tagged sky) and the level's effects. The engine adds every
/// particle emitter, beam, light volume and contrail to the same
/// `c_transparency_renderer` as the structure, object and patchy fog
/// elements, at its own sort point and its shader's sort layer (Ares
/// `particle_emitter.cpp:486`, `beams.cpp:877`, `light_volumes.cpp:873`,
/// `contrails.cpp:1065`); `render_effects(_effect_pass_transparent)` only
/// queues them before `sort` and `render` (`render_transparents`, MCC
/// `0x18068B3B0`, Ares `render_player_view.cpp:748`). Drawn in a stage
/// of their own before the sort, every effect lay under patchy fog
/// (guardian's man cannon beam, cut where the scene behind was far).
/// Their materials answer [`TRANSPARENT`] through
/// `halo3_compose::SortedEffect`.
pub const TRANSPARENTS_SELECT: DrawableTags = SCENE_DRAWABLES.union(DrawableTags::PARTICLES);

/// The frame's own targets.
pub const ALBEDO_TARGET: TargetRef = TargetRef::Frame(0);
pub const NORMAL_TARGET: TargetRef = TargetRef::Frame(1);
/// The lit pass's RT1, `E·L/128`.
pub const DARK_TARGET: TargetRef = TargetRef::Frame(2);
pub const BLOOM_SOURCE: TargetRef = TargetRef::Frame(3);
pub const BLOOM_A: TargetRef = TargetRef::Frame(4);
pub const BLOOM_B: TargetRef = TargetRef::Frame(5);
/// The copy of the lit colour water samples (`post_LDR`, 1-h3 B.2), in
/// the HDR target's format.
pub const SCENE_COPY: TargetRef = TargetRef::Frame(6);
/// The exposure surface (`aux_exposure_*`: 1 × 1, `R16G16B16A16F`), which
/// the meter reads back (`camera_fx::exposure_stage`, `super::exposure`).
pub const EXPOSURE_TARGET: TargetRef = TargetRef::Frame(7);
/// [`EXPOSURE_TARGET`]'s name, by which a frame's readers find it.
pub const EXPOSURE_TARGET_NAME: &str = "halo3 exposure";
/// `aux_small` and `aux_small2`: a quarter of the screen each way,
/// `R16G16B16A16F` (Ares `rasterizer_render_targets.cpp`): the small bloom
/// level, then the lightshafts' downsample and blurs.
pub const AUX_SMALL: TargetRef = TargetRef::Frame(8);
pub const AUX_SMALL2: TargetRef = TargetRef::Frame(9);
/// The threshold's small level, in the bloom source's format
/// (`R32G32B32A32F`: the HDR range the full-size form kept).
pub const AUX_SMALL_SOURCE: TargetRef = TargetRef::Frame(10);
/// `aux_tiny`, `aux_tiny2` (a sixteenth) and `aux_mini`, `aux_mini2` (a
/// sixty-fourth), `R16G16B16A16F`.
pub const AUX_TINY: TargetRef = TargetRef::Frame(11);
pub const AUX_TINY2: TargetRef = TargetRef::Frame(12);
pub const AUX_MINI: TargetRef = TargetRef::Frame(13);
pub const AUX_MINI2: TargetRef = TargetRef::Frame(14);
/// The last of the frame's own targets (the rig's come after it).
pub const LAST_FRAME_TARGET: TargetRef = AUX_MINI2;

/// `small` when the lightshafts run on the quarter surfaces, else `full`.
fn small_or(small: bool, small_target: TargetRef, full: TargetRef) -> TargetRef {
    if small { small_target } else { full }
}

/// Where a layer's stages go in the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Halo3Slot {
    /// Before the structure's albedo: decorators, the albedo stage's first
    /// draw (`c_structure_renderer::render_decorators`, MCC `0x18027F8B4`).
    AlbedoFirst,
    /// After the structure's albedo: decals pass 0.
    Albedo,
    /// After the structure's static lighting: decals pass 1.
    StaticLighting,
    /// Object shadows (stage 5).
    Shadows,
    /// Expensive lights (stage 6).
    Lights,
    /// Water (stage 8).
    Water,
    /// Before the sorted transparents: sky transparents, effects.
    Transparents,
    /// After them: lens flares, patchy fog.
    AfterTransparents,
}

/// What a layer (B-7's placements, B-8's water, decals, decorators, ...)
/// adds to the level. Mesh ids in `instances` and material ids in the
/// meshes' parts are the layer's own, from 0; [`Halo3Scene::add_layer`]
/// moves them past the scene's.
#[derive(Default)]
pub struct Halo3Layer {
    pub name: &'static str,
    pub meshes: Vec<MeshEntry>,
    pub materials: Vec<MaterialEntry>,
    pub instances: Vec<Instance>,
    pub objects: Vec<ObjectInstance>,
    pub stages: Vec<(Halo3Slot, StageDesc)>,
    /// Stages the layer's full-screen stages name.
    pub shaders: Vec<ShaderStage>,
    /// The layer's instances that move with the clock (layer-local
    /// indices; the scene's [`Scene::moving`] once added).
    ///
    /// [`Scene::moving`]: blam_render::render::render_scene::Scene::moving
    pub moving: std::collections::HashMap<u32, std::sync::Arc<dyn blam_render::render::render_scene::InstanceMotion>>,
}

/// A scene and the stages layers added to it.
#[derive(Default)]
pub struct Halo3Scene {
    pub scene: blam_render::render::render_scene::Scene,
    pub stages: Vec<(Halo3Slot, StageDesc)>,
    pub shaders: Vec<ShaderStage>,
    /// Layer names, in the order added.
    pub layers: Vec<&'static str>,
    /// Where each layer's instances and meshes sit in the scene, in the
    /// order added (the level names and picks them by it).
    pub spans: Vec<LayerSpan>,
}

/// A layer's instances and meshes in the scene.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayerSpan {
    pub name: &'static str,
    pub instances: std::ops::Range<u32>,
    pub meshes: std::ops::Range<u32>,
}

impl Halo3Scene {
    /// Record what was pushed into the scene since `instances`/`meshes`
    /// (the counts before) as the layer `name`: for content added without
    /// [`Self::add_layer`] (the placed objects).
    pub fn record_span(&mut self, name: &'static str, instances: u32, meshes: u32) {
        let span = LayerSpan {
            name,
            instances: instances..self.scene.instances.len() as u32,
            meshes: meshes..self.scene.meshes.len() as u32,
        };
        self.spans.push(span);
        self.layers.push(name);
    }

    /// Append `layer`, its mesh and material ids moved past the scene's.
    pub fn add_layer(&mut self, layer: Halo3Layer) {
        let mesh_base = self.scene.meshes.len() as u32;
        let instance_base = self.scene.instances.len() as u32;
        let material_base = self.scene.materials.len() as u32;
        for mut mesh in layer.meshes {
            for part in &mut mesh.desc.parts {
                part.material = MaterialId(part.material.0 + material_base);
            }
            self.scene.bounds = self.scene.bounds.union(mesh.desc.bounds);
            self.scene.meshes.push(mesh);
        }
        self.scene.materials.extend(layer.materials);
        for mut instance in layer.instances {
            instance.mesh.0 += mesh_base;
            self.scene.instances.push(instance);
        }
        self.scene.moving.extend(layer.moving.into_iter().map(|(local, motion)| (instance_base + local, motion)));
        self.scene.objects.extend(layer.objects);
        self.stages.extend(layer.stages);
        self.shaders.extend(layer.shaders);
        self.record_span(layer.name, instance_base, mesh_base);
    }
}

impl From<super::transparents::Layer> for Halo3Layer {
    /// B-8's layers (water, decals, decorators, patchy fog), their stages at
    /// the slots B-8 names.
    fn from(layer: super::transparents::Layer) -> Self {
        use super::transparents::FrameSlot;
        let slot = |s: FrameSlot| match s {
            FrameSlot::AlbedoFirst => Halo3Slot::AlbedoFirst,
            FrameSlot::AlbedoDecals => Halo3Slot::Albedo,
            FrameSlot::StaticLightingDecals => Halo3Slot::StaticLighting,
            FrameSlot::Water => Halo3Slot::Water,
            FrameSlot::Transparents => Halo3Slot::Transparents,
        };
        Halo3Layer {
            name: layer.name,
            meshes: layer.scene.meshes,
            materials: layer.scene.materials,
            instances: layer.scene.instances,
            objects: layer.scene.objects,
            stages: layer.stages.into_iter().map(|s| (slot(s.slot), s.stage)).collect(),
            shaders: layer.shaders,
            moving: layer.scene.moving,
        }
    }
}

/// The frame's targets as B-8's layers use them.
pub fn layer_targets() -> super::transparents::LayerTargets {
    super::transparents::LayerTargets {
        albedo: vec![ALBEDO_TARGET, NORMAL_TARGET],
        lit: vec![TargetRef::Hdr, DARK_TARGET],
        depth: TargetRef::Depth,
        scene_copy: SCENE_COPY,
    }
}

// ---------------------------------------------------------------------------
// The frame

/// The frame's own targets: albedo `Rgba8Unorm` and normal `Rgb10a2Unorm`
/// (MCC's, 1-h3 C.1.1), dark `Bgra8Unorm` (MCC's is 8-bit too), the bloom
/// source `Rgba32Float` (HDR range), bloom a and b `Rgba16Float` (the bloom
/// levels hold HDR values, which an 8-bit target would clamp at 1; they are
/// also the SSAO's and the lightshafts' scratch, where float is fine), the
/// scene copy the HDR target's `Rgba16Float` (a copy needs equal formats).
/// Targets of one format and size are kept apart by their ordinal
/// (`FrameDesc::target_ordinals`).
fn frame_targets() -> Vec<TargetDesc> {
    use wgpu::TextureFormat as F;
    let target = |name, format| TargetDesc { name, format, size: None };
    vec![
        target("halo3 albedo", F::Rgba8Unorm),
        target("halo3 normal", F::Rgb10a2Unorm),
        target("halo3 dark", F::Bgra8Unorm),
        target("halo3 bloom source", F::Rgba32Float),
        target("halo3 bloom a", F::Rgba16Float),
        target("halo3 bloom b", F::Rgba16Float),
        target("halo3 scene copy", F::Rgba16Float),
        TargetDesc { name: EXPOSURE_TARGET_NAME, format: F::Rgba16Float, size: Some([1, 1]) },
        TargetDesc::divided_up("halo3 aux small", F::Rgba16Float, 4),
        TargetDesc::divided_up("halo3 aux small2", F::Rgba16Float, 4),
        TargetDesc::divided_up("halo3 aux small source", F::Rgba32Float, 4),
        TargetDesc::divided_up("halo3 aux tiny", F::Rgba16Float, 16),
        TargetDesc::divided_up("halo3 aux tiny2", F::Rgba16Float, 16),
        TargetDesc::divided_up("halo3 aux mini", F::Rgba16Float, 64),
        TargetDesc::divided_up("halo3 aux mini2", F::Rgba16Float, 64),
    ]
}

fn draw_stage(name: &'static str, color: Vec<TargetRef>, pass: PassFilter, entry: EntryName, order: DrawOrder) -> StageDesc {
    StageDesc {
        name,
        kind: StageKind::Draw,
        targets: TargetSet { color, depth: Some(TargetRef::Depth), inputs: Vec::new() },
        clear: None,
        select: Select { tags: SCENE_DRAWABLES, pass },
        entry,
        order,
        state_override: None,
        stencil_reference: 0,
        depth_read_only: false,
        view: None,
        blend_constant: None,
        scissor: None,
    }
}

/// The name of [`object_albedo_decals_stage`].
pub const OBJECT_ALBEDO_DECALS_STAGE: &str = "halo3 object albedo decals";

/// `render_albedo_decals`' objects (`c_player_view::render_albedo`, MCC
/// halo3_sapien `0x1407EB7E0` → `c_object_renderer::render_albedo_decals`
/// `0x14085D870`: entry `default`, mesh parts flagged decal; Ares
/// `render_player_view.cpp:1229`): after the objects', structure's and
/// sky's albedo and before the structure's post-albedo decals, depth read,
/// over the albedo and normal targets, each part's pre-lighting decal pass
/// ([`super::materials::DECAL`], its own blend and write mask).
fn object_albedo_decals_stage() -> StageDesc {
    let mut stage = draw_stage(OBJECT_ALBEDO_DECALS_STAGE, vec![ALBEDO_TARGET, NORMAL_TARGET], PassFilter::All, super::materials::DECAL, DrawOrder::StateSorted);
    stage.select.tags = DrawableTags::OBJECT;
    StageDesc { depth_read_only: true, ..stage }
}

/// A post stage ([`PostShader`]): full screen, with its constants.
fn post_screen(name: &'static str, shader: &PostShader, color: TargetRef, inputs: Vec<TargetRef>) -> StageDesc {
    StageDesc { kind: shader.kind(), ..full_screen(name, shader.id(), color, inputs) }
}

fn full_screen(name: &'static str, shader: ShaderId, color: TargetRef, inputs: Vec<TargetRef>) -> StageDesc {
    StageDesc {
        name,
        kind: StageKind::FullScreen(shader),
        targets: TargetSet { color: vec![color], depth: None, inputs },
        clear: None,
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        entry: EntryName("halo3_post"),
        order: DrawOrder::StateSorted,
        state_override: None,
        stencil_reference: 0,
        depth_read_only: false,
        view: None,
        blend_constant: None,
        scissor: None,
    }
}

/// The stage [`albedo_copy_shader`] draws.
pub const ALBEDO_COPY: &str = "halo3 albedo copy";

/// `setup_targets_static_lighting`'s PC copy (`copy_albedo_pc`, Ares
/// `rasterizer_states.cpp:2054`, MCC `0x180670DB0`; called with it set by
/// `static_lighting_setup_internals`, `0x18068A4F0`, at the start of
/// `render_static_lighting`): `c_screen_postprocess::copy` with
/// `_shader_copy` of the albedo surface into the lit target, point sampled,
/// clamped, scale 1, depth off. It is how the decorators reach the picture:
/// they draw in the albedo stage, writing their lit colour into the albedo
/// target (`decorators.hlsl`'s `convert_to_albedo_target(color, ..)`), and
/// no lit pass draws over them (F8-FOLIAGE: without it every decorator
/// pixel kept the lit target's clear, black). Every opaque lit pass then
/// overwrites its own pixels.
pub fn albedo_copy_shader() -> ShaderStage {
    const SOURCE: &str = r#"
@group(0) @binding(0) var input0: texture_2d<f32>;
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(input0));
    return textureLoad(input0, clamp(vec2<i32>(frag.xy), vec2<i32>(0), size - vec2<i32>(1)), 0);
}
"#;
    ShaderStage { label: ALBEDO_COPY, source: StageSource::Wgsl(Arc::from(SOURCE)), entry: "fs_main".to_owned() }
}

/// `_alpha_blend_multiply`: source × destination.
pub fn multiply_blend() -> BlendKey {
    let multiply = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Dst, dst_factor: wgpu::BlendFactor::Zero, operation: wgpu::BlendOperation::Add };
    BlendKey::new(Some(wgpu::BlendState { color: multiply, alpha: multiply }))
}

/// The level frame: the stage table above with `layers`' stages at their
/// slots and `post`'s chain at the end, which writes the LDR target.
pub fn halo3_frame(post: &PostChain, layers: &[(Halo3Slot, StageDesc)], layer_shaders: &[ShaderStage]) -> FrameDesc {
    let at = |slot: Halo3Slot| layers.iter().filter(move |(s, _)| *s == slot).map(|(_, stage)| stage.clone());
    let lit = vec![TargetRef::Hdr, DARK_TARGET];
    let mut stages = vec![StageDesc {
        name: "halo3 clear",
        kind: StageKind::Clear,
        targets: TargetSet {
            color: vec![TargetRef::Hdr, ALBEDO_TARGET, NORMAL_TARGET, DARK_TARGET],
            depth: Some(TargetRef::Depth),
            inputs: Vec::new(),
        },
        clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 0.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        entry: ALBEDO,
        order: DrawOrder::StateSorted,
        state_override: None,
        stencil_reference: 0,
        depth_read_only: false,
        view: None,
        blend_constant: None,
        scissor: None,
    }];
    stages.extend(at(Halo3Slot::AlbedoFirst));
    stages.push(draw_stage("halo3 albedo", vec![ALBEDO_TARGET, NORMAL_TARGET], PassFilter::Opaque, ALBEDO, DrawOrder::FrontToBack));
    stages.push(object_albedo_decals_stage());
    stages.extend(at(Halo3Slot::Albedo));
    // `render_ssao`, right after `render_albedo` (`c_player_view::render`):
    // into the bloom source, blurred into bloom b, blurred again multiplied
    // into the albedo target (`_alpha_blend_multiply`).
    if let Some(ssao) = &post.ssao {
        stages.extend([
            post_screen("halo3 ssao", &ssao.ssao, BLOOM_SOURCE, vec![TargetRef::Depth, NORMAL_TARGET]),
            post_screen("halo3 ssao blur", &ssao.blur, BLOOM_B, vec![TargetRef::Depth, BLOOM_SOURCE]),
            StageDesc {
                state_override: Some(PassState { cull: CullKey::NONE, ..PassState::blended(multiply_blend()) }),
                ..post_screen("halo3 ssao apply", &ssao.blur, ALBEDO_TARGET, vec![TargetRef::Depth, BLOOM_B])
            },
        ]);
    }
    // `render_static_lighting` opens with the PC's albedo copy into the lit
    // target ([`albedo_copy_shader`]), after the SSAO's multiply.
    let copy = albedo_copy_shader();
    stages.push(full_screen(ALBEDO_COPY, copy.id(), TargetRef::Hdr, vec![ALBEDO_TARGET]));
    stages.push(draw_stage("halo3 static lighting", lit.clone(), PassFilter::Opaque, STATIC_LIGHTING, DrawOrder::StateSorted));
    stages.extend(at(Halo3Slot::StaticLighting));
    stages.extend(at(Halo3Slot::Shadows));
    stages.extend(at(Halo3Slot::Lights));
    stages.extend(at(Halo3Slot::Water));
    // The sky's transparents, their own sort, before the slot's effects and
    // the scene's sort (`render_transparents`: [`SKY_TRANSPARENT`]).
    stages.push(StageDesc {
        depth_read_only: true,
        ..draw_stage(SKY_TRANSPARENTS_STAGE, lit.clone(), PassFilter::Transparent, SKY_TRANSPARENT, DrawOrder::BackToFront)
    });
    stages.extend(at(Halo3Slot::Transparents));
    // Depth read-only: patchy fog, drawn in this sort, samples the depth it
    // is tested against (1-h3 D.5); no transparent writes depth. The level's
    // effects (particles, beams, light volumes, contrails) sort here too
    // ([`TRANSPARENTS_SELECT`]).
    let mut transparents = draw_stage(TRANSPARENTS_STAGE, lit, PassFilter::Transparent, TRANSPARENT, DrawOrder::BackToFront);
    transparents.select.tags = TRANSPARENTS_SELECT;
    stages.push(StageDesc { depth_read_only: true, ..transparents });
    stages.extend(at(Halo3Slot::AfterTransparents));
    // The bloom (`camera_fx::BloomChain`), each level block-constant in a
    // full-size target: the scene copy is free after the transparents.
    let b = &post.bloom;
    // Each level in its own size's targets (`aux_small` …), else the old
    // full-size form, each level block-constant ([`BloomChain::small`]).
    let [source, tiny, tiny2, mini, mini2, small, small2] = if b.small {
        [AUX_SMALL_SOURCE, AUX_TINY, AUX_TINY2, AUX_MINI, AUX_MINI2, AUX_SMALL, AUX_SMALL2]
    } else {
        [BLOOM_SOURCE, SCENE_COPY, BLOOM_B, BLOOM_A, BLOOM_B, BLOOM_A, SCENE_COPY]
    };
    stages.extend([
        post_screen("halo3 bloom threshold", &post.threshold, source, vec![TargetRef::Hdr]),
        post_screen("halo3 bloom tiny", &b.tiny, tiny, vec![source]),
        post_screen("halo3 bloom mini", &b.mini, mini, vec![tiny]),
        // The exposure surface from the unblurred mini level
        // (`downsample_generate`), before the blur reuses it.
        post_screen("halo3 exposure", &post.exposure, EXPOSURE_TARGET, vec![mini]),
        post_screen("halo3 bloom mini across", &b.mini_across, mini2, vec![mini]),
        post_screen("halo3 bloom mini down", &b.mini_down, mini, vec![mini2]),
        post_screen("halo3 bloom tiny add", &b.tiny_add, tiny2, vec![tiny, mini]),
        post_screen("halo3 bloom tiny across", &b.tiny_across, tiny, vec![tiny2]),
        post_screen("halo3 bloom tiny down", &b.tiny_down, tiny2, vec![tiny]),
        post_screen("halo3 bloom small add", &b.small_add, small, vec![source, tiny2]),
        post_screen("halo3 bloom small across", &b.small_across, small2, vec![small]),
        post_screen("halo3 bloom small down", &b.small_down, small, vec![small2]),
    ]);
    match &post.lightshafts {
        None => stages.push(post_screen("halo3 composite", &post.composite, TargetRef::Ldr, vec![TargetRef::Hdr, small])),
        // `postprocess_player_view` with lightshafts on: the composite into
        // the albedo surface, `render_lightshafts` (albedo → albedo), then
        // the copy to the screen (here the add stage, which encodes).
        Some(shafts) => stages.extend([
            post_screen("halo3 composite", &post.composite, ALBEDO_TARGET, vec![TargetRef::Hdr, small]),
            post_screen("halo3 lightshafts", &shafts.mask, BLOOM_SOURCE, vec![ALBEDO_TARGET, TargetRef::Depth]),
            post_screen("halo3 lightshafts downsample", &shafts.downsample, small_or(shafts.small, AUX_SMALL, BLOOM_A), vec![BLOOM_SOURCE]),
            post_screen("halo3 lightshafts radial blur", &shafts.blurs[0], small_or(shafts.small, AUX_SMALL2, SCENE_COPY), vec![small_or(shafts.small, AUX_SMALL, BLOOM_A)]),
            post_screen("halo3 lightshafts radial blur 2", &shafts.blurs[1], small_or(shafts.small, AUX_SMALL, BLOOM_SOURCE), vec![small_or(shafts.small, AUX_SMALL2, SCENE_COPY)]),
            post_screen("halo3 lightshafts add", &shafts.add, TargetRef::Ldr, vec![ALBEDO_TARGET, small_or(shafts.small, AUX_SMALL, BLOOM_SOURCE)]),
        ]),
    }
    let mut shaders = post.stages();
    shaders.push(copy);
    shaders.extend(layer_shaders.iter().cloned());
    FrameDesc { targets: frame_targets(), stages, shaders }
}

// ---------------------------------------------------------------------------
// Per-draw blocks

/// A uniform's value: rows of four floats (a vector is one row, an array
/// one row an element, a matrix one row a column), or an integer (also
/// what a `bool` takes).
#[derive(Debug, Clone, PartialEq)]
pub enum BlockValue {
    Floats(Vec<[f32; 4]>),
    Int(i32),
}

impl BlockValue {
    pub fn vec4(v: [f32; 4]) -> Self {
        Self::Floats(vec![v])
    }

    pub fn mat4(m: &Mat4) -> Self {
        Self::Floats(m.to_vec())
    }
}

/// `(columns, components a column, integer)` of a std140 member type.
fn shape(ty: ValueType) -> (usize, usize, bool) {
    match ty {
        ValueType::Float => (1, 1, false),
        ValueType::Vec2 => (1, 2, false),
        ValueType::Vec3 => (1, 3, false),
        ValueType::Vec4 => (1, 4, false),
        ValueType::Int | ValueType::UInt => (1, 1, true),
        ValueType::IVec2 | ValueType::UVec2 => (1, 2, true),
        ValueType::IVec3 | ValueType::UVec3 => (1, 3, true),
        ValueType::IVec4 | ValueType::UVec4 => (1, 4, true),
        ValueType::Mat3 => (3, 3, false),
        ValueType::Mat4 => (4, 4, false),
        ValueType::Mat4x3 => (4, 3, false),
    }
}

fn put(bytes: &mut [u8], at: usize, value: [u8; 4]) {
    if let Some(slot) = bytes.get_mut(at..at + 4) {
        slot.copy_from_slice(&value);
    }
}

fn write_member(bytes: &mut [u8], member: &UniformMember, value: &BlockValue) {
    let (columns, components, int) = shape(member.ty);
    let stride = member.stride as usize;
    let encode = |x: f32| if int { (x as i32).to_le_bytes() } else { x.to_le_bytes() };
    match value {
        BlockValue::Floats(rows) => {
            for element in 0..member.count.max(1) as usize {
                for column in 0..columns {
                    let Some(row) = rows.get(element * columns + column) else { return };
                    let at = member.offset as usize + element * stride + column * 16;
                    for (k, x) in row.iter().take(components).enumerate() {
                        put(bytes, at + k * 4, encode(*x));
                    }
                }
            }
        }
        BlockValue::Int(v) => {
            let bits = if int { v.to_le_bytes() } else { (*v as f32).to_le_bytes() };
            put(bytes, member.offset as usize, bits);
        }
    }
}

/// `interface`'s uniform block, every member `lookup` knows filled by name
/// (std140, as the interface lays it out); the rest zero.
pub fn write_block(interface: &WgpuInterface, lookup: impl Fn(&str) -> Option<BlockValue>) -> Vec<u8> {
    let Some(block) = &interface.block else { return Vec::new() };
    let mut bytes = vec![0u8; block.size.max(16) as usize];
    for member in &block.members {
        if let Some(value) = lookup(&member.name) {
            write_member(&mut bytes, member, &value);
        }
    }
    bytes
}

/// A `real_matrix4x3` scene transform (column major, `[x y z t]`) as the
/// three rows `Nodes[0..3]` hold for a rigid draw (`render_mesh_submit_rigid_matrix`).
pub fn node_rows(t: &[f32; 12]) -> [[f32; 4]; 3] {
    std::array::from_fn(|r| [t[r], t[3 + r], t[6 + r], t[9 + r]])
}

/// The view-projection a translated Halo 3 pass multiplies by: the
/// camera's, clip y turned over as B-2's shaders turn it, and the GL z
/// fix-up folded in only for a view written in the GL form.
pub fn halo3_view_projection(view: &View) -> Mat4 {
    let mut m = view.view_projection();
    for column in &mut m {
        column[1] = -column[1];
        if view.depth == DepthConvention::GlFixup {
            column[2] = (column[2] + column[3]) * 0.5;
        }
    }
    m
}

/// The frame's per-view values every lit pass reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Halo3ViewGlobals {
    pub camera_fx: CameraFxValues,
    /// `v_atmosphere_constant_0..5`, `_extra`.
    pub atmosphere: AtmosphereConstants,
    /// What parts without a lightmap draw with (the visible sky's probe).
    pub default_lighting: ProbeLighting,
    /// `(intensity, direction toward the sun)`.
    pub sun: ([f32; 3], [f32; 3]),
    /// The frame's `skies[0]`.
    pub sky: Option<u16>,
    /// The camera's cluster.
    pub cluster: Option<ClusterReference>,
    /// `g_exposure` / `g_alt_exposure` by Reach's rule (`2^S / 8`,
    /// `stops_exposure`) rather than Halo 3's: Reach's layers (runtime
    /// decals, water, underwater fog) borrow this state for their globals.
    pub reach_exposure: bool,
    /// The view's simple lights (`simple_light_count`, `simple_lights`):
    /// the rig's pick of this view's lights
    /// ([`Halo3LevelState::set_simple_lights`]), which every lit pass reads.
    pub simple_lights: blam_sim::render::render_lights::SimpleLightRows,
}

impl Default for Halo3ViewGlobals {
    fn default() -> Self {
        Self {
            camera_fx: CameraFxValues::default(),
            atmosphere: atmosphere::DISABLED,
            default_lighting: ProbeLighting::engine_default(),
            sun: ([1.0; 3], [0.0, 0.0, -1.0]),
            sky: None,
            cluster: None,
            reach_exposure: false,
            simple_lights: blam_sim::render::render_lights::SimpleLightRows::default(),
        }
    }
}

/// An engine global by uniform name, for a draw seen from `view`.
pub fn halo3_global(name: &str, view: &View, globals: &Halo3ViewGlobals) -> Option<BlockValue> {
    let v4 = |v: [f32; 4]| Some(BlockValue::vec4(v));
    let p = view.position;
    // The camera's axes: rows of the world-to-eye matrix (right, up, back).
    let right = [view.view[0][0], view.view[1][0], view.view[2][0]];
    let up = [view.view[0][1], view.view[1][1], view.view[2][1]];
    let f = view.forward;
    let [w, h] = view.size.map(|s| s.max(1) as f32);
    if let Some(n) = name.strip_prefix("v_atmosphere_constant_") {
        let index = if n == "extra" { 6 } else { n.parse::<usize>().ok()? };
        return globals.atmosphere.get(index).copied().and_then(v4);
    }
    match name {
        "View_Projection" => Some(BlockValue::mat4(&halo3_view_projection(view))),
        // `view_matrix`: forward, left, up and the eye in its columns, rowed
        // for HLSL (the GL preview's upload, byte for byte).
        "View" => Some(BlockValue::Floats(vec![
            [f[0], -right[0], up[0], p[0]],
            [f[1], -right[1], up[1], p[1]],
            [f[2], -right[2], up[2], p[2]],
            [0.0, 0.0, 0.0, 1.0],
        ])),
        // Reach's `Camera_To_World` (`hlsl_constant_global_list`: right, up,
        // backward and the eye in its columns, rowed for HLSL), which Reach's
        // shaders read `Camera_Position` out of (`._m03_m13_m23`); the Reach
        // passes drawn on this layer path (water) read it. Halo 3 declares
        // no such constant.
        "Camera_To_World" => Some(BlockValue::Floats(vec![
            [right[0], up[0], -f[0], p[0]],
            [right[1], up[1], -f[1], p[1]],
            [right[2], up[2], -f[2], p[2]],
            [0.0, 0.0, 0.0, 1.0],
        ])),
        "Camera_Position" | "Camera_Position_PS" => v4([p[0], p[1], p[2], 0.0]),
        "Camera_Forward" => v4([f[0], f[1], f[2], 0.0]),
        "Camera_Left" => v4([-right[0], -right[1], -right[2], 0.0]),
        "Camera_Up" => v4([up[0], up[1], up[2], 0.0]),
        "Position_Compression_Scale" => v4([1.0; 4]),
        "Position_Compression_Offset" => v4([0.0; 4]),
        "UV_Compression_Scale_Offset" | "screenspace_xform" => v4([1.0, 1.0, 0.0, 0.0]),
        "g_exposure" | "v_exposure" if globals.reach_exposure => v4(blam_sim::render::render_exposure::stops_exposure(globals.camera_fx.stops())),
        "g_alt_exposure" | "v_alt_exposure" if globals.reach_exposure => {
            v4(blam_sim::render::render_exposure::stops_alt_exposure(globals.camera_fx.stops()))
        }
        "g_exposure" | "v_exposure" => v4(globals.camera_fx.g_exposure()),
        "g_alt_exposure" | "v_alt_exposure" => v4(globals.camera_fx.g_alt_exposure()),
        "v_always_true" | "actually_calc_albedo" | "p_shader_pc_specular_enabled" | "pixel_kill_enabled" => {
            Some(BlockValue::Int(1))
        }
        // `simple_lights.fx`: the view's simple lights (the rig's pick).
        "simple_light_count" => Some(BlockValue::Int(globals.simple_lights.count as i32)),
        "simple_lights" => Some(BlockValue::Floats(globals.simple_lights.rows.to_vec())),
        // The decorators' vertex lights: `render_albedo` submits the view's
        // simple light draw list to them before `render_decorators`
        // (`submit_simple_light_draw_list_to_vertex_shader`, Ares
        // `render_lights.cpp:776`: the count as `(n, 0, 5, 0)`, then 40 rows).
        "v_simple_light_count" => v4([globals.simple_lights.count as f32, 0.0, 5.0, 0.0]),
        "v_simple_lights" => Some(BlockValue::Floats(globals.simple_lights.rows.to_vec())),
        "dynamic_light_shadowing" | "LDR_gamma2" | "HDR_gamma2" => Some(BlockValue::Int(0)),
        "dynamic_environment_blend" => v4([1.0, 0.0, 0.0, 0.0]),
        "fade" => v4([1.0; 4]),
        "sprite" => v4([0.0, 0.0, 1.0, 1.0]),
        "ps_global_viewport_res" | "ps_global_render_resolution" | "texture_size" => v4([w, h, 0.0, 0.0]),
        "ps_global_render_pixel_size" => v4([1.0 / w, 1.0 / h, 0.0, 0.0]),
        "ps_global_viewport_res_multipliers" => v4([1.0, 1.0, 0.0, 0.0]),
        "ps_global_viewport_bounds_uv" => v4([0.0, 0.0, 1.0, 1.0]),
        "k_vs_decorators_sun_direction" => v4([globals.sun.1[0], globals.sun.1[1], globals.sun.1[2], 0.0]),
        "k_vs_decorators_sun_color" => v4([globals.sun.0[0], globals.sun.0[1], globals.sun.0[2], 0.0]),
        _ => None,
    }
}

/// A probe's constants by uniform name (`p_`/`v_lighting_constant_N`,
/// `k_ps_dominant_light_*`).
pub fn probe_value(name: &str, lighting: &ProbeLighting) -> Option<BlockValue> {
    if let Some(n) = name.strip_prefix("p_lighting_constant_").or_else(|| name.strip_prefix("v_lighting_constant_")) {
        return lighting.constants.get(n.parse::<usize>().ok()?).copied().map(BlockValue::vec4);
    }
    match name {
        "k_ps_dominant_light_direction" => Some(BlockValue::vec4(lighting.dominant_direction)),
        "k_ps_dominant_light_intensity" => Some(BlockValue::vec4(lighting.dominant_intensity)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// The level's shared state

/// The camera fx tags a level chooses among (C.2.1), each through E-F's
/// postprocess.
#[derive(Debug, Clone, Default)]
pub struct CameraFxSources {
    pub scenario: Option<CameraFxLayer>,
    pub default: Option<CameraFxLayer>,
    /// The scenario's `camera fx palette`: each entry's overrides and tag.
    pub palette: Vec<(PaletteOverride, Option<CameraFxLayer>)>,
}

/// One BSP's per-cluster selections.
#[derive(Debug, Clone, Default)]
pub struct ClusterSelections {
    pub atmosphere: Vec<Option<u16>>,
    pub camera_fx: Vec<Option<u16>>,
}

/// What every Halo 3 material of a level reads beyond itself, and the
/// frame's per-view values, which the level view updates as the camera
/// moves.
#[derive(Debug, Default)]
pub struct Halo3LevelState {
    /// Every active BSP's single probes, one table: `InstanceLighting::Probe`
    /// indexes it.
    pub probes: Vec<ProbeLighting>,
    /// Per active BSP index, where its probes start in [`Self::probes`].
    pub probe_bases: Vec<(u8, u32)>,
    /// Per active BSP index, its per-pixel lightmap.
    pub lightmaps: Vec<(u8, PerPixelLightmap)>,
    pub skies: Vec<SkyLight>,
    pub atmosphere: Option<LevelAtmosphere>,
    /// Each skya setting alone (`use custom setting`), by index.
    pub custom_fog: Vec<AtmosphereConstants>,
    pub camera_fx: CameraFxSources,
    /// Per active BSP index, per cluster: its skya setting (E-H's
    /// `get_atmosphere_setting`) and its camera fx palette entry.
    pub clusters: Vec<(u8, ClusterSelections)>,
    /// Each active BSP's cubemap bitmap (B-7's), for the dynamic cubemaps.
    pub cubemaps: Halo3Cubemaps,
    /// Where the cubemaps are read from (`None`: the default cube's
    /// stand-in, a white cube).
    pub source: Option<LevelSource>,
    view: RwLock<Halo3ViewGlobals>,
    /// The view's simple lights, kept apart from [`Self::view`]'s other
    /// values, which `update_view` replaces: the rig sets them for each view
    /// it draws ([`Self::set_simple_lights`]).
    simple_lights: RwLock<blam_sim::render::render_lights::SimpleLightRows>,
    /// The level view's last camera view.
    frame_view: RwLock<Option<View>>,
    /// The root objects the view's visibility collection keeps for the
    /// shadow pass (`shadows::halo3_shadow_collection`), set with each walk;
    /// `None`: every caster in the frustum (every cluster shown).
    shadow_collection: RwLock<Option<Arc<[u32]>>>,
    /// The level view's moment, seconds (`f32` bits): what per-view stages
    /// made from the state animate by (the expensive lights' colour
    /// functions). 0 in a still.
    frame_time: AtomicU32,
    /// `compute_cluster_weights`' fast path: a multiplayer scenario with at
    /// most one `atmosphere` palette entry weighs the camera's cluster alone.
    pub single_cluster_atmosphere: bool,
    /// The console's `ssao_enable` the view's camera fx carry (MCC: off).
    pub ssao_console: SsaoConsole,
    /// A debug switch: every render method drawn unfogged, as `don't fog
    /// me` draws ([`Self::fog_constants`]); the atmosphere gates' control.
    fog_disabled: std::sync::atomic::AtomicBool,
    /// An auto level's exposure meter (`camera_fx::ExposureMeter`), made by
    /// the first measurement or [`Self::settle_exposure`]; `None`: the view
    /// holds the starting target.
    exposure: std::sync::Mutex<Option<blam_sim::render::camera_fx_settings::ExposureMeter>>,
}

impl Halo3LevelState {
    /// The frame's per-view values.
    pub fn view(&self) -> Halo3ViewGlobals {
        let mut view = self.view.read().map(|v| *v).unwrap_or_default();
        if let Ok(simple) = self.simple_lights.read() {
            view.simple_lights = *simple;
        }
        view
    }

    /// Set the root objects the view's collection keeps for the shadow pass.
    pub fn set_shadow_collection(&self, collected: Option<Arc<[u32]>>) {
        if let Ok(mut held) = self.shadow_collection.write() {
            *held = collected;
        }
    }

    /// The root objects the view's collection keeps for the shadow pass.
    pub fn shadow_collection(&self) -> Option<Arc<[u32]>> {
        self.shadow_collection.read().ok().and_then(|held| held.clone())
    }

    /// The simple lights the view's lit passes read (`simple_light_count`,
    /// `simple_lights`): the rig's pick of the lights the view draws
    /// (`Halo3Lights::for_view`'s simple ones), set for each view.
    pub fn set_simple_lights(&self, rows: blam_sim::render::render_lights::SimpleLightRows) {
        if let Ok(mut simple) = self.simple_lights.write() {
            *simple = rows;
        }
    }

    /// The atmosphere constants a render method fogging as `fog` draws
    /// with under `globals` ([`Fog`]): the view's, none, or its custom
    /// setting alone (none past the block or without a skya).
    pub fn fog_constants(&self, fog: Fog, globals: &Halo3ViewGlobals) -> AtmosphereConstants {
        if self.fog_disabled.load(Ordering::Relaxed) {
            return atmosphere::DISABLED;
        }
        match fog {
            Fog::View => globals.atmosphere,
            Fog::Off => atmosphere::DISABLED,
            Fog::Custom(index) => usize::try_from(index).ok().and_then(|i| self.custom_fog.get(i).copied()).unwrap_or(atmosphere::DISABLED),
        }
    }

    /// The metered exposure the view holds, stops, once metered.
    pub fn metered_exposure(&self) -> Option<f32> {
        self.exposure.lock().ok().and_then(|m| m.as_ref().map(|m| m.exposure))
    }

    /// Hold `stops` in the view's camera fx as the metered exposure (an
    /// auto level's only: a fixed one keeps its target).
    fn hold_metered(&self, stops: f32) {
        if let Ok(mut view) = self.view.write()
            && view.camera_fx.exposure.auto
        {
            view.camera_fx.metered = Some(stops);
        }
    }

    /// A live view's exposure update, once a frame: one meter update for
    /// each exposure surface read back since the last frame (`measured`,
    /// oldest first; `ExposureMeter::step`), none when none came back.
    /// Nothing for a fixed level.
    /// Before the view is first shown: [`ExposureMeter::snap`] instead of
    /// the game's adaptation. Returns whether the view may show (a fixed
    /// level always may).
    pub fn snap_exposure(&self, measured: &[f32]) -> bool {
        let exposure = self.view().camera_fx.exposure;
        if !exposure.auto {
            return true;
        }
        let Ok(mut meter) = self.exposure.lock() else { return true };
        let meter = meter.get_or_insert_with(Default::default);
        meter.snap(&exposure, measured);
        let (stops, settled) = (meter.exposure, meter.settled);
        self.hold_metered(stops);
        settled
    }

    pub fn meter_exposure(&self, measured: &[f32]) {
        let exposure = self.view().camera_fx.exposure;
        if !exposure.auto {
            return;
        }
        let Ok(mut meter) = self.exposure.lock() else { return };
        let meter = meter.get_or_insert_with(Default::default);
        meter.step(&exposure, measured);
        let stops = meter.exposure;
        self.hold_metered(stops);
    }

    /// Settle an auto level's exposure for a still view
    /// (`ExposureMeter::settle`): `measure(e)` draws the view at `e` stops
    /// and reads its exposure surface. Returns the settled stops; `None`
    /// for a fixed level (nothing metered).
    #[cfg(test)]
    pub fn settle_exposure(&self, mut measure: impl FnMut(f32) -> Option<f32>) -> Option<f32> {
        let exposure = self.view().camera_fx.exposure;
        if !exposure.auto {
            return None;
        }
        let mut meter = self.exposure.lock().ok()?.take().unwrap_or_default();
        let settled = meter.settle(&exposure, |e| {
            self.hold_metered(e);
            measure(e)
        });
        self.hold_metered(settled);
        if let Ok(mut held) = self.exposure.lock() {
            *held = Some(meter);
        }
        Some(settled)
    }

    /// Draw every render method unfogged (`true`) or as its flags say
    /// (`false`, the game): [`Self::fog_constants`]' debug switch.
    pub fn set_fog_disabled(&self, disabled: bool) {
        self.fog_disabled.store(disabled, Ordering::Relaxed);
    }

    /// The level view's last camera view: what per-view stages (object
    /// shadows, expensive lights) are made from when the frame is built.
    pub fn frame_view(&self) -> Option<View> {
        self.frame_view.read().ok().and_then(|v| *v)
    }

    /// The level view's moment, seconds ([`Self::set_frame_time`]).
    pub fn frame_time(&self) -> f32 {
        f32::from_bits(self.frame_time.load(Ordering::Relaxed))
    }

    /// Set [`Self::frame_time`] (the level view's clock,
    /// `debug_frame::advance_level`).
    pub fn set_frame_time(&self, seconds: f32) {
        self.frame_time.store(seconds.to_bits(), Ordering::Relaxed);
    }

    /// Set [`Self::frame_view`].
    pub fn set_frame_view(&self, view: View) {
        if let Ok(mut held) = self.frame_view.write() {
            *held = Some(view);
        }
        // The SSAO and lightshaft constants follow the view (W4).
        if let Ok(mut globals) = self.view.write() {
            globals.camera_fx = globals.camera_fx.with_view(&view);
        }
    }

    /// The dynamic cubemap `instance` binds as `dynamic_environment_map_0/1`
    /// (`render_method_submit_dynamic_cubemap`, B-7's `Halo3Cubemaps::resolve`):
    /// image `instance.cubemap` of its cluster's BSP's cubemap bitmap, else
    /// the default cube. Clamp, trilinear.
    pub fn dynamic_cubemap(&self, instance: &Instance) -> MaterialTexture {
        let choice = match instance.cluster {
            Some((bsp, _)) => self.cubemaps.resolve(bsp, instance.cubemap),
            None => CubemapChoice::Default,
        };
        let Some(source) = &self.source else {
            return constant_texture(InterfaceTextureKind::Cube, [255; 4]);
        };
        MaterialTexture {
            key: crate::app::model_preview::next::games::halo3::cubemaps::cubemap_texture_key(&source.tags_root, &choice),
            sampler: cubemap_sampler(),
            source: Arc::new(CubemapSource {
                tags_root: source.tags_root.clone(),
                game: source.game,
                definitions_root: source.definitions_root.clone(),
                choice,
            }),
        }
    }

    /// [`Self::view_for`] with the eye at `eye`: the atmosphere blends the
    /// clusters around it (`compute_cluster_weights`' blended path,
    /// `atmosphere::clusters_around`), unless the fast path holds; without
    /// an eye, the camera's cluster alone.
    pub fn view_at(&self, level: &Level, camera: Option<ClusterReference>, visible: &[ClusterReference], eye: Option<[f32; 3]>) -> Halo3ViewGlobals {
        let selections = camera.and_then(|c| self.clusters.iter().find(|(bsp, _)| *bsp == c.bsp).map(|(_, s)| (s, usize::from(c.cluster))));
        let sun = camera_bsp_sun(level, &self.skies, camera.map(|c| c.bsp));
        let atmosphere = match (&self.atmosphere, camera) {
            (Some(atmosphere), Some(start)) => {
                let clusters = self.atmosphere_clusters(level, atmosphere, start, eye);
                let weights = atmosphere::cluster_weights(atmosphere, &clusters);
                if weights.iter().all(|&w| w <= 0.0) {
                    // `get_atmosphere_setting` NULL everywhere: no setting.
                    atmosphere::DISABLED
                } else {
                    atmosphere::atmosphere_constants(&atmosphere::accumulate(atmosphere, &weights, sun))
                }
            }
            _ => atmosphere::DISABLED,
        };
        let palette = selections
            .and_then(|(s, c)| s.camera_fx.get(c).copied().flatten())
            .and_then(|p| self.camera_fx.palette.get(usize::from(p)));
        let mut camera_fx = camera_fx_values(
            palette.and_then(|(_, layer)| layer.as_ref()),
            self.camera_fx.scenario.as_ref(),
            self.camera_fx.default.as_ref(),
            palette.map(|(o, _)| o),
        );
        camera_fx.ssao_console = self.ssao_console;
        if camera_fx.exposure.auto {
            camera_fx.metered = self.metered_exposure();
        }
        if let Some(view) = self.frame_view() {
            camera_fx = camera_fx.with_view(&view);
        }
        let sky = visible_sky(level, visible);
        let default_lighting =
            sky.and_then(|s| self.skies.get(usize::from(s))).map_or_else(ProbeLighting::engine_default, SkyLight::default_lighting);
        Halo3ViewGlobals {
            camera_fx,
            atmosphere,
            default_lighting,
            sun: sun.unwrap_or(([1.0; 3], [0.0, 0.0, -1.0])),
            sky,
            cluster: camera,
            reach_exposure: false,
            simple_lights: blam_sim::render::render_lights::SimpleLightRows::default(),
        }
    }

    /// Each cluster the view's atmosphere weighs, as `(its setting, its
    /// distance)`: `get_atmosphere_setting` per cluster (E-H's selections).
    fn atmosphere_clusters(&self, level: &Level, atmosphere: &LevelAtmosphere, start: ClusterReference, eye: Option<[f32; 3]>) -> Vec<(Option<usize>, f32)> {
        let setting = |c: ClusterReference| {
            self.clusters
                .iter()
                .find(|(bsp, _)| *bsp == c.bsp)
                .and_then(|(_, s)| s.atmosphere.get(usize::from(c.cluster)).copied().flatten())
                .map(usize::from)
        };
        match eye.filter(|_| !self.single_cluster_atmosphere) {
            Some(eye) => atmosphere::clusters_around(&level.portals, start, eye, atmosphere.search_radius)
                .into_iter()
                .map(|(c, d)| (setting(c), d))
                .collect(),
            None => vec![(setting(start), 0.0)],
        }
    }

    /// Replace the view's camera fx (an ODST level's, which reads the vision
    /// overlay and drops the palette's bloom override: `odst_view_camera_fx`).
    /// Answer `g_exposure` by Reach's rule ([`Halo3ViewGlobals::reach_exposure`]).
    pub fn set_reach_exposure(&self) {
        if let Ok(mut view) = self.view.write() {
            view.reach_exposure = true;
        }
    }

    pub fn set_camera_fx(&self, values: CameraFxValues) {
        if let Ok(mut view) = self.view.write() {
            view.camera_fx = values;
        }
    }

    /// Update the per-view values with the eye's position ([`Self::view_at`]).
    pub fn update_view_at(&self, level: &Level, camera: Option<ClusterReference>, visible: &[ClusterReference], eye: Option<[f32; 3]>) {
        let values = self.view_at(level, camera, visible, eye);
        if let Ok(mut view) = self.view.write() {
            *view = Halo3ViewGlobals { reach_exposure: view.reach_exposure, ..values };
        }
    }

    fn lightmap(&self, bsp: u8) -> Option<&PerPixelLightmap> {
        self.lightmaps.iter().find(|(b, _)| *b == bsp).map(|(_, l)| l)
    }
}

// ---------------------------------------------------------------------------
// Textures

/// A 1×1 texture of one colour, of any kind.
struct ConstantTexture {
    kind: TextureKind,
    rgba: [u8; 4],
}

impl TextureSource for ConstantTexture {
    fn load(&self) -> Result<OwnedTexture, String> {
        let layers = self.kind.layers() as usize;
        Ok(OwnedTexture::Raw {
            format: wgpu::TextureFormat::Rgba8Unorm,
            kind: self.kind,
            width: 1,
            height: 1,
            mips: 1,
            order: SubresourceOrder::ChainMajor,
            bytes: self.rgba.repeat(layers),
        })
    }
}

/// The renderer's kind for an interface texture kind (an array or volume
/// of one layer).
pub fn texture_kind(kind: InterfaceTextureKind) -> TextureKind {
    match kind {
        InterfaceTextureKind::D2 => TextureKind::D2,
        InterfaceTextureKind::D2Array => TextureKind::D2Array(1),
        InterfaceTextureKind::Cube => TextureKind::Cube,
        InterfaceTextureKind::D3 => TextureKind::D3(1),
    }
}

/// A 1×1 texture of `rgba` and `kind`: what a binding nothing fills takes,
/// of the kind the interface declares (a bind group of another view
/// dimension is a validation error).
pub fn constant_texture(kind: InterfaceTextureKind, rgba: [u8; 4]) -> MaterialTexture {
    let kind = texture_kind(kind);
    let name = format!("halo3:constant:{kind:?}:{:02x}{:02x}{:02x}{:02x}", rgba[0], rgba[1], rgba[2], rgba[3]);
    MaterialTexture {
        key: TextureKey::new(&name, 0),
        sampler: SamplerState::wrap(),
        source: Arc::new(ConstantTexture { kind, rgba }),
    }
}

/// Whether the hardware decodes a bitmap image's colour as sRGB
/// (`c_rasterizer_texture_ref::allocate_placement`, Ares
/// `rasterizer_textures_cache.cpp`): the xRGB and sRGB curves do, an unknown
/// curve takes the format's default, and every other curve reads linear.
/// The alpha is never sRGB. Every bitmap image takes it, a cube map (the
/// dynamic cubemaps) as much as a 2D map.
pub fn curve_reads_srgb(curve: BitmapCurve, format: blam_tags::bitmap::BitmapFormat) -> bool {
    match curve {
        BitmapCurve::Unknown => format.is_default_srgb(),
        curve => matches!(curve, BitmapCurve::XrgbGamma2 | BitmapCurve::Srgb),
    }
}

/// Every (bitmap path, its image's kind, the binding's kind) a
/// [`BitmapSource`] answered with zero ([`MISMATCH_RGBA`]), in this process.
static KIND_MISMATCHES: std::sync::Mutex<std::collections::BTreeSet<(String, String, String)>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// One mismatch, reported the first time it is seen.
fn report_kind_mismatch(path: &str, stored: TextureKind, bound: InterfaceTextureKind) {
    let entry = (path.to_owned(), format!("{stored:?}"), format!("{bound:?}"));
    let fresh = KIND_MISMATCHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(entry);
    if fresh {
        eprintln!("warning: bitmap {path} is a {stored:?} image bound as {bound:?}; reads zero");
    }
}

/// What a binding of a bitmap image of another kind than the shader
/// declares reads: zero in every channel (black, alpha 0). The game binds
/// the image's view unchanged: `render_method_submit_set_texture` →
/// `c_rasterizer::set_sampler_texture` stores the texture's SRV for the slot
/// with no kind check and no default substitution (MCC halo3.dll
/// 0x18028827C → 0x180278714, flushed by `PSSetShaderResources` in
/// 0x1802792EC; ODST atlas_tag_test 0x14090DF20, the SRV from
/// 0x140970B40); only a missing bitmap takes a default texture. A
/// Texture2D view in a TextureCube slot (ODST `hub_panels`'
/// `environment_map` = the 2D `d_metal_hub_detail`, `env_map_per_pixel`)
/// is a view-dimension mismatch D3D11 defines no result for (the debug
/// layer calls it invalid); it is read as an empty slot reads, 0 in every
/// component (D3D11.3 functional spec, `sample_d`: "Fetching from an input
/// slot that has nothing bound to it returns 0") [inferred: the hardware's
/// reading of a mismatched view; DXVK binds a zero view for it]. White made
/// such an environment map glow.
pub const MISMATCH_RGBA: [u8; 4] = [0; 4];

/// The [`BitmapSource`] kind mismatches seen so far: (path, the image's
/// kind, the binding's kind).
#[cfg(test)]
pub fn kind_mismatches() -> Vec<(String, String, String)> {
    KIND_MISMATCHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().cloned().collect()
}

/// A test's control: a 2D image bound where the shader reads an array
/// answered with white, as [`BitmapSource`] did before it went up as a
/// one-layer array (Halo 4's per-vertex AO read sun 1), on this thread only
/// (a cache without decode workers loads on its caller's thread).
pub mod bitmap_control {
    #[cfg(test)]
    thread_local! {
        static WHITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Whether this thread's 2D-as-array bindings load white.
    pub fn white_2d_as_array() -> bool {
        #[cfg(test)]
        return WHITE.with(std::cell::Cell::get);
        #[cfg(not(test))]
        false
    }

    /// Load (`true`) or stop loading (`false`) this thread's 2D-as-array
    /// bindings white.
    #[cfg(test)]
    pub fn set_white_2d_as_array(white: bool) {
        WHITE.with(|cell| cell.set(white));
    }
}

/// An image of a bitmap tag as stored, read from `source` whenever the
/// texture cache needs it: BC formats upload as they are, sRGB by the
/// bitmap's curve (`c_rasterizer_texture_ref::allocate`: xRGB and sRGB
/// curves; an unknown curve the format's default). A 2D image bound where
/// the shader reads an array goes up as a one-layer array (the game binds
/// the resource; the shader's `Load(int4(x, y, 0, 0))` reads slice 0:
/// Halo 4's per-vertex AO bitmap); a cube image bound as 2D reads its
/// face 0 (+X, D3D's slice 0). An image of any other kind than the
/// binding's comes back as a zero texture of the binding's kind
/// ([`MISMATCH_RGBA`]), and is reported once ([`kind_mismatches`]).
pub struct BitmapSource {
    pub source: TagSource,
    pub path: String,
    pub image: i16,
    pub kind: InterfaceTextureKind,
}

impl BitmapSource {
    pub fn texture(self, sampler: SamplerState) -> MaterialTexture {
        // Keyed by the tags it is read from as well as its path: one cache
        // serves every kit open (Halo 3 and ODST share paths).
        let key = TextureKey::in_source(self.source.root_path(), &format!("{}:{:?}", self.path, self.kind), self.image.max(0) as u32);
        MaterialTexture { key, sampler, source: Arc::new(self) }
    }
}

impl TextureSource for BitmapSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        // Read once for every image of the bitmap a burst decodes (TAG-LOAD W1).
        let tag = blam_render::cache::texture_cache_burst_tags::bitmap_tag(&self.source, &self.path)?;
        let bitmap = blam_tags::bitmap::Bitmap::new(&tag).map_err(|e| format!("{}: {e}", self.path))?;
        // `render_method_submit`: an index past the last image takes the last.
        let count = (0..).take_while(|i| bitmap.image(*i).is_some()).count();
        let index = (self.image.max(0) as usize).min(count.saturating_sub(1));
        let image = bitmap.image(index).ok_or_else(|| format!("{}: no image {index}", self.path))?;
        let curve = image.curve();
        let stored = blam_sim::bitmaps::bitmap_stored::stored_bitmap(&tag, index).map_err(|e| format!("{}: {e}", self.path))?;
        let kind = match stored.kind {
            BitmapType::TwoDimensional => TextureKind::D2,
            BitmapType::CubeMap => TextureKind::Cube,
            BitmapType::Array => TextureKind::D2Array(stored.depth.max(1)),
            BitmapType::ThreeDimensional => TextureKind::D3(stored.depth.max(1)),
        };
        let kind = match (self.kind, kind) {
            (InterfaceTextureKind::D2Array, TextureKind::D2) if !bitmap_control::white_2d_as_array() => TextureKind::D2Array(1),
            (_, kind) => kind,
        };
        // A cube image bound where the shader reads a 2D texture (Halo 3's
        // `env_map_from_flat_texture` `flat_environment_map` given a level's
        // cubemaps, lockout's `metal_pipes`): the game binds the cube's view
        // unchanged (`render_method_submit_set_texture` → the slot's SRV,
        // `PSSetShaderResources`, halo3.dll 0x18028827C / 0x1802792EC). D3D
        // lays a cube out as six array slices, +X first; a 2D fetch reads
        // slice 0, face +X (stored slot 0) with its mip chain [inferred:
        // the hardware's reading of a mismatched view].
        if self.kind == InterfaceTextureKind::D2 && kind == TextureKind::Cube {
            let mips = stored.mips.max(1);
            let mut face = Vec::new();
            for level in 0..mips {
                let at = blam_tags::bitmap::subresource_offset(stored.format, stored.width, stored.height, mips, 6, stored.order, 0, level) as usize;
                let size = stored.format.level_bytes(blam_tags::bitmap::format::mip_extent(stored.width, level), blam_tags::bitmap::format::mip_extent(stored.height, level)) as usize;
                face.extend_from_slice(stored.bytes.get(at..at + size).ok_or_else(|| format!("{}: cube face 0 level {level} past the data", self.path))?);
            }
            return Ok(OwnedTexture::Bitmap {
                format: stored.format,
                kind: TextureKind::D2,
                width: stored.width,
                height: stored.height,
                mips,
                srgb: curve_reads_srgb(curve, stored.format),
                order: SubresourceOrder::ChainMajor,
                bytes: face,
            });
        }
        let wanted = matches!(
            (self.kind, kind),
            (InterfaceTextureKind::D2, TextureKind::D2)
                | (InterfaceTextureKind::Cube, TextureKind::Cube)
                | (InterfaceTextureKind::D2Array, TextureKind::D2Array(_))
                | (InterfaceTextureKind::D3, TextureKind::D3(_))
        );
        if !wanted {
            report_kind_mismatch(&self.path, kind, self.kind);
            // The H4 AO test's control keeps the old white answer.
            let rgba = if bitmap_control::white_2d_as_array() { [255; 4] } else { MISMATCH_RGBA };
            return ConstantTexture { kind: texture_kind(self.kind), rgba }.load();
        }
        let srgb = curve_reads_srgb(curve, stored.format);
        Ok(OwnedTexture::Bitmap {
            format: stored.format,
            kind,
            width: stored.width,
            height: stored.height,
            mips: stored.mips.max(1),
            srgb,
            order: stored.order,
            bytes: stored.bytes,
        })
    }
}

fn address(mode: BitmapAddressMode) -> wgpu::AddressMode {
    match mode {
        BitmapAddressMode::Wrap => wgpu::AddressMode::Repeat,
        BitmapAddressMode::Clamp => wgpu::AddressMode::ClampToEdge,
        BitmapAddressMode::Mirror | BitmapAddressMode::MirrorOnce | BitmapAddressMode::MirrorOnceBorder => {
            wgpu::AddressMode::MirrorRepeat
        }
        BitmapAddressMode::BlackBorder => wgpu::AddressMode::ClampToBorder,
    }
}

/// A filter mode as [`mcc_sampler_filter`](blam_sim::bitmaps::bitmap_images::mcc_sampler_filter)
/// leaves it (point, bilinear, trilinear, anisotropic 2, 3 or 4), as the
/// materials' `baked_sampler` maps it.
fn filter(mode: BitmapFilterMode) -> (Filter, u16) {
    match mode {
        BitmapFilterMode::Point | BitmapFilterMode::ComparisonPoint => (Filter::Point, 1),
        BitmapFilterMode::Bilinear | BitmapFilterMode::ComparisonBilinear | BitmapFilterMode::LightprobeTextureArray => (Filter::Bilinear, 1),
        BitmapFilterMode::Anisotropic2Expensive => (Filter::Anisotropic, 2),
        BitmapFilterMode::Anisotropic3Expensive => (Filter::Anisotropic, 3),
        BitmapFilterMode::Anisotropic4Expensive => (Filter::Anisotropic, 4),
        _ => (Filter::Trilinear, 1),
    }
}

/// The bitmap the engine binds for an extern texture of a structure part
/// (`gen3_extern_bitmap`'s table; the dynamic cubemaps are B-7's to choose
/// per cluster, the default cube until then).
fn extern_bitmap(name: &str) -> Option<&'static str> {
    match name {
        "cook torrance cc0236" => Some("rasterizer\\cc0236"),
        "cook torrance dd0236" => Some("rasterizer\\dd0236"),
        "cook torrance c78d78" => Some("rasterizer\\c78d78"),
        "dynamic environment map 1" | "dynamic environment map 2" => {
            Some("shaders\\default_bitmaps\\bitmaps\\default_dynamic_cube_map")
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Vertices

/// Attribute locations by semantic (`core::hlsl::wgpu`'s table).
const POSITION: u32 = 0;
const NORMAL: u32 = 1;
const TEXCOORD0: u32 = 2;
const TANGENT: u32 = 3;
const BINORMAL: u32 = 4;
const TEXCOORD1: u32 = 8;
const TEXCOORD3: u32 = 10;

/// Bytes of a [`base_layout`] vertex.
pub const BASE_STRIDE: usize = 64;
/// Bytes of a [`per_vertex_layout`] vertex.
pub const PER_VERTEX_STRIDE: usize = 144;

fn attribute(location: u32, format: VertexFormat, offset: u32) -> VertexAttribute {
    VertexAttribute { location, format, offset }
}

/// The structure's vertex, decompressed: position, normal, texcoord,
/// tangent, binormal (the `world`/`rigid` inputs) and the lightmap texcoord
/// (`TEXCOORD1`, the per-pixel lighting stream).
pub fn base_layout() -> VertexLayout {
    VertexLayout {
        stride: BASE_STRIDE as u32,
        attributes: vec![
            attribute(POSITION, VertexFormat::Float32x3, 0),
            attribute(NORMAL, VertexFormat::Float32x3, 12),
            attribute(TEXCOORD0, VertexFormat::Float32x2, 24),
            attribute(TANGENT, VertexFormat::Float32x3, 32),
            attribute(BINORMAL, VertexFormat::Float32x3, 44),
            attribute(TEXCOORD1, VertexFormat::Float32x2, 56),
        ],
    }
}

/// [`base_layout`] and the per-vertex lighting stream (`TEXCOORD3..7`).
pub fn per_vertex_layout() -> VertexLayout {
    let mut layout = base_layout();
    layout.stride = PER_VERTEX_STRIDE as u32;
    for k in 0..5 {
        layout.attributes.push(attribute(TEXCOORD3 + k, VertexFormat::Float32x4, 64 + 16 * k));
    }
    layout
}

/// The semantics a layout feeds.
fn layout_semantics(layout: &VertexLayout) -> Vec<&'static str> {
    const NAMES: [(u32, &str); 11] = [
        (POSITION, "POSITION0"),
        (NORMAL, "NORMAL0"),
        (TEXCOORD0, "TEXCOORD0"),
        (TANGENT, "TANGENT0"),
        (BINORMAL, "BINORMAL0"),
        (TEXCOORD1, "TEXCOORD1"),
        (TEXCOORD3, "TEXCOORD3"),
        (TEXCOORD3 + 1, "TEXCOORD4"),
        (TEXCOORD3 + 2, "TEXCOORD5"),
        (TEXCOORD3 + 3, "TEXCOORD6"),
        (TEXCOORD3 + 4, "TEXCOORD7"),
    ];
    layout.attributes.iter().filter_map(|a| NAMES.iter().find(|(l, _)| *l == a.location).map(|(_, n)| *n)).collect()
}

/// A mesh's vertices as [`base_layout`] records (or [`per_vertex_layout`]
/// with `per_vertex`): the lightmap texcoords from `uvs` where given (a
/// per-pixel instance's own, `per_instance_lightmap_texcoords`), else the
/// mesh's; `per_vertex` the block and its first vertex.
pub fn vertex_records(
    mesh: &blam_sim::geometry::geometry_definitions::LevelMesh,
    uvs: Option<&[RealPoint2d]>,
    per_vertex: Option<(&PerVertexBlock, usize)>,
) -> Vec<u8> {
    let stride = if per_vertex.is_some() { PER_VERTEX_STRIDE } else { BASE_STRIDE };
    let mut bytes = Vec::with_capacity(mesh.vertices.len() * stride);
    for (i, v) in mesh.vertices.iter().enumerate() {
        let uv = uvs.and_then(|u| u.get(i)).copied().unwrap_or(v.lightmap_texcoord);
        for x in [
            v.position.x,
            v.position.y,
            v.position.z,
            v.normal.i,
            v.normal.j,
            v.normal.k,
            v.texcoord.x,
            v.texcoord.y,
            v.tangent.i,
            v.tangent.j,
            v.tangent.k,
            v.binormal.i,
            v.binormal.j,
            v.binormal.k,
            uv.x,
            uv.y,
        ] {
            bytes.extend_from_slice(&x.to_le_bytes());
        }
        if let Some((block, first)) = per_vertex {
            let values = blam_sim::render::lighting_interface::per_vertex_attributes(block, first + i).unwrap_or([[0.5, 0.5, 0.5, 0.5]; 5]);
            for x in values.iter().flatten() {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
        }
    }
    bytes
}

// ---------------------------------------------------------------------------
// Materials

/// How a render method fogs (`render_method.shader flags`, D.3.4): before
/// every entry but `albedo` and `shadow_generate`,
/// `render_method_submit_volatile_per_shader` (Ares
/// `render_method_submit.cpp:1818-1834`; MCC `0x18028A3F0`, the same three
/// branches on `flags & 2`, `flags & 1`) sets the atmosphere constants of
/// every render method alike: structure, objects and the sky object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fog {
    /// `restore_default_atmosphere_constants`: the view's blend.
    #[default]
    View,
    /// `don't fog me`: `disable_atmosphere`.
    Off,
    /// `use custom setting`: `set_atmosphere_constants_by_index(Custom fog
    /// setting index)`, that setting alone (riverworld's sky: setting 1,
    /// `haze_skydome`). Tested before `don't fog me`, as the game does.
    Custom(i32),
}

impl Fog {
    /// `method`'s fog from its `shader flags`.
    pub fn of(method: &RenderMethod) -> Self {
        if method.flags.contains(GlobalRenderMethodFlags::UseCustomSetting) {
            Fog::Custom(method.custom_fog_setting_index)
        } else if method.flags.contains(GlobalRenderMethodFlags::DontFogMe) {
            Fog::Off
        } else {
            Fog::View
        }
    }
}

/// One pass of a material, with what it binds.
#[derive(Debug, Clone)]
struct MaterialPass {
    pass: PassRef,
    textures: Vec<MaterialTexture>,
    /// The positions in `textures` of the dynamic cubemaps, which each draw
    /// takes from its instance ([`Halo3LevelState::dynamic_cubemap`]).
    dynamic: Vec<usize>,
    /// The textures the method's image choices pick per draw.
    framed: Vec<FramedBinding>,
    stages: Vec<ShaderStage>,
}

/// `textures` with each dynamic cubemap (positions `dynamic`) replaced by
/// the one `draw`'s instance binds.
fn draw_cubemaps(textures: &[MaterialTexture], dynamic: &[usize], state: &Halo3LevelState, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
    let mut out = textures.to_vec();
    if let Some(instance) = draw.scene.instances.get(draw.instance as usize) {
        for &i in dynamic {
            if let Some(slot) = out.get_mut(i) {
                *slot = state.dynamic_cubemap(instance);
            }
        }
    }
    out
}

/// A structure part's material: a render method, its BSP, and the lighting
/// its parts draw with.
pub struct Halo3LevelMaterial {
    pub lighting: Halo3Lighting,
    pub bsp: u8,
    pub transparent: bool,
    passes: HashMap<(&'static str, VertexKind), MaterialPass>,
    params: Arc<HashMap<String, BlockValue>>,
    /// The method's parameters that run on the clock (`Method::animations`).
    animations: Arc<[Gen3Animation]>,
    /// Its image choices (`Method::frames`).
    frames: Arc<[MethodFrame]>,
    fog: Fog,
    sort_layer: SortLayer,
    state: Arc<Halo3LevelState>,
    plain: PlainMaterial,
    layout: blam_render::rasterizer::VertexLayoutId,
}

impl Halo3LevelMaterial {
    fn game_entry(&self, entry: EntryName) -> Option<&'static str> {
        match entry {
            ALBEDO => Some("albedo"),
            STATIC_LIGHTING | TRANSPARENT => Some(self.lighting.entry()),
            super::shadows::SHADOW_GENERATE => Some("shadow_generate"),
            _ => None,
        }
    }

    fn game_pass(&self, entry: EntryName, vertex: VertexKind) -> Option<&MaterialPass> {
        let name = self.game_entry(entry)?;
        // Opaque and transparent parts take their own stage.
        if (entry == TRANSPARENT) != self.transparent && entry != ALBEDO {
            return None;
        }
        if entry == ALBEDO && self.transparent {
            return None;
        }
        self.passes.get(&(name, vertex))
    }

    fn is_plain(entry: EntryName) -> bool {
        entry.0.starts_with("plain_")
    }

    /// A uniform's value for one draw.
    fn value(&self, name: &str, draw: &DrawContext<'_>, globals: &Halo3ViewGlobals) -> Option<BlockValue> {
        let values = MethodValues {
            params: &self.params,
            animations: &self.animations,
            time: draw.scene.constants.view.time,
            fog: self.fog,
            bsp: Some(self.bsp),
            state: &self.state,
        };
        values.value(name, draw.scene.instance_now(draw.instance).as_deref(), draw.view, globals)
    }
}

/// A Reach method's texture LOD biases as `resolve_method` stores them in
/// its params (`<uniform>_lod_bias` → `(mode, by height)`).
#[cfg_attr(not(test), allow(dead_code))]
fn params_lod_biases(params: &HashMap<String, BlockValue>) -> Vec<(String, LodBias)> {
    params
        .iter()
        .filter_map(|(name, value)| {
            let uniform = name.strip_suffix(LOD_BIAS_SUFFIX)?;
            let BlockValue::Floats(rows) = value else { return None };
            let row = rows.first()?;
            Some((uniform.to_owned(), LodBias { mode: row[0] as u8, by_height: row[1] != 0.0 }))
        })
        .collect()
}

/// What a game pass's block reads beyond the engine's globals: a render
/// method's own values and fog, the lightmap of its BSP, and the level's
/// probes.
struct MethodValues<'a> {
    params: &'a HashMap<String, BlockValue>,
    /// The parameters that run on the clock, and the draw's time (the
    /// scene's view time: the live view's clock, a still's moment).
    animations: &'a [Gen3Animation],
    time: f32,
    fog: Fog,
    bsp: Option<u8>,
    state: &'a Halo3LevelState,
}

impl MethodValues<'_> {
    fn value(&self, name: &str, instance: Option<&Instance>, view: &View, globals: &Halo3ViewGlobals) -> Option<BlockValue> {
        #[cfg(test)]
        if let Some(found) = param_override(name) {
            return Some(found);
        }
        // Looked up once (FRAME-PERF: twice a member a draw was a fifth of
        // the frame's CPU on s3d_reactor).
        let param = self.params.get(name);
        // A texture's sampler LOD bias, stored as `(mode, by height)`.
        if name.ends_with(LOD_BIAS_SUFFIX) {
            let bias = match param {
                Some(BlockValue::Floats(rows)) => rows.first().map_or(0.0, |row| LodBias { mode: row[0] as u8, by_height: row[1] != 0.0 }.at(view.size[1])),
                _ => 0.0,
            };
            return Some(BlockValue::vec4([bias, 0.0, 0.0, 0.0]));
        }
        // The foliage's `tree animation timer` extern, from the draw's time.
        if name == crate::app::model_preview::next::games::reach::materials::TREE_ANIMATION_COEFF {
            return Some(BlockValue::vec4([blam_sim::render::parameter_animation_gen3::halo3_tree_animation_timer(self.time), 0.0, 0.0, 0.0]));
        }
        if let Some(found) = animated(param, self.animations, name, self.time) {
            return Some(found);
        }
        if let Some(found) = param {
            return Some(found.clone());
        }
        if name == "Nodes" {
            let rows = instance.map_or_else(|| node_rows(&blam_sim::math::bounds::IDENTITY_TRANSFORM), |i| node_rows(&i.transform));
            return Some(BlockValue::Floats(rows.to_vec()));
        }
        if name.contains("lighting_constant_") || name.starts_with("k_ps_dominant_light") {
            let lighting = match instance.map(|i| i.lighting) {
                Some(InstanceLighting::Probe(k)) => self.state.probes.get(k as usize).copied().unwrap_or(globals.default_lighting),
                _ => globals.default_lighting,
            };
            return probe_value(name, &lighting);
        }
        if let Some(n) = name.strip_prefix("p_lightmap_compress_constant_") {
            let bsp = self.bsp.or_else(|| instance.and_then(|i| i.cluster).map(|(b, _)| b));
            let lightmap = bsp.and_then(|b| self.state.lightmap(b));
            if n == "using_dxt" {
                return Some(BlockValue::Int(i32::from(lightmap.is_none_or(|l| l.using_dxt))));
            }
            let c = lightmap.map_or([[0.0; 4]; 3], |l| l.compress);
            return c.get(n.parse::<usize>().ok()?).copied().map(BlockValue::vec4);
        }
        if name.starts_with("v_atmosphere_constant_") {
            let fogged = Halo3ViewGlobals { atmosphere: self.state.fog_constants(self.fog, globals), ..*globals };
            return halo3_global(name, view, &fogged);
        }
        halo3_global(name, view, globals)
    }
}

/// A test-only probe: `BABOON_H3_PARAMS=<uniform>=<float>,...` sets those
/// uniforms on every structure draw (all four lanes), to weigh one term of
/// a material against a shot.
#[cfg(test)]
fn param_override(name: &str) -> Option<BlockValue> {
    static PARAMS: std::sync::OnceLock<Vec<(String, f32)>> = std::sync::OnceLock::new();
    let params = PARAMS.get_or_init(|| {
        std::env::var("BABOON_H3_PARAMS")
            .unwrap_or_default()
            .split(',')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (k.trim().to_owned(), v.trim().parse().expect("BABOON_H3_PARAMS: a float")))
            .collect()
    });
    params.iter().find(|(k, _)| k == name).map(|(_, v)| BlockValue::vec4([*v; 4]))
}

/// `name`'s value at `time` when one of `animations` writes it: its baked
/// value (zero without one) with each of those animations applied at `time`,
/// as `render_method_submit` updates a render method's animated parameters
/// every frame (the object view's `Halo3Material::value` does the same from
/// its own values). The level's structure and layers have no owning object,
/// so `unique_id` takes no shift. `None` when none writes it.
fn animated(base: Option<&BlockValue>, animations: &[Gen3Animation], name: &str, time: f32) -> Option<BlockValue> {
    let mut writes = animations.iter().filter(|animation| animation.uniform == name).peekable();
    writes.peek()?;
    let mut slot = match base {
        Some(BlockValue::Floats(rows)) => rows.first().copied().unwrap_or([0.0; 4]),
        _ => [0.0; 4],
    };
    for animation in writes {
        animation.apply(&mut slot, time, 0, None);
    }
    Some(BlockValue::vec4(slot))
}

impl MaterialPasses for Halo3LevelMaterial {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        params_lod_biases(&self.params)
    }


    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        if Self::is_plain(entry) {
            // The debug colourings, on this material's vertices.
            return self.plain.pass(entry, vertex).map(|pass| PassRef { layout: self.layout, ..pass });
        }
        self.game_pass(entry, vertex).map(|p| p.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if Self::is_plain(entry) {
            return self.plain.textures(entry);
        }
        // A material draws on one vertex type.
        [VertexKind::World, VertexKind::Rigid, VertexKind::Skinned]
            .into_iter()
            .find_map(|vertex| self.game_pass(entry, vertex))
            .map(|p| p.textures.clone())
            .unwrap_or_default()
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        if Self::is_plain(entry) { self.plain.uniforms(entry) } else { Vec::new() }
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        if Self::is_plain(entry) {
            return None;
        }
        let interface = draw.pass.interface.as_deref()?;
        let globals = self.state.view();
        // `BABOON_H3_LIGHTS_DEBUG=1`: once per process, a lit pass's block
        // members that name lights, and the view's simple light count.
        #[cfg(test)]
        if std::env::var_os("BABOON_H3_LIGHTS_DEBUG").is_some() {
            static ONCE: std::sync::Once = std::sync::Once::new();
            if entry == STATIC_LIGHTING {
                ONCE.call_once(|| {
                    let names: Vec<&str> = interface.block.iter().flat_map(|b| b.members.iter()).map(|m| m.name.as_str()).filter(|n| n.contains("light")).collect();
                    eprintln!("H3 lit pass light members {names:?}; view simple lights {}", globals.simple_lights.count);
                });
            }
        }
        Some(write_block(interface, |name| self.value(name, draw, &globals)))
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if Self::is_plain(entry) {
            return self.plain.textures(entry);
        }
        let vertex = [VertexKind::World, VertexKind::Rigid, VertexKind::Skinned].into_iter().find_map(|v| self.game_pass(entry, v));
        vertex
            .map(|p| {
                let mut textures = draw_cubemaps(&p.textures, &p.dynamic, &self.state, draw);
                draw_frames(&mut textures, &p.framed, &self.frames, draw.scene.constants.view.time);
                soft_fade_depth(p.pass.interface.as_deref(), draw, &mut textures);
                textures
            })
            .unwrap_or_default()
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        // A game pass's block holds the instance's matrix and probe.
        Self::is_plain(entry)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.passes.values().flat_map(|p| p.stages.iter()).find(|s| s.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        self.sort_layer
    }
}

/// A material a scene build asks for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MaterialKey {
    bsp: u8,
    material: u16,
    lighting: Halo3Lighting,
    per_vertex_layout: bool,
    /// World and rigid passes are kept apart: a material's textures are its
    /// entry's, whichever vertex stage the pass links.
    vertex: VertexKind,
}

/// The state a structure or instanced-geometry pass draws under, as
/// `c_structure_renderer` sets it: `render_albedo` (depth written) and
/// `render_static_lighting` (depth read) cull clockwise faces
/// (`_cull_mode_cw`, the back faces: [`CullKey::BACK`], as the objects'
/// `gen3_set_cull`); a blended part (`blend` given) draws among the
/// transparents, which cull the same faces: `c_transparency_renderer::render`
/// (MCC `0x1802A92EC`) sets the cull bits to `D3D11_CULL_FRONT`, the
/// `_cull_mode_cw` of `render_debug_transparent_cull`, true and compiled in
/// (Ares `render_transparents.cpp:686`). Two-sided glass carries both faces
/// in its mesh (riverworld's `glass_wall*` parts: every triangle twice, one
/// per side), so drawing both would put the back copy's saturated fresnel
/// (alpha 1) over the front one. Without the
/// cull, a back face lying on another instance's front face (cyberdyne's
/// `modpiece_nobraces_01` against `modpiece_cables_corner01`) fights it.
fn structure_pass_state(entry: &str, blend: Option<BlendKey>) -> PassState {
    // Tests' before/after shots: `BABOON_STRUCTURE_CULL_OFF=1` draws both
    // faces as before the fix.
    #[cfg(test)]
    if std::env::var_os("BABOON_STRUCTURE_CULL_OFF").is_some_and(|v| v == "1") {
        let mut state = structure_pass_state_game(entry, blend);
        state.cull = CullKey::NONE;
        return state;
    }
    structure_pass_state_game(entry, blend)
}

/// The structure's albedo state: opaque, back faces culled, and the stencil
/// the game draws every cluster and instance part under.
/// `c_structure_renderer::render_cluster_parts` (MCC halo3.dll
/// `0x1802801F8`) and `render_instance_mesh_part` (`0x180280A4A`) call
/// `set_stencil_mode_with_value` (`0x1802782FC`) with mode 16
/// `_stencil_mode_object_rendering` and the value `0x1F` (a cluster) or
/// `alpha_byte >> 3` (an instance, 31 unfaded). Mode 16 is
/// `0x38188B81888FF040`: a `GREATER_EQUAL` test over read mask `0x1F`
/// (the fade against `rasterizer_stipple_initialize`'s dither), and a
/// `REPLACE` on pass, with `KEEP` on fail and depth fail, over write mask
/// `0xE0`. So where the structure passes depth, it rewrites bits 5–7 with
/// its value's, which are 0. That clears the decorators' bit 32
/// (`_stencil_mode_decorators`, drawn first in `render_albedo`) wherever
/// the floor covers a decorator, and the decals' `NOT_EQUAL 32` test
/// passes there again. Objects write `0x20 + (alpha >> 3)` to keep decals
/// off themselves; their albedo states do not model that.
pub fn structure_albedo_state() -> PassState {
    PassState { cull: CullKey::BACK, stencil: structure_albedo_stencil(), ..PassState::opaque() }
}

/// Mode 16 with the structure's value ([`structure_albedo_state`]), as a
/// stencil state that does not depend on the reference. Halo 3 has no
/// stipple dither in the stencil here, so bits 0–4 are 0 when the albedo
/// stage draws. An unfaded part's 31 passes `GREATER_EQUAL` over them, so
/// the test is `Always`. The replace writes the value's bits 5–7, which
/// are 0, so it is `Zero` over the write mask `0xE0`. Neither reads the
/// reference.
pub fn structure_albedo_stencil() -> StencilKey {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Zero,
    };
    StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 0x1F, write_mask: 0xE0 })
}

fn structure_pass_state_game(entry: &str, blend: Option<BlendKey>) -> PassState {
    match blend {
        _ if entry == "albedo" => structure_albedo_state(),
        Some(blend) => PassState { cull: CullKey::BACK, ..PassState::blended(blend) },
        None => PassState { cull: CullKey::BACK, depth_write: false, ..PassState::opaque() },
    }
}

/// The render-method entry a caster's shadow map draws (entry 10).
const SHADOW_GENERATE_ENTRY: &str = "shadow_generate";

/// The entries a level material is built with: its lit entry, after
/// `albedo` for an opaque method; and an opaque method's own
/// `shadow_generate` where it alpha-tests, which
/// `c_structure_renderer::render_shadows_generate` (halo3.dll 0x180280054;
/// ODST atlas_tag_test 0x140940AA0) draws every cluster and instance part
/// of a dynamic light's shadow map with (a method that does not
/// alpha-test draws the same depth through the rig's shared caster,
/// `shadows::ShadowGenerateMaterial`).
fn level_entries(definition: &RenderMethodDefinition, options: &[usize], transparent: bool, lighting: Halo3Lighting) -> Vec<&'static str> {
    if transparent {
        return vec![lighting.entry()];
    }
    let mut entries = vec!["albedo", lighting.entry()];
    if definition.entry_points.iter().any(|e| e == SHADOW_GENERATE_ENTRY) && super::shadows::alpha_tested(definition, options) {
        entries.push(SHADOW_GENERATE_ENTRY);
    }
    entries
}

/// What a material is built from.
#[derive(Debug, Clone)]
struct MaterialRequest {
    key: MaterialKey,
    method: Option<TagRef>,
    colour: [f32; 4],
    vertices: Vec<VertexKind>,
}

/// What a scene build asks a material for: `bsp`'s material `material`
/// (render method `method`) lit by `lighting`, drawn on `vertex` vertices in
/// the per-vertex layout or the base one; `colour` its debug colour.
#[derive(Debug, Clone, Copy)]
pub struct MaterialAsk<'a> {
    pub bsp: u8,
    pub material: u16,
    pub method: Option<&'a TagRef>,
    pub lighting: Halo3Lighting,
    pub vertex: VertexKind,
    pub per_vertex_layout: bool,
    pub colour: [f32; 4],
}

/// `UserParameterTexture_<name>` → (bitmap, image, sampler).
type MethodBitmaps = HashMap<String, (String, i16, SamplerState)>;

/// A render method's `FrameIndex` animation: which of its bitmap's `count`
/// images binds at a draw's time.
struct MethodFrame {
    animation: Gen3Animation,
    count: usize,
}

/// A pass's texture an image choice binds: its position among the pass's
/// textures, the choice (an index into the method's frames) and every image
/// of its bitmap as a texture of its own (a key per image).
#[derive(Debug, Clone)]
struct FramedBinding {
    position: usize,
    frame: usize,
    images: Vec<MaterialTexture>,
}

/// `interface`'s textures that one of `method`'s image choices binds, each
/// with every image of its bitmap ready to bind (`BitmapSource`: the image
/// it names, the binding's kind and the parameter's sampler).
fn framed_bindings(interface: &WgpuInterface, method: &Method, source: &TagSource) -> Vec<FramedBinding> {
    interface
        .textures
        .iter()
        .enumerate()
        .filter_map(|(position, texture)| {
            let frame = method.frames.iter().position(|f| f.animation.uniform == texture.name)?;
            let (path, _, sampler) = method.bitmaps.get(&texture.name)?;
            let images = (0..method.frames[frame].count)
                .map(|image| {
                    let image = i16::try_from(image).unwrap_or(i16::MAX);
                    BitmapSource { source: source.clone(), path: path.clone(), image, kind: texture.kind }.texture(*sampler)
                })
                .collect();
            Some(FramedBinding { position, frame, images })
        })
        .collect()
}

/// `textures` with each image choice's texture swapped for the image it picks
/// at `time` (`render_method_submit_volatile_per_node`: `floor(fmod(f(t),
/// count))`, `Gen3Animation::frame` as the object view's
/// `Halo3Material::animated_frame` picks). The level has no owning object:
/// owner 0, no object functions.
fn draw_frames(textures: &mut [MaterialTexture], framed: &[FramedBinding], frames: &[MethodFrame], time: f32) {
    for binding in framed {
        let Some(frame) = frames.get(binding.frame) else { continue };
        let image = frame.animation.frame(binding.images.len(), time, 0, None);
        if let (Some(slot), Some(texture)) = (textures.get_mut(binding.position), binding.images.get(image)) {
            slot.clone_from(texture);
        }
    }
}

/// A render method read and resolved.
struct Method {
    definition: Arc<RenderMethodDefinition>,
    options: Vec<usize>,
    params: HashMap<String, BlockValue>,
    /// The animated parameters that run on the clock (`Gen3Animation::moves`;
    /// image choices left out), applied over `params` per draw at the
    /// scene's time. The rest stay as `params` holds them (their time-0
    /// value: `xform`).
    animations: Arc<[Gen3Animation]>,
    /// The image choices that run on the clock (`FrameIndex` animations),
    /// each with its bitmap's image count.
    frames: Arc<[MethodFrame]>,
    bitmaps: MethodBitmaps,
    /// `UserParameterTexture_<name>` of each dynamic cubemap extern.
    dynamic: Vec<String>,
    fog: Fog,
    sort_layer: SortLayer,
}

/// What a level build made, for the panel and the tests.
#[derive(Debug, Clone, Default)]
pub struct Halo3BuildStats {
    pub materials: usize,
    pub passes: usize,
    /// Each refused pass or unread method, once.
    pub failures: Vec<String>,
}

impl Halo3BuildStats {
    fn fail(&mut self, why: String) {
        if !self.failures.contains(&why) {
            self.failures.push(why);
        }
    }
}

/// Builds a level's Halo 3 materials: requests first (as the scene build
/// walks parts and instances), then every requested pass translated at
/// once, on the load's worker.
pub struct Halo3MaterialBuilder {
    source: TagSource,
    reader: TagReader,
    shaders: Halo3Shaders,
    names: blam_tags::text::TagNameIndex,
    state: Arc<Halo3LevelState>,
    requests: Vec<MaterialRequest>,
    index: HashMap<MaterialKey, u32>,
    methods: HashMap<String, Option<Arc<Method>>>,
    pub stats: Halo3BuildStats,
}

impl Halo3MaterialBuilder {
    pub fn new(source: &TagSource, definitions_root: &Path, state: Arc<Halo3LevelState>) -> Self {
        let game = source.game().map_or("halo3", |g| g.as_str());
        Self {
            source: source.clone(),
            reader: TagReader::new(source),
            shaders: Halo3Shaders::new(source),
            names: blam_tags::text::TagNameIndex::load_game_folder(definitions_root, game).unwrap_or_default(),
            state,
            requests: Vec::new(),
            index: HashMap::new(),
            methods: HashMap::new(),
            stats: Halo3BuildStats::default(),
        }
    }

    /// The material `ask` names: its index into the builder's materials,
    /// in request order.
    pub fn request(&mut self, ask: MaterialAsk<'_>) -> u32 {
        let key = MaterialKey {
            bsp: ask.bsp,
            material: ask.material,
            lighting: ask.lighting,
            per_vertex_layout: ask.per_vertex_layout,
            vertex: ask.vertex,
        };
        if let Some(&found) = self.index.get(&key) {
            let request = &mut self.requests[found as usize];
            if !request.vertices.contains(&ask.vertex) {
                request.vertices.push(ask.vertex);
            }
            return found;
        }
        let at = self.requests.len() as u32;
        self.requests.push(MaterialRequest { key: key.clone(), method: ask.method.cloned(), colour: ask.colour, vertices: vec![ask.vertex] });
        self.index.insert(key, at);
        at
    }

    /// `(bsp, material)` of each requested material, in order.
    pub fn origins(&self) -> Vec<(u8, u16)> {
        self.requests.iter().map(|r| (r.key.bsp, r.key.material)).collect()
    }

    fn method(&mut self, reference: &TagRef) -> Option<Arc<Method>> {
        let key = format!("{}.{}", reference.path, reference.group).to_ascii_lowercase();
        if let Some(found) = self.methods.get(&key) {
            return found.clone();
        }
        let made = self.read_method(reference).map_err(|why| self.stats.fail(why)).ok().map(Arc::new);
        self.methods.insert(key, made.clone());
        made
    }

    /// Every pass `requests` will ask for, translated ahead on several
    /// threads into the load's memo (LOAD-PERF F): the same entries and
    /// vertices [`Self::finish_with_methods`] asks for, so its own asks find
    /// them. Changes nothing it gets; outside a load's memo, nothing runs.
    fn prewarm(&mut self, requests: &[MaterialRequest]) {
        if blam_shade::hlsl::program_memo::current().is_none() {
            return;
        }
        let mut passes = Vec::new();
        for request in requests {
            let Some(method) = request.method.as_ref().and_then(|m| self.method(m)) else { continue };
            let transparent = method.definition.blend(&method.options) != Gen3Blend::Opaque;
            let entries = level_entries(&method.definition, &method.options, transparent, request.key.lighting);
            for entry in entries {
                for &vertex in &request.vertices {
                    passes.extend(Halo3Shaders::prewarm_pass(&method.definition, &method.options, entry, Halo3Vertex::from(vertex), &[]));
                }
            }
        }
        crate::app::model_preview::gen3::shaders::prewarm_passes(&self.source, &passes);
    }

    fn read_method(&mut self, reference: &TagRef) -> Result<Method, String> {
        let group = self
            .names
            .group_tag_for(&reference.group)
            .ok_or_else(|| format!("{}: unknown group {}", reference.path, reference.group))?;
        let tag = self.reader.load(&reference.path, &reference.group, group.to_be_bytes()).map_err(|e| format!("{}: {e}", reference.path))?;
        let method = RenderMethod::from_tag(&tag).map_err(|e| format!("{}: {e}", reference.path))?;
        resolve_method(&self.reader, &mut self.shaders, &reference.path, &method)
    }

    /// One pass of `method` translated and its textures chosen, or why not.
    fn pass(&mut self, method: &Method, entry: &str, vertex: VertexKind, request: &MaterialRequest, layout: &VertexLayout) -> Result<MaterialPass, String> {
        let made = self.shaders.method_pass(&method.definition, &method.options, entry, Halo3Vertex::from(vertex), &[])?;
        let interface = made.interface.clone().ok_or("a pass without an interface")?;
        let fed = layout_semantics(layout);
        if let Some(missing) = interface.attributes.iter().find(|a| !fed.contains(&a.semantic.as_str())) {
            return Err(format!("{} {entry}: reads {} the level's vertices lack", method.definition.path, missing.semantic));
        }
        let mut stages = Vec::new();
        let mut register = |id: ShaderId| -> Result<ShaderId, String> {
            let stage = self.shaders.stage(id).ok_or("a pass naming a stage not kept")?;
            #[allow(unused_mut)]
            let mut source = stage.source.clone();
            // H3-RECT diagnostics: `BABOON_H3_GLSL_DUMP=<dir>` writes each
            // level pass stage; `BABOON_H3_GLSL_SUB=<from>=><to>` (with
            // `BABOON_H3_GLSL_SUB_IN=<definition path part>`) edits the
            // text of the matching definitions' stages.
            #[cfg(test)]
            {
                let fragment = stage.stage == Stage::Pixel;
                if let Ok(dir) = std::env::var("BABOON_H3_GLSL_DUMP") {
                    let name = format!("{}-{entry}-{:?}-{}.glsl", method.definition.path.replace(['\\', '/'], "_"), vertex, if fragment { "ps" } else { "vs" });
                    let _ = std::fs::write(std::path::Path::new(&dir).join(name), source.as_bytes());
                }
                if let (Ok(sub), Ok(within)) = (std::env::var("BABOON_H3_GLSL_SUB"), std::env::var("BABOON_H3_GLSL_SUB_IN"))
                    && method.definition.path.contains(within.as_str())
                    && let Some((from, to)) = sub.split_once("=>")
                {
                    source = Arc::from(source.replace(from, to));
                }
            }
            let cached = ShaderStage {
                label: "halo3 pass",
                source: StageSource::Glsl { source, fragment: stage.stage == Stage::Pixel },
                entry: "main".to_owned(),
            };
            let id = cached.id();
            stages.push(cached);
            Ok(id)
        };
        let vertex_id = register(made.vertex)?;
        let fragment_id = made.fragment.map(&mut register).transpose()?;
        let textures = interface.textures.iter().map(|t| self.texture(method, request, &t.name, t.kind)).collect();
        let dynamic = dynamic_positions(&interface, &method.dynamic);
        let framed = framed_bindings(&interface, method, &self.source);
        let transparent = method.definition.blend(&method.options) != Gen3Blend::Opaque;
        let state = if entry == SHADOW_GENERATE_ENTRY {
            super::shadows::shadow_generate_state()
        } else {
            structure_pass_state(entry, transparent.then(|| blend_key(method.definition.blend(&method.options))))
        };
        Ok(MaterialPass {
            pass: PassRef { vertex: vertex_id, fragment: fragment_id, layout: layout.id(), interface: Some(interface), state },
            textures,
            dynamic,
            framed,
            stages,
        })
    }

    /// The texture a pass binds for `name`.
    fn texture(&self, method: &Method, request: &MaterialRequest, name: &str, kind: InterfaceTextureKind) -> MaterialTexture {
        if let Some((path, image, sampler)) = method.bitmaps.get(name) {
            let source = BitmapSource { source: self.source.clone(), path: path.clone(), image: *image, kind };
            return source.texture(*sampler);
        }
        if let Some(frame) = albedo_stage_texture(name, kind) {
            return frame;
        }
        let name = name.strip_prefix("GlobalTexture_").unwrap_or(name);
        let lightmap = self.state.lightmap(request.key.bsp);
        let clamp = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };
        let wrap = SamplerState { filter: Filter::Bilinear, ..SamplerState::wrap() };
        match (name, lightmap) {
            ("lightprobe_texture_array", Some(l)) => {
                BitmapSource { source: self.source.clone(), path: l.lightprobe.clone(), image: 0, kind }.texture(clamp)
            }
            ("dominant_light_intensity_map", Some(l)) => {
                BitmapSource { source: self.source.clone(), path: l.intensity.clone(), image: 0, kind }.texture(wrap)
            }
            ("lightprobe_texture_array" | "dominant_light_intensity_map", None) => constant_texture(kind, [0, 0, 0, 255]),
            _ => constant_texture(kind, [255; 4]),
        }
    }

    /// [`Self::finish`], with each material's render method as built (its
    /// definition, options, vertex types and layout), `None` where its
    /// method did not read: what ODST's fade pre-pass is translated from
    /// (`odst::stipple::stipple_passes`).
    pub fn finish_with_methods(mut self) -> (Vec<MaterialEntry>, Vec<ShaderStage>, Halo3BuildStats, Vec<Option<BuiltMethod>>) {
        let requests = std::mem::take(&mut self.requests);
        self.prewarm(&requests);
        let mut materials = Vec::with_capacity(requests.len());
        let mut built = Vec::with_capacity(requests.len());
        let mut stages: Vec<ShaderStage> = Vec::new();
        // The ids already in `stages`: each stage hashed once, not against
        // every stage kept (LOAD-PERF D: 7.8 % of s3d_turf's load).
        let mut kept: std::collections::HashSet<ShaderId> = std::collections::HashSet::new();
        for request in &requests {
            let layout = if request.key.per_vertex_layout { per_vertex_layout() } else { base_layout() };
            let method = request.method.as_ref().and_then(|m| self.method(m));
            let mut passes = HashMap::new();
            let mut transparent = false;
            let (mut fog, mut sort_layer, mut params) = (Fog::View, SortLayer::NORMAL, HashMap::new());
            let mut animations: Arc<[Gen3Animation]> = Arc::from(Vec::new());
            let mut frames: Arc<[MethodFrame]> = Arc::from(Vec::new());
            if let Some(method) = &method {
                transparent = method.definition.blend(&method.options) != Gen3Blend::Opaque;
                fog = method.fog;
                sort_layer = method.sort_layer;
                params.clone_from(&method.params);
                animations = Arc::clone(&method.animations);
                frames = Arc::clone(&method.frames);
                let entries = level_entries(&method.definition, &method.options, transparent, request.key.lighting);
                for entry in entries {
                    if !method.definition.entry_points.iter().any(|e| e == entry) {
                        self.stats.fail(format!("{} has no entry {entry}", method.definition.path));
                        continue;
                    }
                    for &vertex in &request.vertices {
                        match self.pass(method, entry, vertex, request, &layout) {
                            Ok(pass) => {
                                self.stats.passes += 1;
                                for stage in &pass.stages {
                                    if kept.insert(stage.id()) {
                                        stages.push(stage.clone());
                                    }
                                }
                                passes.insert((entry, vertex), pass);
                            }
                            Err(why) => self.stats.fail(why),
                        }
                    }
                }
            }
            built.push(method.as_ref().map(|m| BuiltMethod {
                definition: Arc::clone(&m.definition),
                options: m.options.clone(),
                vertices: request.vertices.clone(),
                layout: layout.id(),
                transparent,
            }));
            materials.push(MaterialEntry {
                passes: Arc::new(Halo3LevelMaterial {
                    lighting: request.key.lighting,
                    bsp: request.key.bsp,
                    transparent,
                    passes,
                    params: Arc::new(params),
                    animations,
                    frames,
                    fog,
                    sort_layer,
                    state: Arc::clone(&self.state),
                    plain: PlainMaterial::new(request.colour),
                    layout: layout.id(),
                }),
            });
        }
        self.stats.materials = materials.len();
        (materials, stages, self.stats, built)
    }
}

/// A level material's render method as the builder built it.
#[derive(Clone)]
pub struct BuiltMethod {
    pub definition: Arc<RenderMethodDefinition>,
    pub options: Vec<usize>,
    /// The vertex types its instances draw on.
    pub vertices: Vec<VertexKind>,
    pub layout: blam_render::rasterizer::VertexLayoutId,
    /// Blended: not an opaque pass ODST's fade wraps.
    pub transparent: bool,
}

/// The sampler groups a level layer pass of `method` binds with
/// ([`method_sampler_groups`] of [`method_parameters`]' bitmaps), for the
/// sampler sweep (`harness::sampler_sweep`).
#[cfg(test)]
pub(in crate::app::model_preview) fn level_sampler_groups(method: &RenderMethod, resolved: &ResolvedRenderMethod, game: Option<crate::core::game::GameId>) -> Vec<(String, u32)> {
    method_sampler_groups(&method_parameters(method, resolved, game).1)
}

/// `method` resolved (`what` names it in errors): its definition's shader
/// source, options, parameters as uniforms and textures, fog and sort layer.
/// `bitmaps`' textures named with a sampler state id, equal states one id
/// (names sorted, so a method's pass key is stable).
fn method_sampler_groups(bitmaps: &MethodBitmaps) -> Vec<(String, u32)> {
    let mut names: Vec<&String> = bitmaps.keys().collect();
    names.sort();
    let mut states: Vec<SamplerState> = Vec::new();
    names
        .into_iter()
        .map(|name| {
            let state = bitmaps[name].2;
            let id = states.iter().position(|known| *known == state).unwrap_or_else(|| {
                states.push(state);
                states.len() - 1
            });
            (name.clone(), id as u32)
        })
        .collect()
}

fn resolve_method(reader: &TagReader, shaders: &mut Halo3Shaders, what: &str, method: &RenderMethod) -> Result<Method, String> {
    let rmdf = reader
        .render_method_definition(&method.definition_path)
        .ok_or_else(|| format!("{what}: {} did not read", method.definition_path))?;
    let definition = shaders
        .definition(&method.definition_path)
        .ok_or_else(|| format!("{what}: {} has no shader source", method.definition_path))?;
    let resolved = ResolvedRenderMethod::resolve(method, &rmdf, |path| reader.render_method_option(path).map(|o| (*o).clone()));
    let (mut params, bitmaps, dynamic) = method_parameters(method, &resolved, reader.source().game());
    // Reach's samplers' LOD bias for each parameter's own bitmap, as
    // `(mode, by height)`: `MethodValues::value` takes it at the view's height.
    if reader.rules().sim.render_method_dialect == blam_tags::render_method::dialect::RenderMethodDialect::Reach {
        // Every bitmap parameter, an extern's too: the bake gives each
        // postprocess texture a mode and the submit sets it before binding
        // the bitmap or the extern (haloreach.dll 0x1802637F4).
        let parameters = resolved.parameters.iter().filter(|parameter| parameter.parameter_type == blam_tags::render_method::RenderMethodParameterType::Bitmap);
        for parameter in parameters {
            let uniform = format!("UserParameterTexture_{}", parameter.name);
            let path = bitmaps.get(&uniform).map(|(path, _, _)| path.as_str()).unwrap_or_default();
            let bias = crate::app::model_preview::gen3::materials::reach_lod_bias(reader, method, &parameter.name, path);
            params.insert(format!("{uniform}{LOD_BIAS_SUFFIX}"), BlockValue::vec4([f32::from(bias.mode), f32::from(u8::from(bias.by_height)), 0.0, 0.0]));
        }
    }
    // What runs on the clock is written per draw at the scene's time
    // (`MethodValues::value`); an image choice is not a block value.
    let (frames, animations): (Vec<Gen3Animation>, Vec<Gen3Animation>) = parameter_animations(method, reader.rules().gen3.clock)
        .into_iter()
        .filter(Gen3Animation::moves)
        .partition(|animation| animation.writes == Gen3Animated::Frame);
    let animations = animations.into();
    // An image choice binds one of the bitmap's images per draw
    // (`render_method_submit_volatile_per_node`: `bitmaps.count` of the
    // bitmap the texture names); one with a single image has nothing to pick.
    let frames = frames
        .into_iter()
        .filter_map(|animation| {
            let (path, _, _) = bitmaps.get(&animation.uniform)?;
            let count = reader
                .load(path, "bitmap", *b"bitm")
                .map_or(0, |tag| blam_sim::tag_files::tag_fields::elements(tag.root(), "bitmaps*").len());
            (count > 1).then_some(MethodFrame { animation, count })
        })
        .collect();
    let fog = Fog::of(method);
    let sort_layer = match method.sort_layer.get() {
        GlobalSortLayer::PrePass => SortLayer::PRE,
        GlobalSortLayer::PostPass => SortLayer::POST,
        _ => SortLayer::NORMAL,
    };
    let options = method.options.iter().map(|o| (*o).max(0) as usize).collect();
    Ok(Method { definition, options, params, animations, frames, bitmaps, dynamic, fog, sort_layer })
}

// ---------------------------------------------------------------------------
// B-8's layer materials

/// The entry a layer method material answers (B-8's `LayerMaterial` asks
/// its inner material for it).
pub const LAYER_METHOD: EntryName = EntryName("halo3_layer_method");

/// A structure or layer method's `textures` (one per its interface's
/// textures, in that order) with the soft fade's `depth_map` on the scene
/// depth where `draw`'s stage may sample it, as the objects' draws bind it
/// ([`materials::bind_soft_fade_depth`]): `shader` and `halogram` both
/// carry the `soft_fade` category (s3d_lockout's lava streams).
///
/// [`materials::bind_soft_fade_depth`]: super::materials::bind_soft_fade_depth
fn soft_fade_depth(interface: Option<&WgpuInterface>, draw: &DrawContext<'_>, textures: &mut [MaterialTexture]) {
    if let Some(interface) = interface
        && super::materials::soft_fade_reads_depth(draw.stage, draw.view)
    {
        super::materials::bind_soft_fade_depth(&interface.textures, &[], textures);
    }
}

/// A frame target a pass samples by name: the scene copy water refracts
/// (`scene_ldr_texture`), the depth (`depth_buffer`, `tex_scene_depth`),
/// the albedo stage's targets.
pub fn frame_texture_named(name: &str) -> Option<MaterialTexture> {
    let name = name.strip_prefix("GlobalTexture_").unwrap_or(name);
    let target = match name {
        "scene_ldr_texture" => SCENE_COPY,
        "depth_buffer" | "tex_scene_depth" | "scene_depth_texture" => TargetRef::Depth,
        "albedo_texture" => ALBEDO_TARGET,
        "normal_texture" => NORMAL_TARGET,
        _ => return None,
    };
    Some(MaterialTexture::frame(target, SamplerState::point_clamp()))
}

/// The albedo stage's targets as the structure's lit passes read them back.
/// An opaque method compiles without `maybe_calc_albedo` (`sub_140C587A0`),
/// so `get_albedo_and_normal` (`entry_points.fx`) takes `albedo =
/// albedo_texture.Load(vpos)` and `bump_normal = normal_texture.Load(vpos) ×
/// 2 − 1`: the targets the albedo stage and the post-albedo decals wrote
/// (`hlsl_constant_persist.fx` declares both with `PIXEL_TEXTURE`, unprefixed).
/// A blended method's `else` branch names them too. Only these two: the
/// structure draws in stages that hold the depth and the scene copy as
/// attachments or not at all.
pub fn albedo_stage_texture(name: &str, kind: InterfaceTextureKind) -> Option<MaterialTexture> {
    let name = name.strip_prefix("GlobalTexture_").unwrap_or(name);
    if kind != InterfaceTextureKind::D2 || !matches!(name, "albedo_texture" | "normal_texture") {
        return None;
    }
    frame_texture_named(name)
}

/// One render-method pass a B-8 layer draws (water's `static_per_vertex`,
/// a decal's `default`): its block is the shader's own, written per draw
/// ([`MaterialPasses::draw_block`], forwarded by B-8's `LayerMaterial`)
/// from the draw's view and instance, as the structure's passes are.
pub struct Halo3LayerMethodMaterial {
    pass: PassRef,
    textures: Vec<MaterialTexture>,
    dynamic: Vec<usize>,
    /// The textures its image choices pick per draw, and the choices.
    framed: Vec<FramedBinding>,
    frames: Arc<[MethodFrame]>,
    params: HashMap<String, BlockValue>,
    /// The method's parameters that run on the clock (`Method::animations`).
    animations: Arc<[Gen3Animation]>,
    fog: Fog,
    sort_layer: SortLayer,
    state: Arc<Halo3LevelState>,
    stages: Vec<ShaderStage>,
}

impl Halo3LayerMethodMaterial {
    /// The pass's block for a draw of `instance` from `view` at `time` (the
    /// scene's view time).
    fn block(&self, instance: Option<&Instance>, view: &View, time: f32) -> Vec<u8> {
        let Some(interface) = self.pass.interface.as_deref() else { return Vec::new() };
        let globals = self.state.view();
        let values = MethodValues { params: &self.params, animations: &self.animations, time, fog: self.fog, bsp: None, state: &self.state };
        write_block(interface, |name| values.value(name, instance, view, &globals))
    }

    /// The stages its pass names.
    pub fn stages(&self) -> &[ShaderStage] {
        &self.stages
    }
}

impl MaterialPasses for Halo3LayerMethodMaterial {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        params_lod_biases(&self.params)
    }


    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == LAYER_METHOD).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == LAYER_METHOD { self.textures.clone() } else { Vec::new() }
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry != LAYER_METHOD {
            return Vec::new();
        }
        let mut textures = draw_cubemaps(&self.textures, &self.dynamic, &self.state, draw);
        draw_frames(&mut textures, &self.framed, &self.frames, draw.scene.constants.view.time);
        soft_fade_depth(self.pass.interface.as_deref(), draw, &mut textures);
        textures
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == LAYER_METHOD).then(|| self.block(draw.scene.instance_now(draw.instance).as_deref(), draw.view, draw.scene.constants.view.time))
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        // The block holds the instance's nodes and probe.
        entry != LAYER_METHOD
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|s| s.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        self.sort_layer
    }
}

/// B-8's `LayerMaterials` over the level's render methods, bitmaps and frame
/// targets. Materials are made at once (a layer builds its meshes around
/// them); their stages are kept for the frame's list ([`Self::stages`]).
pub struct Halo3LayerMaterials {
    source: TagSource,
    reader: TagReader,
    shaders: Halo3Shaders,
    names: blam_tags::text::TagNameIndex,
    state: Arc<Halo3LevelState>,
    made: HashMap<(String, String, Halo3Vertex), Option<Arc<Halo3LayerMethodMaterial>>>,
    /// Every stage the materials made name, once.
    pub stages: Vec<ShaderStage>,
    /// What could not be made, once each.
    pub failures: Vec<String>,
}

impl Halo3LayerMaterials {
    pub fn new(source: &TagSource, definitions_root: &Path, state: Arc<Halo3LevelState>) -> Self {
        let game = source.game().map_or("halo3", |g| g.as_str());
        Self {
            source: source.clone(),
            reader: TagReader::new(source),
            shaders: Halo3Shaders::new(source),
            names: blam_tags::text::TagNameIndex::load_game_folder(definitions_root, game).unwrap_or_default(),
            state,
            made: HashMap::new(),
            stages: Vec::new(),
            failures: Vec::new(),
        }
    }

    fn fail(&mut self, why: String) {
        if !self.failures.contains(&why) {
            self.failures.push(why);
        }
    }

    /// The render method `method` names, read.
    fn read(&mut self, method: &super::transparents::MethodRef<'_>) -> Result<(String, RenderMethod), String> {
        use super::transparents::MethodRef;
        match *method {
            MethodRef::Tag { group, path } => {
                let tag_group = self.names.group_tag_for(group).ok_or_else(|| format!("{path}: unknown group {group}"))?;
                let tag = self.reader.load(path, group, tag_group.to_be_bytes()).map_err(|e| format!("{path}: {e}"))?;
                let found = RenderMethod::from_tag(&tag).map_err(|e| format!("{path}: {e}"))?;
                Ok((path.to_owned(), found))
            }
            MethodRef::Decal { system, decal } => {
                let what = format!("{system}#{decal}");
                let tag = self.reader.load(system, "decal_system", *b"decs").map_err(|e| format!("{system}: {e}"))?;
                let decals = blam_sim::tag_files::tag_fields::elements(tag.root(), "decals");
                let element = decals.get(usize::from(decal)).ok_or_else(|| format!("{what}: no such decal"))?;
                // The layout names it `actual shader?`; the `?` is part of the name.
                let shader = element
                    .field("actual shader?")
                    .or_else(|| element.field("actual shader"))
                    .and_then(|f| f.as_struct())
                    .ok_or_else(|| format!("{what}: no embedded render method"))?;
                let found = RenderMethod::from_struct(&shader).map_err(|e| format!("{what}: {e}"))?;
                Ok((what, found))
            }
        }
    }

    fn make(&mut self, method: &super::transparents::MethodRef<'_>, vertex: Halo3Vertex, entry: &str) -> Result<Halo3LayerMethodMaterial, String> {
        let (what, method) = self.read(method)?;
        let resolved = resolve_method(&self.reader, &mut self.shaders, &what, &method)?;
        // The method's bitmaps share sampler slots by equal state (as
        // `materials::sampler_groups`), so a pass of many maps (Reach's
        // water: 17 textures) stays within a stage's 16 samplers.
        let groups = method_sampler_groups(&resolved.bitmaps);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let made = self.shaders.method_pass(&resolved.definition, &resolved.options, entry, vertex, &states)?;
        let interface = made.interface.clone().ok_or_else(|| format!("{what} {entry}: a pass without an interface"))?;
        let mut stages = Vec::new();
        let mut stage_of = |id: ShaderId, shaders: &Halo3Shaders| -> Result<ShaderId, String> {
            let kept = shaders.stage(id).ok_or_else(|| format!("{what} {entry}: a stage not kept"))?;
            let stage = ShaderStage {
                label: "halo3 layer pass",
                source: StageSource::Glsl { source: kept.source.clone(), fragment: kept.stage == Stage::Pixel },
                entry: "main".to_owned(),
            };
            let id = stage.id();
            stages.push(stage);
            Ok(id)
        };
        let vertex_id = stage_of(made.vertex, &self.shaders)?;
        let fragment_id = made.fragment.map(|id| stage_of(id, &self.shaders)).transpose()?;
        let textures = interface.textures.iter().map(|t| self.texture(&resolved, &t.name, t.kind)).collect();
        let dynamic = dynamic_positions(&interface, &resolved.dynamic);
        let framed = framed_bindings(&interface, &resolved, &self.source);
        Ok(Halo3LayerMethodMaterial {
            pass: PassRef { vertex: vertex_id, fragment: fragment_id, layout: made.layout, interface: Some(interface), state: made.state },
            textures,
            dynamic,
            framed,
            frames: resolved.frames,
            params: resolved.params,
            animations: resolved.animations,
            fog: resolved.fog,
            sort_layer: resolved.sort_layer,
            state: Arc::clone(&self.state),
            stages,
        })
    }

    fn texture(&self, method: &Method, name: &str, kind: InterfaceTextureKind) -> MaterialTexture {
        if let Some((path, image, sampler)) = method.bitmaps.get(name) {
            return BitmapSource { source: self.source.clone(), path: path.clone(), image: *image, kind }.texture(*sampler);
        }
        if let Some(frame) = frame_texture_named(name).filter(|_| kind == InterfaceTextureKind::D2) {
            return frame;
        }
        constant_texture(kind, [255; 4])
    }
}

impl super::transparents::LayerMaterials for Halo3LayerMaterials {
    fn method(&mut self, method: &super::transparents::MethodRef<'_>, vertex: Halo3Vertex, entry: &str) -> Option<(Arc<dyn MaterialPasses>, EntryName)> {
        use super::transparents::MethodRef;
        let key = match *method {
            MethodRef::Tag { group, path } => (format!("{group}:{path}").to_ascii_lowercase(), entry.to_owned(), vertex),
            MethodRef::Decal { system, decal } => (format!("decal:{system}#{decal}").to_ascii_lowercase(), entry.to_owned(), vertex),
        };
        if let Some(found) = self.made.get(&key) {
            return found.clone().map(|m| (m as Arc<dyn MaterialPasses>, LAYER_METHOD));
        }
        let made = match self.make(method, vertex, entry) {
            Ok(material) => {
                for stage in material.stages() {
                    if !self.stages.iter().any(|s| s.id() == stage.id()) {
                        self.stages.push(stage.clone());
                    }
                }
                Some(Arc::new(material))
            }
            Err(why) => {
                self.fail(why);
                None
            }
        };
        self.made.insert(key, made.clone());
        made.map(|m| (m as Arc<dyn MaterialPasses>, LAYER_METHOD))
    }

    fn bitmap(&mut self, path: &str, sampler: SamplerState) -> Option<MaterialTexture> {
        Some(BitmapSource { source: self.source.clone(), path: path.to_owned(), image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler))
    }

    fn frame_texture(&mut self, name: &str) -> Option<MaterialTexture> {
        frame_texture_named(name)
    }
}

/// `set_alpha_blend_mode_no_cache` per post-process blend mode (the GL
/// preview's `gen3_blend_state`).
pub fn blend_key(blend: Gen3Blend) -> BlendKey {
    use wgpu::{BlendComponent, BlendFactor as F, BlendOperation as Op, BlendState};
    let component = |src, dst, operation| BlendComponent { src_factor: src, dst_factor: dst, operation };
    let state = |c: (F, F), a: (F, F), operation| BlendState { color: component(c.0, c.1, operation), alpha: component(a.0, a.1, operation) };
    let add = Op::Add;
    let s = match blend {
        Gen3Blend::Opaque | Gen3Blend::MotionBlurStatic | Gen3Blend::MotionBlurInhibit => return BlendKey::NONE,
        Gen3Blend::Additive => state((F::One, F::One), (F::One, F::One), add),
        Gen3Blend::Multiply => state((F::Dst, F::Zero), (F::DstAlpha, F::Zero), add),
        Gen3Blend::AlphaBlend => state((F::SrcAlpha, F::OneMinusSrcAlpha), (F::SrcAlpha, F::OneMinusSrcAlpha), add),
        Gen3Blend::InvAlphaBlend => state((F::OneMinusSrcAlpha, F::SrcAlpha), (F::OneMinusSrcAlpha, F::SrcAlpha), add),
        Gen3Blend::DoubleMultiply => state((F::Dst, F::Src), (F::DstAlpha, F::SrcAlpha), add),
        Gen3Blend::PreMultiplied | Gen3Blend::MultiplyAdd => state((F::One, F::OneMinusSrcAlpha), (F::One, F::OneMinusSrcAlpha), add),
        Gen3Blend::Maximum => state((F::One, F::One), (F::One, F::One), Op::Max),
        Gen3Blend::AddSrcTimesDstAlpha => state((F::DstAlpha, F::One), (F::DstAlpha, F::One), add),
        Gen3Blend::AddSrcTimesSrcAlpha | Gen3Blend::AddSrcTimesSrcAlphaAccumAlpha => state((F::SrcAlpha, F::One), (F::SrcAlpha, F::One), add),
    };
    BlendKey::new(Some(s))
}

/// A render method's parameters as uniforms and textures, by the names the
/// translated stages give them (`UserParameter_<name>`,
/// `UserParameter_<name>_xform`, `UserParameterTexture_<name>`; the GL
/// preview's `bind_pass_values` / `bind_pass_textures`).
/// `game` decides how a stored filter mode samples ([`mcc_sampler_filter`](blam_sim::bitmaps::bitmap_images::mcc_sampler_filter)).
fn method_parameters(method: &RenderMethod, resolved: &ResolvedRenderMethod, game: Option<crate::core::game::GameId>) -> (HashMap<String, BlockValue>, MethodBitmaps, Vec<String>) {
    let mut values = HashMap::new();
    let mut bitmaps = HashMap::new();
    let mut dynamic = Vec::new();
    for parameter in &resolved.parameters {
        let name = &parameter.name;
        match &parameter.source {
            ParameterSource::Inline(ResolvedValue::Real(v)) => {
                values.insert(format!("UserParameter_{name}"), BlockValue::vec4([*v; 4]));
            }
            ParameterSource::Inline(ResolvedValue::Color(slot)) => {
                values.insert(format!("UserParameter_{name}"), BlockValue::vec4(*slot));
            }
            ParameterSource::Inline(ResolvedValue::Int(v)) => {
                values.insert(format!("UserParameter_{name}"), BlockValue::Int(*v));
            }
            ParameterSource::Inline(ResolvedValue::Bool(v)) => {
                values.insert(format!("UserParameter_{name}"), BlockValue::Int(i32::from(*v)));
            }
            ParameterSource::Inline(ResolvedValue::Bitmap(binding)) => {
                let (filter, anisotropy) = filter(blam_sim::bitmaps::bitmap_images::mcc_sampler_filter(game, binding.filter_mode));
                let sampler = SamplerState {
                    address: [address(binding.address_mode_x), address(binding.address_mode_y), wgpu::AddressMode::Repeat],
                    filter,
                    anisotropy,
                    border: matches!(binding.address_mode_x, BitmapAddressMode::BlackBorder).then_some([0.0, 0.0, 0.0, 0.0]),
                    lod: [None; 2],
                };
                bitmaps.insert(format!("UserParameterTexture_{name}"), (binding.bitmap_path.clone(), binding.bitmap_index, sampler));
                values.insert(format!("UserParameter_{name}_xform"), BlockValue::vec4(xform(method, name)));
            }
            ParameterSource::Extern(source) => {
                let source: &'static str = source.into();
                if source.starts_with("dynamic environment map") {
                    dynamic.push(format!("UserParameterTexture_{name}"));
                }
                if let Some(path) = extern_bitmap(source) {
                    bitmaps.insert(format!("UserParameterTexture_{name}"), (path.to_owned(), 0, SamplerState::wrap()));
                    values.insert(format!("UserParameter_{name}_xform"), BlockValue::vec4([1.0, 1.0, 0.0, 0.0]));
                } else if source == "debug tint" {
                    values.insert(format!("UserParameter_{name}"), BlockValue::vec4([1.0, 1.0, 1.0, 0.0]));
                }
            }
        }
    }
    (values, bitmaps, dynamic)
}

/// The positions among `interface`'s textures of the cube bindings named
/// in `dynamic`.
fn dynamic_positions(interface: &WgpuInterface, dynamic: &[String]) -> Vec<usize> {
    interface
        .textures
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == InterfaceTextureKind::Cube && dynamic.contains(&t.name))
        .map(|(i, _)| i)
        .collect()
}

/// A map's `_xform`: identity, then the shader's own animators at time 0
/// (`render_method_update_real_parameter`; the GL preview's `gen3_xform`).
fn xform(method: &RenderMethod, parameter: &str) -> [f32; 4] {
    let mut xform = [1.0, 1.0, 0.0, 0.0];
    let Some(found) = method.parameters.iter().find(|p| p.parameter_name == parameter) else {
        return xform;
    };
    for animated in &found.animated_parameters {
        let (Some(kind), Some(function)) = (animated.parameter_type, animated.function.as_ref()) else {
            continue;
        };
        let value = function.evaluate(0.0, 0.0);
        match kind.get() {
            RenderMethodAnimatedParameterType::ScaleUniform => xform[..2].fill(value),
            RenderMethodAnimatedParameterType::ScaleX => xform[0] = value,
            RenderMethodAnimatedParameterType::ScaleY => xform[1] = value,
            RenderMethodAnimatedParameterType::TranslationX => xform[2] = value,
            RenderMethodAnimatedParameterType::TranslationY => xform[3] = value,
            _ => {}
        }
    }
    xform
}

// ---------------------------------------------------------------------------
// The level's camera fx, atmosphere and selections

/// Where a level's tags are read from.
#[derive(Debug, Clone)]
pub struct LevelSource {
    pub tags_root: PathBuf,
    pub game: blam_tags::game::GameId,
    pub definitions_root: PathBuf,
    /// The editing kit's root folder as the kit names it (where Halo CE's
    /// Game Shaders find `shaders\fx`, Halo 2 its DXBC library). `None`:
    /// the tags folder's parent, as a kit is laid out by default.
    pub kit_root: Option<PathBuf>,
}

impl LevelSource {
    pub fn tag_source(&self) -> TagSource {
        TagSource::LooseFolder { root: self.tags_root.clone(), game: Some(self.game), definitions_root: self.definitions_root.clone() }
    }

    /// A reader of the level's tags that knows the kit's root
    /// ([`TagReader::kit_root`](crate::app::model_preview::load::TagReader::kit_root)).
    pub(in crate::app::model_preview) fn reader(&self) -> crate::app::model_preview::load::TagReader {
        crate::app::model_preview::load::TagReader::new(&self.tag_source()).with_kit_root(self.kit_root.clone())
    }

    /// The kit's root folder: the one it names, else the tags folder's parent.
    pub fn kit_root(&self) -> Option<PathBuf> {
        self.kit_root.clone().or_else(|| self.tags_root.parent().map(std::path::Path::to_path_buf))
    }
}

/// The level state of `level`: probes and lightmaps from its BSPs; the
/// atmosphere, camera fx and per-cluster selections from E-H's assembly
/// (each tag through tool's postprocess, the palettes of the layer that owns
/// the cluster data); the skies' light read through `source`. What does not
/// read leaves a warning and its engine fallback.
pub fn halo3_level_state(level: &Level, assembly: &Halo3LevelAssembly, source: &LevelSource, warnings: &mut Vec<String>) -> Halo3LevelState {
    let mut state = Halo3LevelState::default();
    for bsp in &level.bsps {
        let Some(lightmap) = &bsp.lightmap else { continue };
        if let Some(per_pixel) = blam_sim::render::lighting_interface::per_pixel_lightmap(lightmap) {
            state.lightmaps.push((bsp.index, per_pixel));
        }
        state.probe_bases.push((bsp.index, state.probes.len() as u32));
        state.probes.extend(blam_sim::render::lighting_interface::lightmap_probes(lightmap));
    }
    for bsp in &assembly.bsps {
        state.clusters.push((bsp.index, ClusterSelections { atmosphere: bsp.atmosphere_settings.clone(), camera_fx: bsp.camera_fx.clone() }));
    }
    state.atmosphere = assembly.atmosphere.as_ref().map(|a| LevelAtmosphere::from_tag(&a.parameters));
    let layers: Vec<CameraFxLayer> = assembly.camera_fx.tags.iter().map(|t| CameraFxLayer::from_tag(&t.settings)).collect();
    let layer = |i: Option<usize>| i.and_then(|i| layers.get(i)).copied();
    state.camera_fx.scenario = layer(assembly.camera_fx.scenario);
    state.camera_fx.default = layer(assembly.camera_fx.default);
    state.camera_fx.palette = assembly
        .camera_fx
        .palette
        .iter()
        .map(|entry| {
            let bits = u32::from(entry.force_exposure)
                | u32::from(entry.force_auto_exposure) << 1
                | u32::from(entry.override_exposure_bounds) << 2
                | u32::from(entry.bloom_override_applies(assembly.game)) << 3;
            let overrides = PaletteOverride::from_bits(bits, entry.forced_exposure, entry.exposure_bounds, entry.inherent_bloom, entry.bloom_intensity);
            (overrides, layer(entry.settings))
        })
        .collect();
    let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
    // `game_is_multiplayer() && atmosphere_palette.count <= 1` (Ares
    // `atmosphere.cpp:540`): the preview plays a scenario as its `type`.
    let multiplayer = match provider.read_tag("scenario", &level.scenario.path) {
        Ok(tag) => tag.root().read_enum_name("type").is_some_and(|t| t.eq_ignore_ascii_case("multiplayer")),
        Err(error) => {
            warnings.push(format!("{}: the scenario's type: {error:?}", level.scenario.path));
            false
        }
    };
    state.single_cluster_atmosphere = multiplayer && assembly.atmosphere_palette.len() <= 1;
    state.skies = sky_lights(level, &provider, warnings);
    if let Some(atmosphere) = &state.atmosphere {
        // A custom setting's sun is the camera BSP's sky's; the first BSP's
        // stands in (the custom sets are made once).
        let sun = camera_bsp_sun(level, &state.skies, level.bsps.first().map(|b| b.index));
        state.custom_fog = (0..atmosphere.settings.len() as i32).map(|i| atmosphere::custom_constants(atmosphere, i, sun)).collect();
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the ODST kit: `hub_panels` (h100, sc100-sc150, l300; the
    /// `env_map_per_pixel` template `_0_2_0_1_7_1_0_0_0_0`) gives its
    /// `environment_map`, a cube sampler, the 2D `d_metal_hub_detail`.
    /// MCC binds that 2D view unchanged, which reads zero: the binding is a
    /// 1 × 1 cube of zeros in all six faces, reported, not white (an
    /// environment map of white made the panels glow). The control: the
    /// same image bound as 2D (its `detail_map`) is the stored image.
    #[test]
    fn odst_hub_panels_2d_environment_map_reads_zero() {
        use crate::app::model_preview::harness::kit::kit_source;
        let Some(source) = kit_source(crate::core::game::GameId::Halo3Odst) else {
            eprintln!("odst_hub_panels_2d_environment_map_reads_zero: kit skipped (no ODST kit)");
            return;
        };
        let path = "levels\\atlas\\shared\\default\\bitmaps\\d_metal_hub_detail";
        let bound = |kind| BitmapSource { source: source.clone(), path: path.to_owned(), image: 0, kind }.load().expect("the detail map loads");
        let OwnedTexture::Raw { kind, width, height, bytes, .. } = bound(InterfaceTextureKind::Cube) else { panic!("bound as a cube: the zero stand-in") };
        assert_eq!((kind, width, height), (TextureKind::Cube, 1, 1));
        assert_eq!(bytes, vec![0u8; 24], "six faces of zero");
        assert!(kind_mismatches().iter().any(|(p, stored, b)| p == path && stored == "D2" && b == "Cube"), "the mismatch is reported");
        let OwnedTexture::Bitmap { kind, width, height, .. } = bound(InterfaceTextureKind::D2) else { panic!("the control: bound as 2D it is the stored image") };
        assert_eq!(kind, TextureKind::D2);
        assert!(width > 1 && height > 1, "the control: {width}x{height}");
    }

    /// With the Halo 3 kit: lockout's `metal_pipes` binds the level's
    /// cubemaps (`lockout_lockout_cubemaps`, a 128² DXT5 cube) as
    /// `flat_environment_map`, a 2D sampler (`env_map_from_flat_texture`).
    /// It goes up as face 0 with its mip chain: a 2D image whose bytes are
    /// the stored cube's slot 0 at each level, not the white stand-in. The
    /// control: bound as a cube it stays a cube of all six faces, and as a
    /// 3D texture it is the reported zero stand-in.
    #[test]
    fn lockout_cubemap_bound_as_2d_reads_face_0() {
        use crate::app::model_preview::harness::kit::kit_source;
        let Some(source) = kit_source(crate::core::game::GameId::Halo3) else {
            eprintln!("lockout_cubemap_bound_as_2d_reads_face_0: kit skipped (no Halo 3 kit)");
            return;
        };
        let path = "levels\\dlc\\lockout\\lockout_lockout_cubemaps";
        let bound = |kind| BitmapSource { source: source.clone(), path: path.to_owned(), image: 0, kind }.load().expect("the cubemap loads");
        let OwnedTexture::Bitmap { kind, width, height, mips, bytes: face, order, format, .. } = bound(InterfaceTextureKind::D2) else { panic!("bound as 2D: a stand-in") };
        assert_eq!((kind, width, height, order), (TextureKind::D2, 128, 128, SubresourceOrder::ChainMajor));
        let OwnedTexture::Bitmap { kind: cube_kind, bytes: cube, order: cube_order, .. } = bound(InterfaceTextureKind::Cube) else { panic!("bound as a cube: a stand-in") };
        assert_eq!(cube_kind, TextureKind::Cube);
        let mut expected = Vec::new();
        for level in 0..mips {
            let at = blam_tags::bitmap::subresource_offset(format, 128, 128, mips, 6, cube_order, 0, level) as usize;
            let size = format.level_bytes(blam_tags::bitmap::format::mip_extent(128, level), blam_tags::bitmap::format::mip_extent(128, level)) as usize;
            expected.extend_from_slice(&cube[at..at + size]);
        }
        assert_eq!(face, expected, "face 0's chain");
        assert!(cube.len() >= 6 * face.len(), "the control: the cube keeps its six faces");
        assert!(matches!(bound(InterfaceTextureKind::D3), OwnedTexture::Raw { width: 1, height: 1, .. }), "the control: a 3D binding is the zero stand-in");
        assert!(kind_mismatches().iter().any(|(p, _, b)| p == path && b == "D3"), "the control's mismatch is reported");
    }

    /// The lit passes read the view's simple lights through the per-view
    /// globals (`simple_lights.fx`'s `simple_light_count` and
    /// `simple_lights`), kept across `update_view`, which replaces the rest.
    /// Control: with none set they read none.
    #[test]
    fn the_view_globals_carry_the_simple_lights() {
        use blam_sim::render::render_lights::SimpleLightRows;
        let view = blam_sim::camera::flying_camera::FlyingCamera::default().view([64, 64]);
        let state = Halo3LevelState::default();
        assert_eq!(halo3_global("simple_light_count", &view, &state.view()), Some(BlockValue::Int(0)), "control: none set");
        let mut rows = SimpleLightRows { count: 1, ..SimpleLightRows::default() };
        rows.rows[0] = [1.0, 2.0, 3.0, 0.5];
        state.set_simple_lights(rows);
        let globals = state.view();
        assert_eq!(halo3_global("simple_light_count", &view, &globals), Some(BlockValue::Int(1)));
        let Some(BlockValue::Floats(read)) = halo3_global("simple_lights", &view, &globals) else { panic!("the rows") };
        assert_eq!((read.len(), read[0]), (40, [1.0, 2.0, 3.0, 0.5]));
        // The decorators' vertex lights take the same list, the count as
        // `submit_simple_light_draw_list_to_vertex_shader` writes it.
        assert_eq!(halo3_global("v_simple_light_count", &view, &globals), Some(BlockValue::vec4([1.0, 0.0, 5.0, 0.0])));
        let Some(BlockValue::Floats(decorator)) = halo3_global("v_simple_lights", &view, &globals) else { panic!("the decorators' rows") };
        assert_eq!(decorator[0], [1.0, 2.0, 3.0, 0.5]);
        state.set_simple_lights(SimpleLightRows::default());
        assert_eq!(halo3_global("v_simple_light_count", &view, &state.view()), Some(BlockValue::vec4([0.0, 0.0, 5.0, 0.0])), "control: none");
    }
    use blam_shade::interface::UniformBlock;

    /// Structure and instanced geometry cull their back faces in the albedo
    /// and static-lighting passes (`c_structure_renderer`'s `_cull_mode_cw`;
    /// they drew both, and cyberdyne's back-to-back modular pieces fought
    /// black), with depth written then read as before; a blended part culls
    /// them too (`c_transparency_renderer::render`, MCC `0x1802A92EC`).
    #[test]
    fn structure_passes_and_transparents_cull_back_faces() {
        let albedo = structure_pass_state("albedo", None);
        assert_eq!((albedo.cull, albedo.depth_write), (CullKey::BACK, true));
        let lit = structure_pass_state("static_per_pixel", None);
        assert_eq!((lit.cull, lit.depth_write), (CullKey::BACK, false));
        let blend = blend_key(Gen3Blend::AlphaBlend);
        let blended = structure_pass_state("static_per_pixel", Some(blend));
        assert_eq!((blended.cull, blended.depth_write, blended.blend[0]), (CullKey::BACK, false, blend));
    }

    /// Halo 3's foliage draws from behind with back faces culled: the game
    /// culls every opaque structure and instance part (`render_mesh_part`
    /// sets no cull of its own, halo3.dll), so its leaf cards carry their
    /// back faces as triangles of their own. Riverworld's tree leaf cards
    /// (`riverworld_tree_leafa/b/c`, `rmfl`) are wound both ways: every
    /// triangle has a twin on the same corners wound the other way (the bark,
    /// a closed trunk, has none). Control: cyberdyne's
    /// `modpiece_nobraces_01` brace (instance 19) is one-sided, and its
    /// back face lay on instance 4's front face and fought it.
    #[test]
    fn foliage_is_wound_both_ways_and_the_brace_is_not() {
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::level::scene_build::{InstanceOrigin, LevelScene, mesh_vertex_position};
        use blam_render::render::render_instance::DrawableTags;
        use blam_render::render::render_mesh::PartKind;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let load = |name: &str| {
            load_level(LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game: GameId::Halo3,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: format!("levels\\multi\\{name}\\{name}"),
                document: None,
                selection: None,
            })
            .expect("the level loads")
        };
        // Per material path: (triangles, triangles with a reversed twin).
        fn survey(loaded: &LevelScene, level: &blam_sim::scenario::scenario_zone_state::Level, only: Option<u16>) -> HashMap<String, (usize, usize)> {
            let scene = &loaded.scene;
            let halo3 = loaded.halo3.as_ref().expect("a Halo 3 level");
            let mut out: HashMap<String, (usize, usize)> = HashMap::new();
            for (i, instance) in scene.instances.iter().enumerate() {
                if !instance.tags.intersects(DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE)) {
                    continue;
                }
                if let Some(index) = only
                    && !matches!(loaded.origins.get(i), Some(InstanceOrigin::Instance { index: at, .. }) if *at == index) {
                        continue;
                    }
                let desc = &scene.meshes[instance.mesh.0 as usize].desc;
                let key = |v: usize| mesh_vertex_position(desc, v).map(|c| (c * 1000.0).round() as i32);
                let mut wound: std::collections::HashSet<[[i32; 3]; 3]> = std::collections::HashSet::new();
                for tri in desc.indices.as_chunks::<3>().0 {
                    wound.insert([key(tri[0] as usize), key(tri[1] as usize), key(tri[2] as usize)]);
                }
                for part in desc.parts.iter().filter(|p| p.kind == PartKind::Opaque) {
                    let Some(path) = halo3.material_origin.get(part.material.0 as usize).and_then(|&(bsp, local)| {
                        level.bsps.iter().find(|b| b.index == bsp).and_then(|b| b.structure.materials.get(usize::from(local))).map(|m| m.path.to_ascii_lowercase())
                    }) else {
                        continue;
                    };
                    let start = part.index_start as usize;
                    let end = (start + part.index_count as usize).min(desc.indices.len());
                    let entry = out.entry(path).or_default();
                    for tri in desc.indices[start..end].as_chunks::<3>().0 {
                        let [a, b, c] = [key(tri[0] as usize), key(tri[1] as usize), key(tri[2] as usize)];
                        entry.0 += 1;
                        if [[a, c, b], [c, b, a], [b, a, c]].iter().any(|t| wound.contains(t)) {
                            entry.1 += 1;
                        }
                    }
                }
            }
            out
        }
        let riverworld = load("riverworld");
        let foliage = survey(&riverworld.scene, &riverworld.level, None);
        let leafy: Vec<_> = foliage.iter().filter(|(path, _)| path.contains("leaf")).collect();
        for (path, (all, twinned)) in &leafy {
            println!("riverworld {path}: {twinned} of {all} triangles have a reversed twin");
        }
        assert!(!leafy.is_empty(), "riverworld's structure names its tree leaf materials");
        for (path, (all, twinned)) in &leafy {
            assert!(*twinned * 10 >= *all * 9, "{path}: {twinned} of {all} triangles wound both ways");
        }
        let cyberdyne = load("cyberdyne");
        let brace = survey(&cyberdyne.scene, &cyberdyne.level, Some(19));
        let (all, twinned) = brace.get("levels\\multi\\cyberdyne\\shaders\\cyberdyne_modular_piece_brace").copied().expect("instance 19's brace");
        assert_eq!(cyberdyne.level.bsps.len(), 1, "cyberdyne is one BSP: instance 19 is BSP 0's");
        println!("cyberdyne instance 19 brace: {twinned} of {all} triangles have a reversed twin");
        assert!(all > 0 && twinned == 0, "the brace is one-sided: {twinned} of {all}");
    }

    /// A level method's parameter that runs on the clock takes the draw's
    /// time over its baked value (the live view's water and scrolling maps:
    /// they held their time-0 value); a name no animation writes is left to
    /// the baked value (control), and one with no baked value starts at
    /// zero as the object view's does.
    #[test]
    fn a_methods_clocked_parameter_follows_the_draws_time() {
        use blam_sim::render::parameter_animation_gen3::Gen3Clock;
        // Identity mapped through [0, 1]: the output is the input.
        let mut bytes = [0u8; 32];
        bytes[8..12].copy_from_slice(&1.0f32.to_le_bytes());
        let scroll = Gen3Animation {
            uniform: "UserParameter_base_map_xform".to_owned(),
            writes: Gen3Animated::Third,
            function: blam_tags::TagFunction::parse(&bytes).expect("a 32-byte identity"),
            input: String::new(),
            range: String::new(),
            period: 4.0,
            clock: Gen3Clock::IndexShift,
        };
        assert!(scroll.moves(), "no input names: it runs on the clock");
        let animations = [scroll];
        let base = BlockValue::vec4([2.0, 3.0, 0.0, 0.5]);
        let at = |base: Option<&BlockValue>, t: f32| -> [f32; 4] {
            let Some(BlockValue::Floats(rows)) = animated(base, &animations, "UserParameter_base_map_xform", t) else { panic!("an animated value") };
            rows[0]
        };
        let early = at(Some(&base), 1.0);
        let late = at(Some(&base), 2.0);
        assert!((early[2] - 0.25).abs() < 1e-6 && (late[2] - 0.5).abs() < 1e-6, "{early:?} {late:?}");
        assert_eq!([early[0], early[1], early[3]], [2.0, 3.0, 0.5], "only the translation it writes moves");
        assert_eq!([late[0], late[1], late[3]], [2.0, 3.0, 0.5]);
        assert!(animated(Some(&base), &animations, "UserParameter_other_map_xform", 1.0).is_none(), "nothing writes it");
        let unbaked = at(None, 1.0);
        assert_eq!([unbaked[0], unbaked[1], unbaked[3]], [0.0, 0.0, 0.0]);
    }

    /// A level method's image choice binds the image its frame animation
    /// picks at the draw's time (`render_method_submit_volatile_per_node`):
    /// identity over [0, 4] on a 4 s period among 4 images is image ⌊t⌋ mod 4,
    /// each image its own texture key. Controls: the texture no choice binds
    /// stays as built, a choice the material does not have changes nothing,
    /// and a choice reading an object function does not run on the clock (the
    /// level keeps the tag's image for it).
    #[test]
    fn a_methods_image_choice_follows_the_draws_time() {
        use blam_sim::render::parameter_animation_gen3::Gen3Clock;
        let mut bytes = [0u8; 32];
        bytes[8..12].copy_from_slice(&4.0f32.to_le_bytes());
        let choice = |input: &str| Gen3Animation {
            uniform: "UserParameterTexture_base_map".to_owned(),
            writes: Gen3Animated::Frame,
            function: blam_tags::TagFunction::parse(&bytes).expect("a 32-byte identity"),
            input: input.to_owned(),
            range: String::new(),
            period: 4.0,
            clock: Gen3Clock::IndexShift,
        };
        assert!(choice("").moves(), "no input names: it runs on the clock");
        assert!(!choice("variant").moves(), "an object function: not the clock's");
        let frames = [MethodFrame { animation: choice(""), count: 4 }];
        let images: Vec<MaterialTexture> = (0..4u8).map(|i| constant_texture(InterfaceTextureKind::D2, [i, 0, 0, 255])).collect();
        let still = constant_texture(InterfaceTextureKind::D2, [9, 9, 9, 255]);
        let framed = [FramedBinding { position: 1, frame: 0, images: images.clone() }];
        let at = |t: f32| -> Vec<MaterialTexture> {
            let mut textures = vec![still.clone(), images[0].clone()];
            draw_frames(&mut textures, &framed, &frames, t);
            textures
        };
        for (t, want) in [(0.0, 0), (1.0, 1), (2.5, 2), (3.0, 3), (5.0, 1)] {
            let drawn = at(t);
            assert_eq!(drawn[1].key, images[want].key, "t = {t}");
            assert_eq!(drawn[0].key, still.key, "the unchosen texture stays (t = {t})");
        }
        assert_ne!(at(1.0)[1].key, at(2.0)[1].key, "a key per image");
        let mut textures = vec![still.clone(), images[0].clone()];
        draw_frames(&mut textures, &[FramedBinding { position: 1, frame: 3, images: images.clone() }], &frames, 1.0);
        assert_eq!(textures[1].key, at(0.0)[1].key, "a choice it does not have");
    }

    fn member(name: &str, ty: ValueType, offset: u32, stride: u32, count: u32) -> UniformMember {
        UniformMember { name: name.to_owned(), ty, offset, stride, count }
    }

    fn floats(bytes: &[u8], at: usize, n: usize) -> Vec<f32> {
        (0..n).map(|k| f32::from_le_bytes(bytes[at + 4 * k..at + 4 * k + 4].try_into().unwrap())).collect()
    }

    /// The block writer puts each value where std140 does: vectors,
    /// widened scalar arrays (stride 16), matrices by column, bools as
    /// integers, and leaves what the lookup does not know zero.
    #[test]
    fn blocks_are_written_by_name_in_std140() {
        let interface = WgpuInterface {
            block: Some(UniformBlock {
                size: 192,
                members: vec![
                    member("View_Projection", ValueType::Mat4, 0, 0, 1),
                    member("g_exposure", ValueType::Vec4, 64, 0, 1),
                    member("scales", ValueType::Float, 80, 16, 3),
                    member("v_always_true", ValueType::UInt, 128, 0, 1),
                    member("unknown", ValueType::Vec4, 144, 0, 1),
                    member("count", ValueType::Float, 160, 0, 1),
                ],
            }),
            ..Default::default()
        };
        let m: Mat4 = std::array::from_fn(|c| std::array::from_fn(|r| (c * 4 + r) as f32));
        let bytes = write_block(&interface, |name| match name {
            "View_Projection" => Some(BlockValue::mat4(&m)),
            "g_exposure" => Some(BlockValue::vec4([1.0, 2.0, 3.0, 4.0])),
            "scales" => Some(BlockValue::Floats(vec![[5.0; 4], [6.0; 4], [7.0; 4]])),
            "v_always_true" => Some(BlockValue::Int(1)),
            "count" => Some(BlockValue::Int(3)),
            _ => None,
        });
        assert_eq!(bytes.len(), 192);
        assert_eq!(floats(&bytes, 0, 4), [0.0, 1.0, 2.0, 3.0], "column 0");
        assert_eq!(floats(&bytes, 48, 4), [12.0, 13.0, 14.0, 15.0], "column 3");
        assert_eq!(floats(&bytes, 64, 4), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(floats(&bytes, 80, 1), [5.0]);
        assert_eq!(floats(&bytes, 96, 1), [6.0], "a widened array strides 16");
        assert_eq!(floats(&bytes, 84, 1), [0.0], "only the first component of a scalar element");
        assert_eq!(u32::from_le_bytes(bytes[128..132].try_into().unwrap()), 1);
        assert_eq!(floats(&bytes, 144, 4), [0.0; 4]);
        assert_eq!(floats(&bytes, 160, 1), [3.0], "an integer into a float member converts");
    }

    /// Node 0 is the instance's matrix as rows: a point through the rows is
    /// the transform's point.
    #[test]
    fn node_rows_transform_like_the_instance() {
        let t = blam_sim::math::bounds::scale_translation(2.0, [10.0, 20.0, 30.0]);
        let rows = node_rows(&t);
        let p = [1.0f32, 2.0, 3.0, 1.0];
        let moved: Vec<f32> = rows.iter().map(|r| r.iter().zip(p).map(|(a, b)| a * b).sum()).collect();
        assert_eq!(moved, blam_sim::math::bounds::transform_point(&t, [1.0, 2.0, 3.0]).to_vec());
    }

    /// The pass's view-projection is the camera's with clip y turned over
    /// (as B-2's plain vertex stage turns it), and no GL fix-up under direct
    /// depth; in the GL form z becomes `(z + w)/2`.
    #[test]
    fn the_view_projection_turns_y_and_fixes_z_only_for_gl() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::render::render_view::mat_vec;
        let camera = FlyingCamera { position: blam_tags::math::RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }, yaw: 0.4, pitch: -0.2, fov_y: 1.0, speed: 1.0 };
        let view = camera.view([320, 200]);
        assert_eq!(view.depth, DepthConvention::Direct);
        let p = [20.0, 9.0, -1.0, 1.0];
        let plain = mat_vec(&view.view_projection(), p);
        let ours = mat_vec(&halo3_view_projection(&view), p);
        assert_eq!([ours[0], ours[2], ours[3]], [plain[0], plain[2], plain[3]]);
        assert_eq!(ours[1], -plain[1]);
        let gl = View { depth: DepthConvention::GlFixup, ..view };
        let fixed = mat_vec(&halo3_view_projection(&gl), p);
        assert!((fixed[2] - (plain[2] + plain[3]) * 0.5).abs() < 1e-4);
    }

    #[test]
    fn globals_answer_by_name() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera { position: blam_tags::math::RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 }.view([640, 480]);
        let g = Halo3ViewGlobals::default();
        assert_eq!(halo3_global("Camera_Position", &view, &g), Some(BlockValue::vec4([1.0, 2.0, 3.0, 0.0])));
        // Yaw 0 looks down +x; left is +y.
        let Some(BlockValue::Floats(left)) = halo3_global("Camera_Left", &view, &g) else { panic!() };
        assert!((left[0][1] - 1.0).abs() < 1e-5, "{left:?}");
        assert_eq!(halo3_global("g_exposure", &view, &g), Some(BlockValue::vec4(CameraFxValues::default().g_exposure())));
        assert_eq!(halo3_global("v_atmosphere_constant_1", &view, &g), Some(BlockValue::vec4([-1.0; 4])), "disabled by default");
        assert_eq!(halo3_global("v_atmosphere_constant_extra", &view, &g), Some(BlockValue::vec4([0.0; 4])));
        assert_eq!(halo3_global("actually_calc_albedo", &view, &g), Some(BlockValue::Int(1)));
        assert_eq!(halo3_global("no_such_uniform", &view, &g), None);
    }

    /// F17 R-MAT: a state Reach's layers borrow (runtime decals, water,
    /// underwater fog) answers `g_exposure` by Reach's rule (`2^S / 8`), and
    /// keeps it through a view update; Halo 3's own state does not (control).
    #[test]
    fn reachs_layer_state_answers_reachs_exposure() {
        use blam_sim::render::render_exposure::stops_alt_exposure;
        use blam_sim::render::render_exposure::stops_exposure;
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera { position: blam_tags::math::RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 }.view([640, 480]);
        let state = Halo3LevelState::default();
        let halo3 = halo3_global("g_exposure", &view, &state.view());
        state.set_reach_exposure();
        let stops = state.view().camera_fx.stops();
        assert_eq!(halo3_global("g_exposure", &view, &state.view()), Some(BlockValue::vec4(stops_exposure(stops))));
        assert_eq!(halo3_global("g_alt_exposure", &view, &state.view()), Some(BlockValue::vec4(stops_alt_exposure(stops))));
        assert_ne!(halo3, Some(BlockValue::vec4(stops_exposure(stops))), "Halo 3's rule differs");
        state.set_camera_fx(CameraFxValues::default());
        assert!(state.view().reach_exposure, "the rule outlives a camera-fx update");
    }

    /// F10-SKYATM: a render method's fog (`render_method_submit_volatile_per_shader`):
    /// the view's constants, none for `don't fog me`, its custom setting
    /// alone for `use custom setting` (none past the block); the debug
    /// switch unfogs them all. The view's set and the custom set differ, so
    /// each branch is seen.
    #[test]
    fn fog_constants_follow_the_method_flags() {
        let setting = |rayleigh: f32| atmosphere::AtmosphereValues {
            enabled: true,
            override_sun: true,
            pitch: 45.0,
            intensity: 5.0,
            color: [1.0; 3],
            rayleigh_height: 150.0,
            mie_height: 5.0,
            max_fog_thickness: 65536.0,
            beta_m: [rayleigh; 3],
            beta_p: [0.002; 3],
            beta_m_theta: [rayleigh * 0.06; 3],
            beta_p_theta: [0.0005; 3],
            ..Default::default()
        };
        let level = LevelAtmosphere { search_radius: 25.0, falloff_start: 5.0, falloff_power: 2.0, settings: vec![setting(0.0007), setting(0.0015)], ..Default::default() };
        let state = Halo3LevelState {
            custom_fog: (0..2).map(|i| atmosphere::custom_constants(&level, i, None)).collect(),
            atmosphere: Some(level.clone()),
            ..Default::default()
        };
        let globals = Halo3ViewGlobals { atmosphere: atmosphere::view_constants(&level, Some(0), None), ..Halo3ViewGlobals::default() };
        assert_eq!(state.fog_constants(Fog::View, &globals), globals.atmosphere);
        assert_eq!(state.fog_constants(Fog::Off, &globals), atmosphere::DISABLED);
        assert_eq!(state.fog_constants(Fog::Custom(1), &globals), state.custom_fog[1]);
        assert_ne!(state.custom_fog[1], globals.atmosphere, "the custom setting is not the view's");
        assert_eq!(state.fog_constants(Fog::Custom(2), &globals), atmosphere::DISABLED, "past the block");
        assert_eq!(state.fog_constants(Fog::Custom(-1), &globals), atmosphere::DISABLED);
        state.set_fog_disabled(true);
        for fog in [Fog::View, Fog::Custom(1)] {
            assert_eq!(state.fog_constants(fog, &globals), atmosphere::DISABLED, "{fog:?} under the switch");
        }
        state.set_fog_disabled(false);
        assert_eq!(state.fog_constants(Fog::Custom(1), &globals), state.custom_fog[1]);
    }

    /// The vertex layouts sit at the emitter's fixed locations, and records
    /// are as long as their layout's stride.
    #[test]
    fn layouts_follow_the_semantic_table() {
        for (location, semantic) in [
            (POSITION, "POSITION0"),
            (NORMAL, "NORMAL0"),
            (TEXCOORD0, "TEXCOORD0"),
            (TANGENT, "TANGENT0"),
            (BINORMAL, "BINORMAL0"),
            (TEXCOORD1, "TEXCOORD1"),
            (TEXCOORD3, "TEXCOORD3"),
            (TEXCOORD3 + 4, "TEXCOORD7"),
        ] {
            assert_eq!(blam_shade::hlsl::wgpu_layout::attribute_location(semantic), Some(location), "{semantic}");
        }
        let base = base_layout();
        assert_eq!(base.attributes.iter().map(|a| a.format.size()).sum::<u32>(), base.stride);
        let pv = per_vertex_layout();
        assert_eq!(pv.attributes.iter().map(|a| a.format.size()).sum::<u32>(), pv.stride);
        assert_ne!(base.id(), pv.id());
        // B-2's plain shader reads position, normal and a texcoord at 0, 1, 2.
        let plain = VertexLayout::plain();
        for a in &plain.attributes {
            assert!(base.attributes.iter().any(|b| b.location == a.location && b.format == a.format));
        }
        let mesh = crate::app::model_preview::next::level::scene_build::test_triangle(
            blam_sim::geometry::geometry_definitions::MeshOwner::Cluster(0),
            0,
            0.0,
            blam_tags::render_model::GeometryPartType::OpaqueNonShadowing,
        );
        assert_eq!(vertex_records(&mesh, None, None).len(), 3 * BASE_STRIDE);
        let block = PerVertexBlock { halves: vec![0; 45], stride: 15, ..Default::default() };
        assert_eq!(vertex_records(&mesh, None, Some((&block, 0))).len(), 3 * PER_VERTEX_STRIDE);
        // A per-pixel instance's own texcoords replace the mesh's.
        let uvs = [RealPoint2d { x: 0.5, y: 0.25 }; 3];
        let records = vertex_records(&mesh, Some(&uvs), None);
        assert_eq!(floats(&records, 56, 2), [0.5, 0.25]);
    }

    #[test]
    fn layers_are_moved_past_the_scene() {
        use blam_render::render::render::tests::cube;
        use blam_render::render::render::tests::material;
        use blam_render::render::render::tests::place;
        let mut scene = Halo3Scene::default();
        scene.scene.meshes.push(cube(MaterialId(0), blam_render::render::render_mesh::PartKind::Opaque, 1.0));
        scene.scene.materials.push(material([1.0; 4]));
        scene.scene.instances.push(place(0, blam_sim::math::bounds::IDENTITY_TRANSFORM, 0));
        let layer = Halo3Layer {
            name: "test",
            meshes: vec![cube(MaterialId(0), blam_render::render::render_mesh::PartKind::Opaque, 2.0)],
            materials: vec![material([0.0, 1.0, 0.0, 1.0])],
            instances: vec![place(0, blam_sim::math::bounds::IDENTITY_TRANSFORM, 9)],
            stages: vec![(Halo3Slot::Water, draw_stage("water", vec![TargetRef::Hdr], PassFilter::All, EntryName("water"), DrawOrder::StateSorted))],
            ..Default::default()
        };
        scene.add_layer(layer);
        assert_eq!(scene.scene.instances[1].mesh.0, 1, "the layer's mesh 0 is the scene's 1");
        assert_eq!(scene.scene.meshes[1].desc.parts[0].material, MaterialId(1));
        let frame = halo3_frame(&CameraFxValues::default().post_chain(), &scene.stages, &scene.shaders);
        let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
        let water = names.iter().position(|n| *n == "water").unwrap();
        let lit = names.iter().position(|n| *n == "halo3 static lighting").unwrap();
        let transparents = names.iter().position(|n| *n == "halo3 transparents").unwrap();
        assert!(lit < water && water < transparents, "{names:?}");
        assert_eq!(frame.stages.last().unwrap().targets.color, vec![TargetRef::Ldr], "the composite writes LDR");
        // The post chain's thirteen (the threshold, the bloom's ten, the
        // exposure surface's meter and the composite) and the albedo copy.
        assert_eq!(frame.shaders.len(), 14);
        // `copy_albedo_pc`: the albedo copy into the lit target opens the
        // static lighting, after the albedo stage and every layer of it
        // (the decorators); the control, the layer's water, comes after.
        let copy = names.iter().position(|n| *n == ALBEDO_COPY).unwrap_or_else(|| panic!("{names:?}"));
        let albedo = names.iter().position(|n| *n == "halo3 albedo").unwrap();
        assert!(albedo < copy && copy + 1 == lit && copy < water, "{names:?}");
        // `render_albedo_decals`: the objects' decals right after the
        // albedo, ahead of every albedo layer (the structure's decals).
        assert_eq!(names.get(albedo + 1), Some(&OBJECT_ALBEDO_DECALS_STAGE), "{names:?}");
        let decals = &frame.stages[albedo + 1];
        assert!(decals.depth_read_only && decals.select.tags == DrawableTags::OBJECT && decals.entry == super::super::materials::DECAL);
        assert_eq!(frame.stages[copy].targets.color, vec![TargetRef::Hdr]);
        assert_eq!(frame.stages[copy].targets.inputs, vec![ALBEDO_TARGET]);
        // No two targets share a name; targets of one format and size are
        // told apart by ordinal: the bloom source is f32, bloom a, bloom b
        // and the scene copy are 16F (ordinals 0, 1, 2); then the 1 × 1
        // exposure surface and the game's own-size levels (Ares
        // `rasterizer_render_targets.cpp`): `aux_small`/`aux_small2` 16F at a
        // quarter (0, 1), the threshold's small source f32 (0),
        // `aux_tiny`/`aux_tiny2` (0, 1), `aux_mini`/`aux_mini2` (0, 1).
        let names_of: std::collections::HashSet<_> = frame.targets.iter().map(|t| t.name).collect();
        assert_eq!(names_of.len(), frame.targets.len(), "two frame targets of one name");
        assert_eq!(frame.target_ordinals([1280, 720]), vec![0, 0, 0, 0, 0, 1, 2, 0, 0, 1, 0, 0, 1, 0, 1]);
        // Every full-screen stage's shader is in the frame's list.
        for stage in &frame.stages {
            if let Some(id) = stage.kind.full_screen_shader() {
                assert!(frame.shaders.iter().any(|s| s.id() == id), "{}", stage.name);
                assert!(stage.targets.inputs.iter().all(|i| !stage.targets.color.contains(i)), "{} reads what it writes", stage.name);
            }
        }
    }

    /// Frame textures by the names the passes give them; a bitmap's name is
    /// not one.
    #[test]
    fn frame_textures_are_named_as_the_passes_name_them() {
        assert_eq!(frame_texture_named("scene_ldr_texture").and_then(|t| t.frame_target()), Some(SCENE_COPY));
        assert_eq!(frame_texture_named("GlobalTexture_depth_buffer").and_then(|t| t.frame_target()), Some(TargetRef::Depth));
        assert_eq!(frame_texture_named("tex_scene_depth").and_then(|t| t.frame_target()), Some(TargetRef::Depth));
        assert_eq!(frame_texture_named("normal_texture").and_then(|t| t.frame_target()), Some(NORMAL_TARGET));
        assert!(frame_texture_named("UserParameterTexture_base_map").is_none());
    }

    /// The structure's lit passes read the albedo stage's two targets back;
    /// the frame's other targets (depth, the scene copy), a bitmap and a
    /// binding of another kind are not answered here.
    #[test]
    fn structure_lit_passes_read_the_albedo_stage_targets() {
        let target = |name: &str, kind| albedo_stage_texture(name, kind).and_then(|t| t.frame_target());
        assert_eq!(target("albedo_texture", InterfaceTextureKind::D2), Some(ALBEDO_TARGET));
        assert_eq!(target("normal_texture", InterfaceTextureKind::D2), Some(NORMAL_TARGET));
        assert_eq!(target("GlobalTexture_albedo_texture", InterfaceTextureKind::D2), Some(ALBEDO_TARGET));
        for name in ["depth_buffer", "scene_ldr_texture", "UserParameterTexture_base_map", "lightprobe_texture_array"] {
            assert!(albedo_stage_texture(name, InterfaceTextureKind::D2).is_none(), "{name}");
        }
        assert!(albedo_stage_texture("albedo_texture", InterfaceTextureKind::Cube).is_none());
    }

    /// Only the transparents stages (the sky's sort and the scene's) are
    /// read-only depth (patchy fog samples it there); the opaque stages
    /// write it. The sky's sort draws first, before the slot's effects and
    /// the scene's sort, with the sky's own entry.
    #[test]
    fn only_the_transparents_stage_reads_depth_only() {
        let frame = halo3_frame(&CameraFxValues::default().post_chain(), &[], &[]);
        let stage = |name: &str| frame.stages.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("{name}"));
        assert!(stage("halo3 transparents").depth_read_only);
        assert!(stage(SKY_TRANSPARENTS_STAGE).depth_read_only);
        assert_eq!(stage(SKY_TRANSPARENTS_STAGE).entry, SKY_TRANSPARENT);
        let at = |name: &str| frame.stages.iter().position(|s| s.name == name).unwrap();
        assert!(at(SKY_TRANSPARENTS_STAGE) < at("halo3 transparents"), "the sky's sort draws before the scene's");
        assert!(!stage("halo3 albedo").depth_read_only, "the albedo stage lays depth");
        assert!(!stage("halo3 static lighting").depth_read_only);
    }

    /// An instance's dynamic cubemap is its index of its cluster's BSP's
    /// bitmap; past the image count, without a cluster or a bitmap, the
    /// default cube (B-7's resolve).
    /// One texture cache serves every kit open: a bitmap of one path read
    /// from two kits' tags (Halo 3 and ODST, or a kit and its mod) is two
    /// textures, and so is a cubemap of one path. The control: the same
    /// path, image and kind from the same tags is one texture.
    #[test]
    fn bitmaps_of_one_path_in_two_kits_are_two_textures() {
        use crate::core::source::TagSource;
        let kit = |root: &str| TagSource::LooseFolder { root: PathBuf::from(root), game: Some(blam_tags::game::GameId::Halo3), definitions_root: PathBuf::from("/defs") };
        let key = |root: &str| BitmapSource { source: kit(root), path: "shaders\\default_bitmaps\\bitmaps\\default_detail".to_owned(), image: 0, kind: InterfaceTextureKind::D2 }.texture(SamplerState::wrap()).key;
        assert_ne!(key("/halo3/tags"), key("/halo3odst/tags"), "two kits' tags of one path are two textures");
        assert_eq!(key("/halo3/tags"), key("/halo3/tags"), "control: the same tags are one texture");
        let choice = blam_sim::cubemaps::cubemap::CubemapChoice::Bitmap { path: "levels\\a\\cubes".into(), image: 1 };
        let cube = |root: &str| crate::app::model_preview::next::games::halo3::cubemaps::cubemap_texture_key(std::path::Path::new(root), &choice);
        assert_ne!(cube("/halo3/tags"), cube("/halo3odst/tags"), "a cubemap of one path in two kits");
        assert_eq!(cube("/halo3/tags"), cube("/halo3/tags"), "control: one kit, one cubemap");
    }

    #[test]
    fn dynamic_cubemaps_follow_the_instance() {
        use blam_sim::cubemaps::cubemap::{BspCubemaps, DEFAULT_DYNAMIC_CUBE_MAP};
        use blam_sim::visibility::visibility_collection::FadeRange;
        use blam_render::render::render_mesh::MeshId;
        use blam_render::render::render_instance::PickId;
        let state = Halo3LevelState {
            cubemaps: Halo3Cubemaps {
                bsps: vec![BspCubemaps { bsp: 0, bitmap: Some(TagRef { group: "bitmap".into(), path: "a\\cubes".into() }), images: Some(3) }],
            },
            source: Some(LevelSource { tags_root: PathBuf::from("/nowhere"), game: blam_tags::game::GameId::Halo3, definitions_root: PathBuf::from("/nowhere"), kit_root: None }),
            ..Default::default()
        };
        let instance = |cluster: Option<(u8, u16)>, cubemap: Option<u16>| Instance {
            mesh: MeshId(0),
            transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap,
            fade: FadeRange::default(),
            cluster,
            tags: DrawableTags::STRUCTURE,
            pick: PickId(0),
        };
        let key = |i: &Instance| state.dynamic_cubemap(i).key;
        let two = key(&instance(Some((0, 4)), Some(2)));
        assert_eq!((two.tag.as_ref(), two.image), ("a\\cubes", 2));
        assert_eq!(key(&instance(Some((0, 4)), Some(3))).tag.as_ref(), DEFAULT_DYNAMIC_CUBE_MAP, "past the image count");
        assert_eq!(key(&instance(None, Some(1))).tag.as_ref(), DEFAULT_DYNAMIC_CUBE_MAP, "no cluster");
        assert_ne!(key(&instance(Some((0, 4)), Some(1))), two, "another index, another image");
    }

    #[test]
    fn blend_modes_map_to_their_factors() {
        assert_eq!(blend_key(Gen3Blend::Opaque), BlendKey::NONE);
        assert_eq!(blend_key(Gen3Blend::Additive), BlendKey::additive());
        let alpha = blend_key(Gen3Blend::AlphaBlend).state().expect("blends");
        assert_eq!(alpha.color.src_factor, wgpu::BlendFactor::SrcAlpha);
        // The game blends alpha by source alpha too, unlike wgpu's ALPHA_BLENDING.
        assert_eq!(alpha.alpha.src_factor, wgpu::BlendFactor::SrcAlpha);
        assert_ne!(blend_key(Gen3Blend::Multiply), blend_key(Gen3Blend::DoubleMultiply));
    }

    /// W4's passes in the frame: SSAO between the albedo and static
    /// lighting stages, its last blur multiplied into the albedo target; with
    /// lightshafts the composite writes the albedo target and the add stage
    /// ends the frame on the screen; every new stage's shader is registered.
    /// The control: the default values (no view, SSAO console off,
    /// lightshafts off) give the old frame, the composite on the screen.
    #[test]
    fn ssao_and_lightshafts_take_their_places_in_the_frame() {
        use blam_sim::render::camera_fx_settings::{Lightshafts, SsaoConsole};
        let camera = blam_sim::camera::flying_camera::FlyingCamera {
            position: blam_tags::math::RealPoint3d { x: 0.0, y: 0.0, z: 0.0 },
            yaw: 0.0,
            pitch: 0.0,
            fov_y: 1.2,
            speed: 1.0,
        };
        let view = camera.view([320, 180]);
        let plain = halo3_frame(&CameraFxValues::default().post_chain(), &[], &[]);
        let names = |f: &FrameDesc| f.stages.iter().map(|s| s.name).collect::<Vec<_>>();
        assert!(!names(&plain).iter().any(|n| n.contains("ssao") || n.contains("lightshafts")));
        assert_eq!(plain.stages.last().map(|s| (s.name, s.targets.color.clone())), Some(("halo3 composite", vec![TargetRef::Ldr])));
        let values = CameraFxValues { ssao_console: SsaoConsole::Tag, lightshafts: Lightshafts::defaults(true), ..CameraFxValues::default() }.with_view(&view);
        let post = values.post_chain();
        let frame = halo3_frame(&post, &[], &[]);
        let all = names(&frame);
        let at = |n: &str| all.iter().position(|x| *x == n).unwrap_or_else(|| panic!("{n} in {all:?}"));
        assert!(at("halo3 albedo") < at("halo3 ssao") && at("halo3 ssao apply") < at("halo3 static lighting"));
        let apply = &frame.stages[at("halo3 ssao apply")];
        assert_eq!(apply.targets.color, vec![ALBEDO_TARGET]);
        assert_eq!(apply.state_override.as_ref().map(|s| s.blend[0]), Some(multiply_blend()));
        assert_eq!(frame.stages[at("halo3 composite")].targets.color, vec![ALBEDO_TARGET]);
        assert_eq!(frame.stages[at("halo3 lightshafts")].targets.inputs, vec![ALBEDO_TARGET, TargetRef::Depth]);
        let last = frame.stages.last().expect("stages");
        assert_eq!((last.name, last.targets.color.clone()), ("halo3 lightshafts add", vec![TargetRef::Ldr]));
        for stage in &frame.stages {
            if let Some(id) = stage.kind.full_screen_shader() {
                assert!(frame.shaders.iter().any(|s| s.id() == id), "{} has its shader", stage.name);
            }
        }
    }
}
