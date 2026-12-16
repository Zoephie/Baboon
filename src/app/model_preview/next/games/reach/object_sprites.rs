//! Reach's object sprites on the wgpu object frame (OF-RE): what the GL
//! preview's gen3 sprite pass (`gen3::sprites`, `Gen3State::draw_sprites`)
//! draws besides the particle systems, from the same data and the same
//! simulations, so the GL preview is their pixel oracle.
//!
//! In the GL order (`Gen3State::draw`: the sorted sprites at
//! `SpriteStage::FartherThan`, the last at minus infinity after every blended
//! material; then `SpriteStage::Rest`):
//!
//! - **Light volumes** (`SpritePass::draw_volume`, `c_light_volume_gpu`'s
//!   preview port `Gen3LightVolumeAt::quads`): sorted among the blended
//!   parts far to near (`blended_transparents` draws, before each blended
//!   part, every sorted sprite farther than it: `draw_sprites(FartherThan(
//!   distance))`), so each is a transparent part of the transparents stage
//!   ([`VOLUME_TAGS`] answering [`VOLUME_ENTRY`], its sort layer the
//!   volume's, sorting from its origin), which then attaches the depth read
//!   only (its fade samples it; GL's blended parts write none). A nearer
//!   blended part (the Forge grav lift's `stunt_ramp_glass`, alpha blended)
//!   lies over the volume, as in GL `[S4-RE]`. One camera-facing quad a
//!   profile, the volume's colour, under `gen3_set_blend(blend)` with the
//!   widgets' depth state (tested, not written, both faces). The fragment is
//!   `flare.frag`'s: the map, or Reach's `circular` disc (`pow(saturate(c −
//!   c·|2uv − 1|²), falloff)`, no map); the depth fade (`(view_depth(scene)
//!   − view_depth(fragment)) / range`, the particles' soft fade) where the
//!   volume asks.
//! - **Strips** (`SpritePass::draw_strip`): beams and contrails through the
//!   particle program, so each is a `ParticleMaterial` of the particle stage
//!   whose corners come from the GL preview's own strip field
//!   (`Gen3StripField`) stepped to the frame's time, carried contrails along
//!   the tracks of a particle field run as the GL slot runs its own
//!   (`advance_particles`, then `advance_strips`). A still frame steps the
//!   field once from a fresh start, as the GL shot's one paint does: a
//!   contrail has no history then and draws nothing (`gen3::effects::strips`'
//!   module doc), a beam draws whole. Sort offset minus the strip's
//!   `sort bias` (the executor's `z_sort` takes the offset off; GL's distance
//!   takes the bias off: `ParticleSet::sort_place`'s reading).
//! - **Antennas** (`draw_antennas`, the first thing `Rest` draws): each
//!   shown antenna's quads (`Antenna::quads`) at the tips its spring
//!   (`AntennaSprings`) has stepped to, their stage after the particles.
//!   A spring's antenna blends as `gen3_set_blend(AlphaBlend)`; one without
//!   (`SRC_ALPHA, ONE_MINUS_SRC_ALPHA` on colour, `ONE, ONE_MINUS_SRC_ALPHA`
//!   on alpha, alpha written: `draw_antennas`' gen3 branch). Its map is the
//!   gen3 bitmap with the antenna's sampler (`upload_image_linear`), else its
//!   plain image.
//! - **Cheap particles** (`draw_cheap_particles`, after the antennas): the
//!   GL preview's `CheapField` stepped to the frame and its quads in
//!   ring-slot order (`each_vertex`) as one batch, through `cheap.vert` /
//!   `cheap.frag` in WGSL: the render texture array sampled a half level
//!   sharp at the layer `floor(z + ½)`, times the vertex colour, the colour
//!   between Reach's two exposures (one, twice: `stops_exposure(stops)[0]`)
//!   by alpha; premultiplied, tested and not written, alpha written.
//!
//! The quads are worked on the CPU at each bake from the frame's camera
//! (`camera_view_frame`, as the GL pass does) and handed to their parts'
//! storage buffers; a part reads its records by vertex index and collapses
//! what lies past them. Lens flares are `super::object_flares`'.
//!
//! Not carried `[named]`: the sprites' share of Reach's distortion (the
//! object frame applies none); a volume whose profile count grows past its
//! part's room ([`QUAD_ROOM`], twice its count at build) or a strip past
//! [`STRIP_CORNERS`] draws what fits; the strips' stops are those at build
//! (`ParticleMaterial` holds them).

use crate::app::model_preview::h4::effects::light_volumes::H4LightVolume as _;
use crate::app::model_preview::gen3::materials::StoredBlocksTexture as _;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blam_tags::bitmap::SubresourceOrder;

use blam_sim::objects::antennas::spring::AntennaSprings;
use blam_sim::models::model_features::paths;
use blam_sim::render::render_quads::AntennaQuad;
use blam_sim::render::render_quads::GlobalSortLayer;
use blam_sim::render::render_view::camera_view_frame;
use blam_sim::effects::effects::EffectOnsets;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::effects::strips::Gen3StripAt;
use blam_sim::effects::strips::Gen3StripField;
use crate::app::model_preview::gen3::probe::gen3_lighting_constants;
use blam_sim::render::render_exposure::stops_exposure;
use blam_sim::render::render_blend::Gen3Blend;
use crate::app::model_preview::particles::cheap::{CheapField, CheapRenderTexture};
use blam_sim::effects::particles::ParticleDraw;
use blam_sim::effects::particles::ParticleField;
use blam_sim::effects::particles::SimFrame;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::effects::layer::particle_stage;
use crate::app::model_preview::next::effects::material::{CornerFeed, MaterialFeed, ParticleMaterial, map_texture};
use crate::app::model_preview::next::effects::shader::{depth_terms, pack_corners, particle_layout};
use blam_sim::render::render_view::view_frame_of;
use crate::app::model_preview::next::games::halo3::materials::pass_state;
use crate::app::model_preview::next::games::halo_ce::materials::image_texture;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::TextureKind;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::StorageData;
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
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use blam_shade::interface::{SamplerBinding, StorageBinding, TextureBinding, TextureKind as InterfaceTextureKind, WgpuInterface, sampler_binding, texture_binding};

/// The antennas' entry and stage.
pub const ANTENNAS: EntryName = EntryName("reach object antennas");
pub const ANTENNAS_STAGE: &str = "reach object antennas";
/// The cheap particles' entry and stage.
pub const CHEAP: EntryName = EntryName("reach object cheap particles");
pub const CHEAP_STAGE: &str = "reach object cheap particles";
/// The stage the strips draw in (`particle_stage`'s name).
pub const PARTICLES_STAGE: &str = "particles";
/// The light volumes' entry: the transparents stage's (module doc).
pub const VOLUME_ENTRY: EntryName = super::materials::LIT;
/// The light volumes' tag: the object's, which the transparents stage
/// selects (its other stages ask entries a volume does not answer).
pub const VOLUME_TAGS: DrawableTags = DrawableTags::OBJECT;
/// The stage the light volumes sort in.
pub const TRANSPARENTS_STAGE: &str = "transparents";
/// The tag the antennas and cheap particles carry: the object's own, whose
/// other stages ask them for entries they do not answer.
pub const SPRITE_TAGS: DrawableTags = DrawableTags::OBJECT;

/// Quads a volume part holds room for, past twice its count at build.
pub const QUAD_ROOM: usize = 16;
/// Corners a strip part draws at most (whole triangles).
pub const STRIP_CORNERS: u32 = 3 * 4096;
/// `s_cheap_particle_system::k_max_particles`, six corners each.
pub const CHEAP_CORNERS: u32 = 0x2000 * 6;
/// Floats in a quad corner's record (four `vec4`s).
pub const QUAD_RECORD_FLOATS: usize = 16;
/// Floats in a cheap corner's record (three `vec4`s).
pub const CHEAP_RECORD_FLOATS: usize = 12;
/// A strip quad's two triangles, wound as the strip winds them.
const STRIP_TRIANGLES: [usize; 6] = [0, 1, 2, 2, 1, 3];
/// The quads reach wherever the object's markers take them.
const REACH: f32 = 1.0e5;

/// Which kinds of sprite to build (all, in the app; one, in a gate).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpriteKinds {
    pub volumes: bool,
    pub strips: bool,
    pub antennas: bool,
    pub cheap: bool,
}

impl SpriteKinds {
    pub const ALL: Self = Self { volumes: true, strips: true, antennas: true, cheap: true };
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub const NONE: Self = Self { volumes: false, strips: false, antennas: false, cheap: false };
}

/// Whether `frame`'s object has anything this module draws.
pub(in crate::app::model_preview) fn has_object_sprites(frame: &ModelGpuFrame) -> bool {
    let gen3 = &frame.preview.gen3;
    !(gen3.light_volumes.is_empty() && gen3.strips.is_empty() && gen3.cheap_emitters.is_empty() && frame.preview.antennas.is_empty())
}

// ------------------------------------------------------------------ quads

/// The quad program (module doc): a corner read from the part's records by
/// vertex index, `flare.frag`'s plain branch with Reach's disc and depth
/// fade.
pub const QUAD_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // x: 1 when the matrix writes OpenGL depth (apply the fix-up).
    params: vec4<f32>,
    // `depth_terms`: how a depth value turns back into a distance.
    depth: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var map: texture_2d<f32>;
@group(1) @binding(1) var map_sampler: sampler;
@group(1) @binding(2) var scene_depth: texture_2d<f32>;

struct Record {
    position: vec4<f32>,
    // u, v, then the disc's centre and falloff (centre 0: the map).
    uv: vec4<f32>,
    color: vec4<f32>,
    // x: the depth fade's range (0: none).
    fade: vec4<f32>,
};
@group(2) @binding(0) var<storage, read> records: array<Record>;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) circular: vec2<f32>,
    @location(3) @interpolate(flat) fade: f32,
};

@vertex
fn vs_quad(@location(0) unused: f32, @builtin(vertex_index) index: u32) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0) + vec4<f32>(unused * 0.0);
    out.uv = vec2<f32>(0.0);
    out.color = vec4<f32>(0.0);
    out.circular = vec2<f32>(0.0);
    out.fade = 0.0;
    if (index >= arrayLength(&records)) {
        return out;
    }
    let r = records[index];
    var clip = draw.view_proj * vec4<f32>(r.position.xyz, 1.0);
    if (draw.params.x > 0.5) {
        clip.z = (clip.z + clip.w) * 0.5;
    }
    clip.y = -clip.y;
    out.clip = clip;
    out.uv = r.uv.xy;
    out.color = r.color;
    out.circular = r.uv.zw;
    out.fade = r.fade.x;
    return out;
}

// The distance along the view a depth-buffer value stands for.
fn view_depth(window: f32) -> f32 {
    var q = window;
    if (draw.params.x > 0.5) {
        q = window * 2.0 - 1.0;
    }
    let t = draw.depth;
    return (t.y - q * t.w) / (q * t.z - t.x);
}

@fragment
fn fs_quad(i: VsOut) -> @location(0) vec4<f32> {
    var texel = textureSample(map, map_sampler, i.uv);
    if (i.circular.x > 0.0) {
        // Reach's light volume `circular` albedo: a disc, and no map.
        let delta = 2.0 * i.uv - vec2<f32>(1.0);
        let disc = pow(clamp(i.circular.x - i.circular.x * dot(delta, delta), 0.0, 1.0), i.circular.y);
        texel = vec4<f32>(vec3<f32>(disc), 1.0);
    }
    if (i.fade > 0.0) {
        // Reach's light volume depth fade, as the particles'.
        let size = vec2<i32>(textureDimensions(scene_depth));
        let at = clamp(vec2<i32>(i.clip.xy), vec2<i32>(0), size - vec2<i32>(1));
        let scene = textureLoad(scene_depth, at, 0).r;
        let behind = view_depth(scene) - view_depth(i.clip.z);
        texel.a = texel.a * clamp(behind / i.fade, 0.0, 1.0);
    }
    return vec4<f32>(i.color.rgb * texel.rgb, i.color.a * texel.a);
}
"#;

fn quad_stage(entry: &str) -> ShaderStage {
    ShaderStage { label: "reach object sprite quads", source: StageSource::Wgsl(Arc::from(QUAD_WGSL)), entry: entry.to_owned() }
}

/// How a quad part blends (module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuadBlend {
    /// `gen3_set_blend(blend)` under the widgets' depth state.
    Gen3(Gen3Blend),
    /// `draw_antennas`' gen3 blend for an antenna with no spring.
    Antenna,
}

/// `blend`'s state: no culling, depth tested at or nearer and not written.
pub fn quad_state(entry: EntryName, blend: QuadBlend) -> PassState {
    let tested = |base: PassState| PassState { depth_write: false, depth_compare: CompareKey::new(wgpu::CompareFunction::GreaterEqual), cull: CullKey::NONE, ..base };
    match blend {
        QuadBlend::Gen3(blend) => tested(pass_state(entry, blend, true)),
        QuadBlend::Antenna => {
            let color = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
            let alpha = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
            tested(PassState {
                blend: [BlendKey::new(Some(wgpu::BlendState { color, alpha })); 4],
                write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
                ..PassState::default()
            })
        }
    }
}

/// One quad's six records (its strip's two triangles): place, map
/// coordinates with the disc, colour, the fade.
pub fn quad_records(corners: &[[f32; 5]; 4], color: [f32; 4], circular: [f32; 2], fade: f32, out: &mut Vec<f32>) {
    for corner in STRIP_TRIANGLES {
        let [x, y, z, u, v] = corners[corner];
        out.extend_from_slice(&[x, y, z, 1.0, u, v, circular[0], circular[1]]);
        out.extend_from_slice(&color);
        out.extend_from_slice(&[fade, 0.0, 0.0, 0.0]);
    }
}

fn floats_bytes(floats: &[f32]) -> StorageData {
    StorageData::new(Arc::from(floats.iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<u8>>()))
}

fn empty_storage() -> StorageData {
    StorageData::new(Arc::from(Vec::new()))
}

/// `gen3_sort_layer`'s layer as the renderer's.
fn sort_layer_of(layer: GlobalSortLayer) -> SortLayer {
    match layer {
        GlobalSortLayer::PrePass => SortLayer::PRE,
        GlobalSortLayer::PostPass => SortLayer::POST,
        _ => SortLayer::NORMAL,
    }
}

/// One volume's or antenna's quads: its map, state and this frame's records.
pub struct QuadPart {
    entry: EntryName,
    state: PassState,
    map: MaterialTexture,
    sort_layer: SortLayer,
    /// Quads its mesh holds room for.
    room: usize,
    records: Mutex<StorageData>,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl QuadPart {
    fn new(entry: EntryName, blend: QuadBlend, map: MaterialTexture, sort_layer: SortLayer, room: usize) -> Self {
        Self { entry, state: quad_state(entry, blend), map, sort_layer, room, records: Mutex::new(empty_storage()), vertex: quad_stage("vs_quad"), fragment: quad_stage("fs_quad") }
    }

    /// This frame's quads, each one colour; those past the room left out.
    /// Whether it has any to draw: with none it must not draw at all, as
    /// its records' binding then holds no whole `Record` (wgpu refuses a
    /// storage binding smaller than one element: the switch round's
    /// teleporter, a volume with no quads at the shot's time).
    #[must_use]
    fn set(&self, quads: &[AntennaQuad], circular: [f32; 2], fade: f32) -> bool {
        let mut floats = Vec::with_capacity(quads.len().min(self.room) * 6 * QUAD_RECORD_FLOATS);
        for quad in quads.iter().take(self.room) {
            quad_records(&quad.corners, quad.color, circular, fade, &mut floats);
        }
        let any = !floats.is_empty();
        *self.records.lock().unwrap_or_else(PoisonError::into_inner) = floats_bytes(&floats);
        any
    }

    fn clear(&self) {
        *self.records.lock().unwrap_or_else(PoisonError::into_inner) = empty_storage();
    }
}

impl MaterialPasses for QuadPart {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: particle_layout().id(), interface: None, state: self.state.clone() })
    }

    /// The map, and the depth the fade reads.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        if entry != self.entry {
            return Vec::new();
        }
        vec![self.map.clone(), MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp())]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != self.entry {
            return Vec::new();
        }
        depth_terms(draw.view).iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let _ = draw;
        if entry != self.entry {
            return Vec::new();
        }
        vec![self.records.lock().unwrap_or_else(PoisonError::into_inner).clone()]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        self.sort_layer
    }
}

/// A placeholder mesh of `indices` indices over as many unread floats, one
/// transparent part of `material` sorting from `sort`, as one instance
/// tagged `tags` at the identity (the records are world space).
fn add_placeholder(scene: &mut Scene, material: Arc<dyn MaterialPasses>, indices: u32, sort: [f32; 3], tags: DrawableTags) -> u32 {
    let id = MaterialId(scene.materials.len() as u32);
    scene.materials.push(MaterialEntry { passes: material });
    let mesh = MeshDesc {
        layout: particle_layout(),
        vertices: Arc::from(vec![0u8; indices as usize * 4]),
        indices: Arc::from((0..indices).collect::<Vec<u32>>()),
        parts: vec![MeshPart { index_start: 0, index_count: indices, material: id, kind: PartKind::Transparent, sort: Some(SortPoint { position: sort, farther: 0.0, plane: None }) }],
        streams: Vec::new(),
        bounds: Aabb { min: [-REACH; 3], max: [REACH; 3] },
    };
    scene.meshes.push(MeshEntry { desc: mesh });
    scene.instances.push(Instance {
        mesh: MeshId(scene.meshes.len() as u32 - 1),
        transform: IDENTITY_TRANSFORM,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster: None,
        tags,
        pick: PickId::NONE,
    });
    scene.instances.len() as u32 - 1
}

// ------------------------------------------------------------------ strips

/// What the strips' corners are worked from, kept between bakes: the strip
/// field and the particle field whose tracks carried strips follow, and the
/// frame they were stepped to.
struct StripState {
    strips: Vec<Arc<Gen3StripAt>>,
    field: Gen3StripField,
    tracks: ParticleField,
    track_onsets: EffectOnsets,
    onsets: EffectOnsets,
    /// Each strip's onset and whether it shows, this frame.
    drawn: Vec<(f32, bool)>,
    values: HashMap<u8, FunctionValues>,
    bones: Option<Arc<Vec<[f32; 4]>>>,
    lighting: [[f32; 4]; 10],
    stops: f32,
    time: f32,
    /// The corners at the last view asked, per strip.
    view: Option<View>,
    parts: Vec<StorageData>,
    /// Corners drawn at the last view.
    corners: usize,
}

impl StripState {
    /// The strips stepped to `frame` (`advance_particles`, then
    /// `advance_strips`), each one's onset and showing read as `draw_strip`
    /// reads them.
    fn advance(&mut self, frame: &ModelGpuFrame, stops: f32) {
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let values = |object: u8| frame.function_values_of_object(object);
        let systems = &frame.preview.particles;
        if !systems.is_empty() {
            let ground = blam_sim::effects::particles::particle_ground(&frame.preview);
            let sim = SimFrame { bones, eye: view.eye, time: frame.time, load: frame.geometry_id };
            self.tracks.advance(systems, values, &mut self.track_onsets, sim, ground);
        }
        let tracks = &self.tracks;
        let follow = |strip: &Arc<Gen3StripAt>| -> Vec<(u64, [f32; 3])> { tracks.tracks_of(systems, strip).into_iter().map(|track| (track.id, track.place)).collect() };
        let sim = SimFrame { bones, eye: view.eye, time: frame.time, load: frame.geometry_id };
        self.field.advance(&self.strips, values, &mut self.onsets, follow, sim);
        self.drawn = self
            .strips
            .iter()
            .enumerate()
            .map(|(index, strip)| {
                let values = frame.function_values_of_object(strip.object);
                (self.onsets.of(strip.object, strip.scale_name(), values, frame.time), frame.shown.is(paths::GEN3_STRIPS, index))
            })
            .collect();
        self.values = self.strips.iter().filter_map(|strip| frame.function_values_of_object(strip.object).map(|values| (strip.object, values.clone()))).collect();
        self.bones.clone_from(&frame.bones);
        self.lighting = gen3_lighting_constants(frame);
        self.stops = stops;
        self.time = frame.time;
        self.view = None;
    }

    /// Every strip's corners for `view` (`Gen3StripField::vertices`), kept
    /// for the next ask from the same view.
    fn refresh(&mut self, view: &View) {
        if self.view.as_ref() == Some(view) {
            return;
        }
        let frame = view_frame_of(view);
        let bones = self.bones.as_deref().map(Vec::as_slice);
        let mut corners = 0;
        let parts = self
            .strips
            .iter()
            .enumerate()
            .map(|(index, strip)| {
                let Some(&(onset, true)) = self.drawn.get(index) else { return empty_storage() };
                let draw = ParticleDraw { values: self.values.get(&strip.object), bones, view: &frame, lighting: &self.lighting, time: self.time, onset, stops: self.stops, diffuse: [0.0; 3] };
                let mut drawn = self.field.vertices(index, strip, draw);
                drawn.truncate(STRIP_CORNERS as usize);
                corners += drawn.len();
                StorageData::new(Arc::from(pack_corners(&drawn)))
            })
            .collect();
        self.parts = parts;
        self.corners = corners;
        self.view = Some(*view);
    }
}

/// The strips' corner feed (`CornerFeed`), part `i` strip `i`.
pub struct StripFeed {
    state: Mutex<StripState>,
}

impl StripFeed {
    /// Corners drawn at the last view.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn drawn_corners(&self) -> usize {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).corners
    }
}

impl CornerFeed for StripFeed {
    fn corners(&self, part: usize, view: &View) -> StorageData {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.refresh(view);
        state.parts.get(part).cloned().unwrap_or_else(empty_storage)
    }
}

// ------------------------------------------------------------------ cheap

/// `cheap.vert` / `cheap.frag` in WGSL (module doc).
pub const CHEAP_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    // x: the exposure, y: the self-illumination exposure.
    exposure: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var render: texture_2d_array<f32>;
@group(1) @binding(1) var render_sampler: sampler;

struct Corner {
    place: vec4<f32>,
    // u, v and the layer.
    texcoord: vec4<f32>,
    color: vec4<f32>,
};
@group(2) @binding(0) var<storage, read> corners: array<Corner>;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) texcoord: vec3<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_cheap(@location(0) unused: f32, @builtin(vertex_index) index: u32) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0) + vec4<f32>(unused * 0.0);
    out.texcoord = vec3<f32>(0.0);
    out.color = vec4<f32>(0.0);
    if (index >= arrayLength(&corners)) {
        return out;
    }
    let c = corners[index];
    var clip = draw.view_proj * vec4<f32>(c.place.xyz, 1.0);
    if (draw.params.x > 0.5) {
        clip.z = (clip.z + clip.w) * 0.5;
    }
    clip.y = -clip.y;
    out.clip = clip;
    out.texcoord = c.texcoord.xyz;
    out.color = c.color;
    return out;
}

@fragment
fn fs_cheap(i: VsOut) -> @location(0) vec4<f32> {
    // GL's layer: floor(z + 0.5), held to the array.
    let layers = i32(textureNumLayers(render));
    let layer = clamp(i32(floor(i.texcoord.z + 0.5)), 0, layers - 1);
    let texel = textureSampleBias(render, render_sampler, i.texcoord.xy, layer, -0.5) * i.color;
    return vec4<f32>(texel.rgb * mix(draw.exposure.x, draw.exposure.y, texel.a), texel.a);
}
"#;

fn cheap_stage(entry: &str) -> ShaderStage {
    ShaderStage { label: "reach object cheap particles", source: StageSource::Wgsl(Arc::from(CHEAP_WGSL)), entry: entry.to_owned() }
}

/// The render texture array as `upload_cheap_render_texture` uploads it:
/// every level's layers together, RGBA8; none where a level is short.
pub fn cheap_texture_bytes(render: &CheapRenderTexture) -> Result<OwnedTexture, String> {
    // The array as stored, where the GPU takes it (H4-WARTHOG).
    if let Some(blocks) = &render.blocks {
        return blocks.load();
    }
    let mut bytes = Vec::new();
    for (level, rgba) in render.levels.iter().enumerate() {
        let (width, height) = ((render.width >> level).max(1), (render.height >> level).max(1));
        if rgba.len() != width * height * render.layers * 4 {
            return Err(format!("the cheap particle render texture's level {level} holds {} bytes, not {}", rgba.len(), width * height * render.layers * 4));
        }
        bytes.extend_from_slice(rgba);
    }
    Ok(OwnedTexture::Raw {
        format: wgpu::TextureFormat::Rgba8Unorm,
        kind: TextureKind::D2Array(render.layers as u32),
        width: render.width as u32,
        height: render.height as u32,
        mips: render.levels.len().max(1) as u32,
        order: SubresourceOrder::LevelMajor,
        bytes,
    })
}

struct CheapSource {
    render: CheapRenderTexture,
}

impl TextureSource for CheapSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        cheap_texture_bytes(&self.render)
    }
}

/// The cheap particles' one batch.
pub struct CheapPart {
    texture: MaterialTexture,
    interface: Arc<WgpuInterface>,
    state: PassState,
    records: Mutex<(StorageData, [f32; 2])>,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

/// `CheapGl::draw`'s state: premultiplied, tested at or nearer and not
/// written, both faces, every channel written.
pub fn cheap_state() -> PassState {
    let base = pass_state(CHEAP, Gen3Blend::PreMultiplied, true);
    PassState { depth_write: false, depth_compare: CompareKey::new(wgpu::CompareFunction::GreaterEqual), cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..base }
}

impl CheapPart {
    fn new(render: &CheapRenderTexture, library: usize) -> Self {
        let interface = WgpuInterface {
            textures: vec![TextureBinding { name: "render".to_owned(), kind: InterfaceTextureKind::D2Array, binding: texture_binding(0), sampler_slot: 0 }],
            samplers: vec![SamplerBinding { slot: 0, binding: sampler_binding(0) }],
            buffers: vec![StorageBinding { name: "corners".to_owned(), binding: 0 }],
            ..WgpuInterface::default()
        };
        // `upload_cheap_render_texture`: clamped, trilinear.
        let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] };
        let texture = MaterialTexture { key: TextureKey::new(&format!("<reach cheap render {library:x}>"), 0), sampler, source: Arc::new(CheapSource { render: render.clone() }) };
        Self {
            texture,
            interface: Arc::new(interface),
            state: cheap_state(),
            records: Mutex::new((empty_storage(), [1.0; 2])),
            vertex: cheap_stage("vs_cheap"),
            fragment: cheap_stage("fs_cheap"),
        }
    }
}

impl MaterialPasses for CheapPart {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == CHEAP).then(|| PassRef {
            vertex: self.vertex.id(),
            fragment: Some(self.fragment.id()),
            layout: particle_layout().id(),
            interface: Some(Arc::clone(&self.interface)),
            state: self.state.clone(),
        })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == CHEAP { vec![self.texture.clone()] } else { Vec::new() }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = draw;
        if entry != CHEAP {
            return Vec::new();
        }
        let [exposure, self_illum] = self.records.lock().unwrap_or_else(PoisonError::into_inner).1;
        [exposure, self_illum, 0.0, 0.0].iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let _ = draw;
        if entry != CHEAP {
            return Vec::new();
        }
        vec![self.records.lock().unwrap_or_else(PoisonError::into_inner).0.clone()]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

// ------------------------------------------------------------------ the set

/// What the sprites keep from frame to frame besides the strips: the
/// antennas' springs, the cheap field and the effects' onsets.
#[derive(Default)]
struct SpriteSimulations {
    springs: AntennaSprings,
    cheap: CheapField,
    onsets: EffectOnsets,
    cheap_onsets: EffectOnsets,
    cheap_stream: Vec<f32>,
}

/// The object's sprites in its scene (module doc).
pub struct ReachObjectSprites {
    /// Per light volume index, its part and instance.
    volumes: Vec<(usize, Arc<QuadPart>, u32)>,
    /// Per antenna index, its part and instance.
    antennas: Vec<(usize, Arc<QuadPart>, u32)>,
    /// The strips' feed and each strip's instance.
    strips: Option<(Arc<StripFeed>, Vec<u32>)>,
    cheap: Option<(Arc<CheapPart>, u32)>,
    simulations: Mutex<SpriteSimulations>,
    visible: Mutex<Vec<(u32, f32)>>,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub notes: Vec<String>,
}

impl ReachObjectSprites {
    /// `kinds` of `frame`'s sprites added to `scene`; none (said in `notes`)
    /// when it has none of them.
    pub(in crate::app::model_preview) fn build(scene: &mut Scene, frame: &ModelGpuFrame, kinds: SpriteKinds, notes: &mut Vec<String>) -> Option<Self> {
        let mut own = Vec::new();
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let gen3 = &frame.preview.gen3;
        let mut volumes = Vec::new();
        if kinds.volumes {
            for (index, at) in gen3.light_volumes.iter().enumerate() {
                if at.h4_material().is_some() {
                    continue;
                }
                if at.bitmap().is_none() && at.circular().is_none() {
                    own.push(format!("light volume {index}: no map and no disc (the GL preview draws none)"));
                    continue;
                }
                let values = frame.function_values_of_object(at.object);
                let count = at.quads(values, bones, &view, frame.time, 0.0, 0.0).len();
                let room = (count * 2).max(QUAD_ROOM);
                let map = map_texture(at.bitmap(), at.sampler());
                let part = Arc::new(QuadPart::new(VOLUME_ENTRY, QuadBlend::Gen3(at.blend()), map, sort_layer_of(at.sort_layer()), room));
                let instance = add_placeholder(scene, part.clone(), (room * 6) as u32, at.origin(bones), VOLUME_TAGS);
                volumes.push((index, part, instance));
            }
        }
        let mut antennas = Vec::new();
        if kinds.antennas {
            for (index, antenna) in frame.preview.antennas.iter().enumerate() {
                let map = match &antenna.gen3_bitmap {
                    Some(bitmap) => map_texture(Some(bitmap), Some(antenna.sampler())),
                    None => image_texture(&antenna.image),
                };
                let blend = if antenna.has_spring() { QuadBlend::Gen3(Gen3Blend::AlphaBlend) } else { QuadBlend::Antenna };
                let room = antenna.quads(bones, &view, None).len().max(1) * 2;
                let part = Arc::new(QuadPart::new(ANTENNAS, blend, map, SortLayer::NORMAL, room));
                let instance = add_placeholder(scene, part.clone(), (room * 6) as u32, antenna.marker(bones).0, SPRITE_TAGS);
                antennas.push((index, part, instance));
            }
        }
        let strips = (kinds.strips && !gen3.strips.is_empty()).then(|| {
            let feed = Arc::new(StripFeed {
                state: Mutex::new(StripState {
                    strips: gen3.strips.clone(),
                    field: Gen3StripField::default(),
                    tracks: ParticleField::default(),
                    track_onsets: EffectOnsets::default(),
                    onsets: EffectOnsets::default(),
                    drawn: Vec::new(),
                    values: HashMap::new(),
                    bones: None,
                    lighting: gen3_lighting_constants(frame),
                    stops: 0.0,
                    time: frame.time,
                    view: None,
                    parts: Vec::new(),
                    corners: 0,
                }),
            });
            let lighting = gen3_lighting_constants(frame);
            let instances: Vec<u32> = gen3
                .strips
                .iter()
                .enumerate()
                .map(|(index, strip)| {
                    let look = Arc::clone(strip.shader_shared());
                    let material = ParticleMaterial::new(look, lighting, 0.0, Some(TargetRef::Depth), MaterialFeed { feed: feed.clone(), part: index, sort_offset: -strip.sort_bias() });
                    add_placeholder(scene, Arc::new(material), STRIP_CORNERS, strip.origin(bones), DrawableTags::PARTICLES)
                })
                .collect();
            (feed, instances)
        });
        let cheap = if kinds.cheap
            && let Some(first) = gen3.cheap_emitters.first()
        {
            match first.library().render_texture() {
                Some(render) => {
                    let part = Arc::new(CheapPart::new(render, Arc::as_ptr(first.library()) as usize));
                    let instance = add_placeholder(scene, part.clone(), CHEAP_CORNERS, [0.0; 3], SPRITE_TAGS);
                    Some((part, instance))
                }
                None => {
                    own.push("cheap particles: their library has no render texture (the GL preview draws none)".to_owned());
                    None
                }
            }
        } else {
            None
        };
        own.push(format!(
            "sprites: {} light volumes, {} antennas, {} strips, cheap particles {}",
            volumes.len(),
            antennas.len(),
            strips.as_ref().map_or(0, |(_, instances)| instances.len()),
            cheap.is_some()
        ));
        notes.extend(own.iter().cloned());
        if volumes.is_empty() && antennas.is_empty() && strips.is_none() && cheap.is_none() {
            return None;
        }
        Some(Self { volumes, antennas, strips, cheap, simulations: Mutex::new(SpriteSimulations::default()), visible: Mutex::new(Vec::new()), notes: own })
    }

    /// Whether the frame needs the particle stage, for the strips (the
    /// volumes sort in the transparents).
    pub fn needs_particle_stage(&self) -> bool {
        self.strips.is_some()
    }

    /// `frame`'s sprites at the area screen effects' `stops` (module doc):
    /// the simulations stepped, each part's records set; what draws is in
    /// [`Self::instances`].
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, stops: f32) {
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let mut visible = Vec::new();
        let mut guard = self.simulations.lock().unwrap_or_else(PoisonError::into_inner);
        let simulations = &mut *guard;
        let gen3 = &frame.preview.gen3;
        for (index, part, instance) in &self.volumes {
            let Some(at) = gen3.light_volumes.get(*index).filter(|_| frame.shown.is(paths::GEN3_LIGHT_VOLUMES, *index)) else {
                part.clear();
                continue;
            };
            let values = frame.function_values_of_object(at.object);
            let onset = simulations.onsets.of(at.object, at.scale_name(), values, frame.time);
            let quads = at.quads(values, bones, &view, frame.time, onset, stops);
            if part.set(&quads, at.circular().unwrap_or([0.0; 2]), at.depth_fade().unwrap_or(0.0)) {
                visible.push((*instance, 1.0));
            }
        }
        if let Some((feed, instances)) = &self.strips {
            feed.state.lock().unwrap_or_else(PoisonError::into_inner).advance(frame, stops);
            visible.extend(instances.iter().map(|&instance| (instance, 1.0)));
        }
        if !self.antennas.is_empty() {
            let tips = simulations.springs.advance(&frame.preview.antennas, bones, frame.time, frame.geometry_id);
            for (index, part, instance) in &self.antennas {
                let Some(antenna) = frame.preview.antennas.get(*index).filter(|_| frame.shown.is(paths::ANTENNAS, *index)) else {
                    part.clear();
                    continue;
                };
                let tip = tips.get(*index).copied().flatten();
                if part.set(&antenna.quads(bones, &view, tip), [0.0; 2], 0.0) {
                    visible.push((*instance, 1.0));
                }
            }
        }
        if let Some((part, instance)) = &self.cheap {
            if !gen3.cheap_emitters.is_empty() {
                let values = |object: u8| frame.function_values_of_object(object);
                let sim = SimFrame { bones, eye: view.eye, time: frame.time, load: frame.geometry_id };
                simulations.cheap.advance(&gen3.cheap_emitters, frame.shown.list(paths::GEN3_CHEAP_EMITTERS), values, &mut simulations.cheap_onsets, sim);
            }
            let stream = &mut simulations.cheap_stream;
            stream.clear();
            if let Some(first) = gen3.cheap_emitters.first() {
                simulations.cheap.each_vertex(first.library(), &view, |vertex| {
                    let ([x, y, z], [u, v, layer]) = (vertex.place, vertex.texcoord);
                    stream.extend_from_slice(&[x, y, z, 1.0, u, v, layer, 0.0]);
                    stream.extend_from_slice(&vertex.color);
                });
            }
            stream.truncate(CHEAP_CORNERS as usize * CHEAP_RECORD_FLOATS);
            // Reach's one exposure, twice (`Gen3Game::cheap_exposures`).
            let exposure = stops_exposure(stops)[0];
            *part.records.lock().unwrap_or_else(PoisonError::into_inner) = (floats_bytes(stream), [exposure; 2]);
            if !stream.is_empty() {
                visible.push((*instance, 1.0));
            }
        }
        *self.visible.lock().unwrap_or_else(PoisonError::into_inner) = visible;
    }

    /// What the last bake draws.
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.visible.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The strips' corners at the last view, for a gate's notes.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn strip_corners(&self) -> usize {
        self.strips.as_ref().map_or(0, |(feed, _)| feed.drawn_corners())
    }

    /// The sprites' stages into `frame`: the transparents' depth read only
    /// where volumes sort among them; the particle stage where the strips
    /// need one and the frame has none (after the shield, the camo or the
    /// transparents), then the antennas and the cheap particles after it
    /// (`SpriteStage::Rest`'s order).
    pub fn insert_stages(&self, frame: &mut FrameDesc) {
        if !self.volumes.is_empty()
            && let Some(transparents) = frame.stages.iter_mut().find(|stage| stage.name == TRANSPARENTS_STAGE)
        {
            transparents.depth_read_only = true;
        }
        if self.needs_particle_stage() && position(frame, PARTICLES_STAGE).is_none() {
            let at = after_scene(frame);
            frame.stages.insert(at, particle_stage(TargetRef::Hdr, TargetRef::Depth));
        }
        let mut at = position(frame, PARTICLES_STAGE).map_or_else(|| after_scene(frame), |at| at + 1);
        if !self.antennas.is_empty() {
            frame.stages.insert(at, sprite_stage(ANTENNAS_STAGE, ANTENNAS));
            at += 1;
        }
        if self.cheap.is_some() {
            frame.stages.insert(at, sprite_stage(CHEAP_STAGE, CHEAP));
        }
    }
}

/// The place of the stage named `name`.
pub(super) fn position(frame: &FrameDesc, name: &str) -> Option<usize> {
    frame.stages.iter().position(|stage| stage.name == name)
}

/// Just after what lights the scene: the shield, else the camo, else the
/// transparents (else the end).
pub(super) fn after_scene(frame: &FrameDesc) -> usize {
    ["reach object shield", "reach object camo", "transparents"].iter().find_map(|name| position(frame, name)).map_or(frame.stages.len(), |at| at + 1)
}

/// Where `Rest`'s last sprites end: after the cheap particles, the
/// antennas, the particles, or [`after_scene`].
pub(super) fn after_sprites(frame: &FrameDesc) -> usize {
    [CHEAP_STAGE, ANTENNAS_STAGE, PARTICLES_STAGE].iter().find_map(|name| position(frame, name)).map_or_else(|| after_scene(frame), |at| at + 1)
}

/// `desc` at `target`'s slot of `frame`'s targets: 1×1 stand-ins up to
/// it, and in place of a stand-in already there (the Reach object frame's
/// own stages keep their slots fixed: `object_features::CAMO_BEHIND` is
/// `Frame(12)`, the post stages 13 to 15, the flares' result 16).
pub(super) fn put_target(frame: &mut FrameDesc, target: TargetRef, desc: blam_render::render::TargetDesc) {
    let TargetRef::Frame(index) = target else { panic!("{target:?} is not one of the frame's own targets") };
    let index = index as usize;
    while frame.targets.len() < index {
        frame.targets.push(blam_render::render::TargetDesc { name: "unused", format: wgpu::TextureFormat::Rgba8Unorm, size: Some([1, 1]) });
    }
    if frame.targets.len() == index {
        frame.targets.push(desc);
    } else {
        frame.targets[index] = desc;
    }
}

/// A sprite stage: `entry`'s parts far to near into the accumulation, the
/// depth attached read only (tested, and read by the fade).
pub fn sprite_stage(name: &'static str, entry: EntryName) -> StageDesc {
    StageDesc {
        name,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: SPRITE_TAGS, pass: PassFilter::Transparent },
        entry,
        order: DrawOrder::BackToFront,
        depth_read_only: true,
        ..StageDesc::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("the WGSL validates");
    }

    /// Both programs parse and validate.
    #[test]
    fn the_sprite_programs_validate() {
        validate(QUAD_WGSL);
        validate(CHEAP_WGSL);
        // The control: a broken source is refused.
        assert!(naga::front::wgsl::parse_str(&QUAD_WGSL.replace("fn fs_quad", "fn fs_quad(")).is_err());
    }

    /// A quad's six records are its strip's two triangles in order, each
    /// carrying the colour, the disc and the fade; a plain quad's disc and
    /// fade are 0 (the control).
    #[test]
    fn quad_records_carry_the_disc_and_the_fade() {
        let corners = [[0.0, 0.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.0, 0.0, 1.0], [1.0, 0.0, 1.0, 1.0, 1.0]];
        let mut out = Vec::new();
        quad_records(&corners, [0.5, 0.25, 1.0, 0.75], [1.5, 2.0], 0.25, &mut out);
        assert_eq!(out.len(), 6 * QUAD_RECORD_FLOATS);
        let xs: Vec<f32> = out.chunks(QUAD_RECORD_FLOATS).map(|record| record[0]).collect();
        let zs: Vec<f32> = out.chunks(QUAD_RECORD_FLOATS).map(|record| record[2]).collect();
        assert_eq!(xs, [0.0, 1.0, 0.0, 0.0, 1.0, 1.0]);
        assert_eq!(zs, [0.0, 0.0, 1.0, 1.0, 0.0, 1.0]);
        let first = &out[..QUAD_RECORD_FLOATS];
        assert_eq!(&first[4..8], &[0.0, 0.0, 1.5, 2.0], "map coordinates, the disc");
        assert_eq!(&first[8..12], &[0.5, 0.25, 1.0, 0.75]);
        assert_eq!(first[12], 0.25, "the fade");
        let mut plain = Vec::new();
        quad_records(&corners, [1.0; 4], [0.0; 2], 0.0, &mut plain);
        assert_eq!((plain[6], plain[12]), (0.0, 0.0));
        assert_ne!(plain, out);
    }

    /// The states: an additive volume keeps the target's alpha, an alpha
    /// blended one writes it; both tested, not written, both faces. A spring
    /// antenna's blend is gen3's alpha blend; one without a spring adds alpha
    /// by ONE (the control: the two differ). The cheap particles are
    /// premultiplied with every channel written.
    #[test]
    fn states_follow_the_gl_draws() {
        let additive = quad_state(VOLUME_ENTRY, QuadBlend::Gen3(Gen3Blend::Additive));
        let alpha = quad_state(VOLUME_ENTRY, QuadBlend::Gen3(Gen3Blend::AlphaBlend));
        assert_eq!(additive.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_eq!(alpha.write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        for state in [&additive, &alpha] {
            assert!(!state.depth_write);
            assert_eq!(state.depth_compare, CompareKey::new(wgpu::CompareFunction::GreaterEqual));
            assert_eq!(state.cull, CullKey::NONE);
        }
        let antenna = quad_state(ANTENNAS, QuadBlend::Antenna);
        assert_ne!(antenna.blend[0], alpha.blend[0], "an antenna without a spring adds alpha by ONE");
        assert_eq!(antenna.write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        let cheap = cheap_state();
        let premultiplied = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
        assert_eq!(cheap.blend[0], BlendKey::new(Some(wgpu::BlendState { color: premultiplied, alpha: premultiplied })));
        assert_eq!(cheap.write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        assert!(!cheap.depth_write);
    }

    /// The render texture goes up level by level, its layers together; a
    /// level short of its size is refused (the GL's upload fails too).
    #[test]
    fn the_cheap_render_texture_goes_up_level_major() {
        let render = CheapRenderTexture { width: 4, height: 2, layers: 3, levels: vec![blam_sim::bitmaps::bitmap_texels::Texels::shared(vec![7; 4 * 2 * 3 * 4]), blam_sim::bitmaps::bitmap_texels::Texels::shared(vec![9; 2 * 3 * 4])], blocks: None };
        let Ok(OwnedTexture::Raw { kind, width, height, mips, order, bytes, format }) = cheap_texture_bytes(&render) else { panic!("a raw texture") };
        assert_eq!((kind, width, height, mips, order, format), (TextureKind::D2Array(3), 4, 2, 2, SubresourceOrder::LevelMajor, wgpu::TextureFormat::Rgba8Unorm));
        assert_eq!(bytes.len(), 96 + 24);
        assert_eq!((bytes[95], bytes[96]), (7, 9));
        let short = CheapRenderTexture { levels: vec![blam_sim::bitmaps::bitmap_texels::Texels::shared(vec![0; 10])], ..render };
        assert!(cheap_texture_bytes(&short).is_err());
    }

    /// A part answers only its entry, binds the map and the depth, and draws
    /// nothing until it has records; its records stop at its room.
    #[test]
    fn a_quad_part_draws_its_records() {
        let part = QuadPart::new(ANTENNAS, QuadBlend::Antenna, MaterialTexture::frame(TargetRef::Hdr, SamplerState::point_clamp()), SortLayer::NORMAL, 1);
        assert!(part.pass(ANTENNAS, VertexKind::World).is_some());
        assert!(part.pass(CHEAP, VertexKind::World).is_none(), "the control: another entry");
        let quad = AntennaQuad { corners: [[0.0; 5]; 4], color: [1.0; 4] };
        assert!(part.set(&[quad, quad], [0.0; 2], 0.0), "quads to draw");
        let bytes = part.records.lock().unwrap().bytes.len();
        assert_eq!(bytes, 6 * QUAD_RECORD_FLOATS * 4, "one quad of room");
        // No quads: nothing to draw (its binding would hold no whole record).
        assert!(!part.set(&[], [0.0; 2], 0.0));
        assert!(part.records.lock().unwrap().bytes.is_empty());
        assert!(part.set(&[quad], [0.0; 2], 0.0));
        part.clear();
        assert!(part.records.lock().unwrap().bytes.is_empty());
    }

    /// The stages: the particle stage added after the transparents where the
    /// strips need one, the antennas and cheap particles after it; with a
    /// particle stage already there, they follow it. Volumes add no stage:
    /// they make the transparents' depth read only.
    #[test]
    fn the_sprite_stages_follow_the_particles() {
        let stage = |name| StageDesc { name, ..StageDesc::default() };
        let names = |frame: &FrameDesc| frame.stages.iter().map(|stage| stage.name).collect::<Vec<_>>();
        let sprites = ReachObjectSprites {
            volumes: vec![(0, Arc::new(QuadPart::new(VOLUME_ENTRY, QuadBlend::Gen3(Gen3Blend::Additive), MaterialTexture::frame(TargetRef::Hdr, SamplerState::point_clamp()), SortLayer::NORMAL, 1)), 0)],
            antennas: vec![(0, Arc::new(QuadPart::new(ANTENNAS, QuadBlend::Antenna, MaterialTexture::frame(TargetRef::Hdr, SamplerState::point_clamp()), SortLayer::NORMAL, 1)), 1)],
            strips: None,
            cheap: None,
            simulations: Mutex::new(SpriteSimulations::default()),
            visible: Mutex::new(Vec::new()),
            notes: Vec::new(),
        };
        let mut frame = FrameDesc { stages: vec![stage("albedo"), stage("transparents"), stage("composite")], ..FrameDesc::default() };
        sprites.insert_stages(&mut frame);
        assert_eq!(names(&frame), ["albedo", "transparents", ANTENNAS_STAGE, "composite"], "volumes add no particle stage");
        assert!(frame.stages[1].depth_read_only, "the volumes sample the transparents' depth");
        assert!(!frame.stages[0].depth_read_only, "the control: the albedo keeps writing it");
        assert_eq!(after_sprites(&frame), 3);
        let mut with = FrameDesc { stages: vec![stage("transparents"), stage("reach object shield"), stage("particles"), stage("composite")], ..FrameDesc::default() };
        sprites.insert_stages(&mut with);
        assert_eq!(names(&with), ["transparents", "reach object shield", "particles", ANTENNAS_STAGE, "composite"], "the control: no second particle stage");
        let antenna_stage = sprite_stage(ANTENNAS_STAGE, ANTENNAS);
        assert!(antenna_stage.depth_read_only);
        assert_eq!(antenna_stage.targets.color, [TargetRef::Hdr]);
    }
}

/// The sprite gates (macOS, the GL oracle): each kind against the GL
/// preview's sprite pass on kit objects that show it, every other sprite
/// kind and the particle systems left out of both sides. Controls: the
/// camera turned 0.3 rad must fail, and the object without the kind must
/// match the GL picture with it on under half the pixels the kind changes.
#[cfg(all(test, target_os = "macos"))]
pub(super) mod gate {
    use super::*;
    use blam_sim::models::model_features::paths::{ANTENNAS as ANTENNA_PATH, GEN3_CHEAP_EMITTERS, GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_SCREEN_EFFECTS, GEN3_STRIPS, PARTICLES};
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::DepthConvention;
    use crate::app::model_preview::next::effects::flare_resolve::FlareResolver;
    use crate::app::model_preview::next::games::reach::object_features::{ObjectFeatureSwitches, ReachObjectFeatures};
    use crate::app::model_preview::next::games::reach::object_flares::ReachObjectFlares;
    use crate::app::model_preview::next::games::reach::object_frame::{ReachCompositeSettings, reach_object_scene};
    use crate::app::model_preview::next::games::reach::shaders::ReachShaders;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::device;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::harness::shot::Shot as Picture;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::FrameStats;
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    pub const DRAWN_MATCH: f64 = 0.98;
    pub const TOLERANCE: f32 = 1.5 / 255.0;
    pub const FEATURE_PIXELS: usize = 200;

    /// Every feature a sprite gate leaves out of both sides but its own.
    pub const LEFT_OUT: [&str; 9] = ["reach.lights", "reach.cheap_lights", PARTICLES, GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_CHEAP_EMITTERS, GEN3_STRIPS, ANTENNA_PATH, GEN3_SCREEN_EFFECTS];

    pub fn matches(a: &[u8], b: &[u8]) -> bool {
        a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE)
    }

    /// The share of the pixels either picture draws (off the background)
    /// that match.
    pub fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> f64 {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0usize, 0usize);
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                matched += usize::from(matches(a, b));
            }
        }
        matched as f64 / union.max(1) as f64
    }

    /// The pixels where `on` and `off` differ, and of them how many `ours`
    /// matches `on` at.
    pub fn feature_match(on: &[u8], off: &[u8], ours: &[u8]) -> (usize, usize) {
        let (mut changed, mut matched) = (0usize, 0usize);
        for ((a, b), c) in on.as_chunks::<4>().0.iter().zip(off.as_chunks::<4>().0.iter()).zip(ours.as_chunks::<4>().0.iter()) {
            if !matches(a, b) {
                changed += 1;
                matched += usize::from(matches(a, c));
            }
        }
        (changed, matched)
    }

    /// One side of a miss split: the pixels missed on colour, those missed
    /// on alpha alone, and the colour misses' mean step (ours − GL) per
    /// channel, in 8-bit steps.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Misses {
        pub colour: usize,
        pub alpha_only: usize,
        pub step: [f64; 3],
    }

    /// Where ours with the feature misses the GL picture with it [F6-RELV]:
    /// on the pixels the GL feature changes (`gl_on` against `gl_off`) and
    /// off them, and how many of the feature's misses the base already
    /// misses there (`gl_off` against ours `without`), so a miss the object
    /// under the feature carries is told from the feature's own.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct MissSplit {
        pub feature: Misses,
        pub rest: Misses,
        /// Feature pixels missed where the base misses too.
        pub inherited: usize,
    }

    pub fn miss_split(gl_on: &[u8], gl_off: &[u8], with: &[u8], without: &[u8]) -> MissSplit {
        let mut split = MissSplit::default();
        let (mut feature_sum, mut rest_sum) = ([0f64; 3], [0f64; 3]);
        let pixels = gl_on.as_chunks::<4>().0.iter().zip(gl_off.as_chunks::<4>().0).zip(with.as_chunks::<4>().0).zip(without.as_chunks::<4>().0);
        for (((on, off), ours), base) in pixels {
            if matches(on, ours) {
                continue;
            }
            let in_feature = !matches(on, off);
            if in_feature && !matches(off, base) {
                split.inherited += 1;
            }
            let (side, sum) = if in_feature { (&mut split.feature, &mut feature_sum) } else { (&mut split.rest, &mut rest_sum) };
            if matches(&on[..3], &ours[..3]) {
                side.alpha_only += 1;
                continue;
            }
            side.colour += 1;
            for ((total, mine), theirs) in sum.iter_mut().zip(&ours[..3]).zip(&on[..3]) {
                *total += f64::from(*mine) - f64::from(*theirs);
            }
        }
        split.feature.step = feature_sum.map(|total| total / split.feature.colour.max(1) as f64);
        split.rest.step = rest_sum.map(|total| total / split.rest.colour.max(1) as f64);
        split
    }

    /// The materials of `frame` whose render method does not load: Ares
    /// `part_is_renderable` (H3 MCC 0x18069EB90) draws no part whose
    /// material's render method is NONE, which a missing tag leaves it.
    /// The Forge grav lift and teleporter name the kit's missing
    /// `mp_stunt_ramp\shaders\stunt_ramp_illum_light`; our scene leaves
    /// its batches out, while the GL preview draws them plain, so both sides
    /// leave them out here ([`ShotOptions::hidden`]) [F6-RELV]. A material
    /// with no shader named is not listed (`hidden` matches by suffix).
    pub fn unrenderable_materials(source: &crate::core::source::TagSource, frame: &ModelGpuFrame) -> Vec<String> {
        let reader = crate::app::model_preview::load::TagReader::new(source);
        frame
            .preview
            .materials
            .iter()
            .filter(|material| !material.shader_path.is_empty())
            .filter(|material| {
                let Some(extension) = blam_tags::paths::group_tag_to_extension(material.shader_group) else { return false };
                reader.load(&material.shader_path, extension, material.shader_group.to_be_bytes()).is_err()
            })
            .map(|material| material.shader_path.clone())
            .collect()
    }

    /// What one of our pictures is built with.
    #[derive(Debug, Clone, Copy)]
    pub struct Ours {
        pub switches: ObjectFeatureSwitches,
        pub sprites: SpriteKinds,
        pub flares: bool,
        pub post: bool,
        pub turned: bool,
    }

    /// The object drawn by the wgpu Reach frame with `ours`' parts, from
    /// `frame` (turned 0.3 rad when asked): the picture, the stats, the
    /// feature instances drawn, and notes. A frame with flares runs in two
    /// segments with the flare resolve between (as the host's
    /// `run_draw_frame`), each submitted on its own.
    pub fn ours(source: &crate::core::source::TagSource, gpu: &Gpu, frame: &ModelGpuFrame, ours: Ours) -> Result<(Vec<u8>, FrameStats, usize, Vec<String>), String> {
        let mut shaders = ReachShaders::new(source);
        let mut built = reach_object_scene(source, frame, &mut shaders, DepthConvention::GlFixup)?;
        let mut features = ReachObjectFeatures::build(&mut built, frame, ours.switches);
        // The features build, insert and bake their own post; without it
        // the frame draws none (a second post here would draw on both sides).
        if !ours.post {
            features.post = None;
        }
        // What the scene left out (a batch with no Reach material, say).
        let mut notes = built.notes.clone();
        let sprites = ReachObjectSprites::build(&mut built.scene, frame, ours.sprites, &mut notes);
        let flares = if ours.flares { ReachObjectFlares::build(&mut built.scene, frame, &mut notes) } else { None };
        let screen = Gen3ScreenSettings::default();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let composite = caches.shaders.register(features.composite_stage(&ReachCompositeSettings::from_screen(&screen)));
        let mut desc = features.frame(composite, frame.background);
        if let Some(sprites) = &sprites {
            sprites.insert_stages(&mut desc);
        }
        let flare_cut = flares.as_ref().map(|flares| flares.insert_stages(&mut desc));
        let mut shown = frame.clone();
        if ours.turned {
            shown.camera.yaw += 0.3;
        }
        features.bake(&built, &shown, SHOT_SIZE, &screen);
        let mut visible = features.visible();
        let before = visible.instances.len();
        if let Some(sprites) = &sprites {
            sprites.bake(&shown, 0.0);
            visible.instances.extend(sprites.instances());
            notes.push(format!("strip corners {}", sprites.strip_corners()));
        }
        if let Some(flares) = &flares {
            flares.bake(&shown, SHOT_SIZE);
            visible.instances.extend(flares.instances());
        }
        if let Some(post) = &features.post {
            notes.push(format!("frame-end screen shaders not drawn: {}", post.frame_end_shaders()));
        }
        let extra = visible.instances.len() - before;
        let view = View::of_orbit(&shown.camera, SHOT_SIZE);
        let resolve = flares.as_ref().zip(flare_cut).map(|(flares, cut)| (flares.patches(), flares.result_target(), cut));
        let (pixels, stats) = draw(gpu, &mut caches, &desc, &built.scene, &visible, &view, resolve.as_ref());
        Ok((pixels, stats, extra, notes))
    }

    /// The flare resolve a gate draw runs between segments: the patches,
    /// the result target and the stage it goes before.
    type GateResolve = (Vec<crate::app::model_preview::next::effects::flare_resolve::FlarePatch>, TargetRef, usize);

    /// `desc` drawn until its pipelines settle; with `resolve` (the patches,
    /// the result target, the stage it goes before) in two segments.
    pub fn draw(
        gpu: &Gpu,
        caches: &mut ResourceCaches,
        desc: &FrameDesc,
        scene: &Scene,
        visible: &VisibleSet,
        view: &View,
        resolve: Option<&GateResolve>,
    ) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let resolver = resolve.map(|_| FlareResolver::new(gpu).expect("the flare resolve builds"));
        let mut last = None;
        for _ in 0..8 {
            let shot = match (resolve, &resolver) {
                (Some((patches, target, cut)), Some(resolver)) => {
                    let cut = (*cut).min(desc.stages.len());
                    let first = FrameDesc { targets: desc.targets.clone(), stages: desc.stages[..cut].to_vec(), shaders: desc.shaders.clone() };
                    let rest = FrameDesc { targets: desc.targets.clone(), stages: desc.stages[cut..].to_vec(), shaders: desc.shaders.clone() };
                    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("reach sprites gate") });
                    let mut stats = run_frame(gpu, &first, scene, visible, caches, view, &mut encoder, &targets);
                    gpu.queue.submit([encoder.finish()]);
                    let TargetRef::Frame(index) = *target else { panic!("the result target is a frame target") };
                    let target_desc = &desc.targets[index as usize];
                    let nth = desc.target_ordinals(SHOT_SIZE)[index as usize];
                    let out = caches.meshes.frame.target_nth(gpu, target_desc.format, target_desc.size_at(SHOT_SIZE), nth);
                    let shot = shoot_into(gpu, &targets, |encoder| {
                        let out_view = out.texture.create_view(&wgpu::TextureViewDescriptor::default());
                        resolver.encode(gpu, encoder, &targets.depth.texture, view.depth, patches, &out_view);
                        run_frame(gpu, &rest, scene, visible, caches, view, encoder, &targets)
                    });
                    let Picture { ldr, stats: rest_stats, .. } = shot;
                    stats.draws += rest_stats.draws;
                    stats.draws_waiting += rest_stats.draws_waiting;
                    stats.pipelines_failed += rest_stats.pipelines_failed;
                    stats.layout_mismatches += rest_stats.layout_mismatches;
                    stats.errors.extend(rest_stats.errors);
                    (ldr, stats)
                }
                _ => {
                    let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
                    (shot.ldr, shot.stats)
                }
            };
            let settled = shot.1.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some(shot);
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    /// One gated case: a kit object, its kind, the GL path the feature is,
    /// and the scales forced on.
    pub struct Case {
        pub model: &'static str,
        pub kind: &'static str,
        pub forced: &'static [(&'static str, f32)],
        /// The shot's time; none keeps the harness's.
        pub time: Option<f32>,
        /// The point the camera orbits and the eye's distance from it in
        /// world units; none keeps the preview's fit. An effect scenery's
        /// model is the 1 cm `fx_anchor`, whose fit puts the eye inside the
        /// effect and its depth window (scaled by the fit) clips what lies
        /// a few units out: the switch round's beams filled the screen (the
        /// turned control matched) or showed nothing, its sparks nothing.
        /// Off the vertical axis, so the turned control's yaw moves what
        /// lies along it (a skyward beam would stay put).
        pub framed: Option<([f32; 3], f32)>,
    }

    /// The effect sceneries' framing ([`Case::framed`]): the eye eight units
    /// from a point a unit up and off the vertical axis through the object
    /// (`next::effects::gate`'s distance, as
    /// `reach_object_particles_match_the_gl_preview` frames).
    pub const EFFECT_FRAMING: Option<([f32; 3], f32)> = Some(([1.0, 1.0, 1.0], 8.0));

    /// `feature` (a `LEFT_OUT` path) gated on `cases`: the GL preview with it
    /// against without, ours built by `parts` from the frame with it, and
    /// from the frame without it (the control). Panics with the failures.
    pub fn gate(name: &str, feature: &str, cases: &[Case], parts: impl Fn(bool) -> Ours) {
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for case in cases {
            let shot = Shot { model: case.model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(case.kind.to_owned()) };
            let mut off = ShotOptions::new(GameId::HaloReach);
            off.no_prt = true;
            if let Some(time) = case.time {
                off.time = time;
            }
            off.dropped = LEFT_OUT.iter().map(|path| (*path).to_owned()).collect();
            off.forced = case.forced.iter().map(|(name, value)| ((*name).to_owned(), *value)).collect();
            let probe = shot_frame(&source, &shot, &off);
            off.hidden = unrenderable_materials(&source, &probe.frame);
            if !off.hidden.is_empty() {
                eprintln!("NOTE {name} {}: left out of both sides, their render method missing: {:?}", case.model, off.hidden);
            }
            if let Some((focus, eye)) = case.framed {
                use crate::app::model_preview::common::camera::{PERSPECTIVE_FOV_Y, preview_center_radius};
                let (_, radius) = preview_center_radius(&probe.frame.preview);
                let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
                off.scale = Some(fit / eye);
                off.focus = Some(focus);
                eprintln!("NOTE {name} {}: the eye {eye} units from {focus:?} (scale {:.3})", case.model, fit / eye);
            }
            let mut on = off.clone();
            on.dropped.retain(|path| path != feature);
            let with_frame = shot_frame(&source, &shot, &on).frame;
            let without_frame = shot_frame(&source, &shot, &off).frame;
            let (with, stats, extra, notes) = match ours(&source, gpu, &with_frame, parts(false)) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{}: the scene did not build: {why}", case.model));
                    continue;
                }
            };
            let Ok((without, _, _, _)) = ours(&source, gpu, &without_frame, parts(false)) else { continue };
            let (golden_on, golden_off) = (golden_pixels(name, &shot, &on, &with), golden_pixels(name, &shot, &off, &without));
            let (gl_on, gl_off) = (&golden_on, &golden_off);
            let Ok((turned, _, _, _)) = ours(&source, gpu, &with_frame, parts(true)) else { continue };
            let background = with_frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(gl_on, &with, background);
            let turned_drawn = drawn_match(gl_on, &turned, background);
            let (changed, off_matched) = feature_match(gl_on, gl_off, &without);
            let (_, on_matched) = feature_match(gl_on, gl_off, &with);
            let base = drawn_match(gl_off, &without, background);
            let split = miss_split(gl_on, gl_off, &with, &without);
            eprintln!(
                "NOTE {name} {}: {extra} feature instances; {} draws, {} failed, {} parts without pass, errors {:?}; drawn match {:.2}% (base without the feature {:.2}%); feature pixels {changed}: on matches {on_matched}, off matches {off_matched}; turned {:.2}%; {}",
                case.model,
                stats.draws,
                stats.pipelines_failed,
                stats.parts_without_pass,
                stats.errors,
                100.0 * drawn,
                100.0 * base,
                100.0 * turned_drawn,
                notes.join("; ")
            );
            let step = |misses: &Misses| format!("{} on colour (mean ours−GL [{:.2}, {:.2}, {:.2}] steps), {} on alpha alone", misses.colour, misses.step[0], misses.step[1], misses.step[2], misses.alpha_only);
            eprintln!(
                "NOTE {name} {}: misses on the feature's pixels: {}, {} of them where the base misses too; elsewhere: {}",
                case.model,
                step(&split.feature),
                split.inherited,
                step(&split.rest)
            );
            if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{}: {} draws, {} pipelines failed: {:?}", case.model, stats.draws, stats.pipelines_failed, stats.errors));
            }
            if changed < FEATURE_PIXELS {
                eprintln!("NOTE {name} {}: the GL preview's {feature} changes only {changed} pixels: not shown by this object", case.model);
                continue;
            }
            gated += 1;
            if drawn < DRAWN_MATCH {
                failures.push(format!("{}: {:.2}% of drawn pixels match, under {:.0}%", case.model, 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{}: the turned control matched {:.2}%", case.model, 100.0 * turned_drawn));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{}: without {feature} {off_matched} of the {changed} pixels it changes still match: the gate cannot see it", case.model));
            }
        }
        if gated == 0 {
            failures.push(format!("no kit object shows {feature} in the GL preview: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The split counts each miss once, on its side: a feature pixel missed
    /// on colour (its mean step signed ours − GL), one where the base misses
    /// too (inherited), one missed on alpha alone, and a miss off the
    /// feature. The controls: a pixel ours matches counts nowhere, and a
    /// feature miss over a matching base is not inherited.
    #[test]
    fn the_miss_split_tells_the_features_misses_from_the_bases() {
        let pixels = |list: &[[u8; 4]]| list.concat();
        // Pixel 0: matched. 1: feature, colour miss over a good base.
        // 2: feature, colour miss over a missed base. 3: feature, alpha
        // alone. 4: off the feature, colour miss.
        let gl_on = pixels(&[[10, 10, 10, 255], [100, 100, 100, 255], [100, 100, 100, 255], [100, 100, 100, 255], [50, 50, 50, 255]]);
        let gl_off = pixels(&[[10, 10, 10, 255], [20, 20, 20, 255], [20, 20, 20, 255], [20, 20, 20, 255], [50, 50, 50, 255]]);
        let with = pixels(&[[10, 10, 10, 255], [104, 100, 98, 255], [96, 100, 100, 255], [100, 100, 100, 200], [60, 50, 50, 255]]);
        let without = pixels(&[[10, 10, 10, 255], [20, 20, 20, 255], [30, 20, 20, 255], [20, 20, 20, 255], [60, 50, 50, 255]]);
        let split = miss_split(&gl_on, &gl_off, &with, &without);
        assert_eq!(split.feature, Misses { colour: 2, alpha_only: 1, step: [0.0, 0.0, -1.0] });
        assert_eq!(split.inherited, 1, "only pixel 2's base misses");
        assert_eq!(split.rest, Misses { colour: 1, alpha_only: 0, step: [10.0, 0.0, 0.0] });
        // The control: ours matching everywhere counts nothing.
        assert_eq!(miss_split(&gl_on, &gl_off, &gl_on, &gl_off), MissSplit::default());
    }

    fn sprites_of(kinds: SpriteKinds) -> impl Fn(bool) -> Ours {
        move |turned| Ours { switches: ObjectFeatureSwitches::default(), sprites: kinds, flares: false, post: false, turned }
    }

    /// The warthog's and the scorpion's antennas (`warthog_antenna`,
    /// `scorpion_antenna_*`), on their springs at the shot's time.
    #[test]
    fn reach_object_antennas_match_the_gl_preview() {
        let cases = [
            Case { model: "objects\\vehicles\\human\\warthog\\warthog", kind: "vehicle", forced: &[], time: None, framed: None },
            Case { model: "objects\\vehicles\\human\\scorpion\\scorpion", kind: "vehicle", forced: &[], time: None, framed: None },
        ];
        gate("reach_object_antennas_match_the_gl_preview", ANTENNA_PATH, &cases, sprites_of(SpriteKinds { antennas: true, ..SpriteKinds::NONE }));
    }

    /// Light volumes: the warthog's headlight beams with `driver_seat_power`
    /// on, the Forge grav lift's, and the teleporter's with
    /// `teleporter_active` (a Forge import the preview never sets) on. The
    /// teleporter's effect attachment is `force always on`, but that only
    /// keeps the effect from being deleted: `effect_update_object` (360
    /// tag_debug 0x82EB3128) stops it while its primary scale is off, and a
    /// stopped effect's volumes do not render, so at 0 neither side draws
    /// them (F7-FORCE; F6-RELV had drawn them).
    #[test]
    fn reach_object_light_volumes_match_the_gl_preview() {
        let cases = [
            Case { model: "objects\\vehicles\\human\\warthog\\warthog", kind: "vehicle", forced: &[("driver_seat_power", 1.0)], time: None, framed: None },
            Case { model: "objects\\levels\\forge\\ff_grav_lift\\ff_grav_lift", kind: "crate", forced: &[], time: Some(2.0), framed: None },
            Case { model: "objects\\levels\\forge\\ff_teleporter_sender\\ff_teleporter_sender", kind: "crate", forced: &[("teleporter_active", 1.0)], time: Some(2.0), framed: None },
        ];
        gate("reach_object_light_volumes_match_the_gl_preview", GEN3_LIGHT_VOLUMES, &cases, sprites_of(SpriteKinds { volumes: true, ..SpriteKinds::NONE }));
    }

    /// Beams on effect scenery (a still's contrails draw nothing on either
    /// side; the beams draw whole), framed from outside ([`EFFECT_FRAMING`]).
    #[test]
    fn reach_object_strips_match_the_gl_preview() {
        let cases = [
            Case { model: "levels\\dlc\\cex_hangemhigh\\fx\\ca_heh_beam", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: EFFECT_FRAMING },
            Case { model: "levels\\dlc\\cex_beaver_creek\\fx\\laser_emitter_skyward", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: EFFECT_FRAMING },
            Case { model: "levels\\dlc\\cex_beaver_creek\\fx\\laser_emitter", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: EFFECT_FRAMING },
        ];
        gate("reach_object_strips_match_the_gl_preview", GEN3_STRIPS, &cases, sprites_of(SpriteKinds { strips: true, ..SpriteKinds::NONE }));
    }

    /// Cheap particles on effect scenery whose effects emit them, framed
    /// from outside ([`EFFECT_FRAMING`]): m52's electrical fire (its
    /// `electrical_sparks` emitter runs 0.1 s from the start, in parallel,
    /// its sparks live 1.5 to 4 s at 20 units a second), m45's huge space
    /// junk (`space_debris_huge`, 100 s, chips living 8 to 10 s). Every kit
    /// effect scenery with a model whose own effect carries a
    /// `cheap_particle_emitter` (found by `blam-tag-shell deps` over the
    /// 492 of them) is one of these, `invasion_bomb_exp` or
    /// `sparks_electrical_medium` (random delay of 1 to 5 s). The switch
    /// round's `small_fire_drips` has no model (`object/model` none): the
    /// shot cannot load it.
    #[test]
    fn reach_object_cheap_particles_match_the_gl_preview() {
        let cases = [
            // 7 s: the effect's event times are rolled as the game rolls
            // them (MCC haloreach.dll 0x18011ED10), so its sparks burst at
            // about 6.6 s and are all dead by 2 s (REACH-SPARKS; pinned by
            // `particles::cheap::tests::kit_the_cheap_particle_gate_time_has_electrical_sparks_in_flight`).
            Case { model: "levels\\solo\\m52\\fx\\city_damage_fx\\building_electrical_fire", kind: "effect_scenery", forced: &[], time: Some(7.0), framed: EFFECT_FRAMING },
            Case { model: "levels\\solo\\m45\\fx\\space_junk_huge", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: EFFECT_FRAMING },
        ];
        gate("reach_object_cheap_particles_match_the_gl_preview", GEN3_CHEAP_EMITTERS, &cases, sprites_of(SpriteKinds { cheap: true, ..SpriteKinds::NONE }));
    }
}
