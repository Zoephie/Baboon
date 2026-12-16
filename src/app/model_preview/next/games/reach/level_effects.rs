//! Reach's light volumes and beams on a level's objects (RH-FX).
//!
//! FX-AUDIT found Halo 3's levels drew only the particle systems of each
//! started effect (`next::games::halo3::level_volumes`); Reach's did the
//! same. `event_generate_part` makes a `ltvl` and a `beam` part of every
//! effect an object starts, as it makes the particle systems, and
//! `c_light_volume::submit` / `c_beam::submit` queue them on the same
//! `c_transparency_renderer` as the particles (`effects::sorted`). Census
//! (every Reach MCC level, `rh-fx/census.py`): see the RH-FX report.
//!
//! - **What.** Each started attachment's volumes and beams as the object
//!   preview reads them, at the placement
//!   ([`EffectSceneryLoader::effect_parts`](crate::app::model_preview::next::effects::scenery::EffectSceneryLoader::effect_parts)).
//! - **Light volumes** (`shaders\lights\light_volume.hlsl_include`, the
//!   kit's source). The profiles are worked on the CPU per view as the
//!   object view works them (`Gen3LightVolumeAt::quads`: the view taken into
//!   the object's space, the profiles built there, their corners carried to
//!   the world), their colour `STATE.m_color * STATE.m_intensity` at the
//!   view's `V_ILLUM_EXPOSURE` unless the blend multiplies (`profile_color`,
//!   from the view's stops), alpha by the brightness ratio over the
//!   overdraw. The vertex stage fogs each profile where `fog` is `on`:
//!   `compute_scattering(Camera_Position, STATE.m_position)` at the
//!   profile's centre (the quad's middle: the billboard is centred on it),
//!   `m_color.xyz *= extinction`, `m_color_add = inscatter * v_exposure.x`,
//!   through the level's fog table (`ReachParticleFog`, the particles').
//!   The pixel stage is `default_ps`: `sample_diffuse` (the map, or the
//!   `circular` disc `pow(saturate(c − c·|2uv − 1|²), falloff)`), alpha by
//!   `compute_depth_fade` (`saturate((scene − depth) / depth_fade_range)`),
//!   times the colour; then a multiply lerps from white by alpha, any other
//!   blend premultiplies, writes alpha 1 and adds `m_color_add`. Blended by
//!   the volume's mode, depth tested and not written, both faces.
//! - **Beams** (`effects\beam.hlsl_include`). `Gen3StripAt`'s beam vertices
//!   from the view in the object's space, carried to the world, through the
//!   particle program ([`ParticleMaterial`]): their colour already stands at
//!   the view's exposure (`particle_exposure`'s Reach rule: `V_ILLUM_EXPOSURE`
//!   for the self-illuminating blends, `v_exposure.x` for the rest, none for
//!   a multiply; l.270–280), and the program fogs each vertex at its world
//!   place where the look's `fog` is `on` (l.281–289), reading the fog table.
//! - **Order.** Each part one placeholder instance tagged `PARTICLES`,
//!   answering the particle entry, sorting from its place in the world by its
//!   sort layer (a beam pulled nearer by its sort bias): the compose puts them
//!   in the sorted transparents with the particles (`sort_effects`).
//!
//! Contrails on a still object draw nothing (no history: the strips
//! module's doc), so none is read; Reach's area screen effects (`sefc`) are
//! not applied in a level (the level frame has no screen-effect stage).

use crate::app::model_preview::h4::effects::light_volumes::H4LightVolume as _;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::effects::strips::Gen3StripField;
use blam_sim::render::render_blend::Gen3Blend;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::effects::PARTICLE_ENTRY;
use crate::app::model_preview::next::effects::layer::{add_part, placeholder_mesh};
use crate::app::model_preview::next::effects::material::{CornerFeed, MaterialFeed, ParticleMaterial, map_texture};
use crate::app::model_preview::next::effects::scenery::local_frame;
use crate::app::model_preview::next::effects::shader::{ReachParticleFog, depth_terms, pack_corners, particle_layout};
use blam_sim::render::render_view::view_frame_of;
use crate::app::model_preview::next::games::halo3::level_volumes::{LevelBeam, LevelPart, LevelVolume};
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::transform_point;
use blam_sim::math::bounds::transform_vector;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_sim::effects::particles::ParticleDraw;

use super::object_sprites::{QuadBlend, STRIP_CORNERS, quad_state};

/// Where a part's corners reach: anywhere (no bounds to cull by).
const REACH: f32 = 1.0e5;

/// Floats in one volume record ([`volume_records`]): four `vec4`s.
pub const VOLUME_RECORD_FLOATS: usize = 16;

/// The most profiles a volume's row holds (`MOST_PROFILES`), six corners
/// each.
const VOLUME_CORNERS: u32 = 128 * 6;

/// A quad's two triangles, wound as the object view's strip winds them.
const QUAD_TRIANGLES: [usize; 6] = [0, 1, 2, 2, 1, 3];

/// The volume program (module doc): `light_volume.hlsl`'s vertex colour and
/// fog, `default_ps`.
pub const VOLUME_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // x: 1 when the matrix writes OpenGL depth (apply the fix-up).
    params: vec4<f32>,
    // `depth_terms`: how a depth value turns back into a distance.
    depth: vec4<f32>,
    // the disc's centre offset (0: the map) and falloff, the depth fade's
    // range (0: none), 1 for a multiply.
    shape: vec4<f32>,
    // x: 1 when the volume fogs; y: `v_exposure.x`.
    fog_on: vec4<f32>,
    // `ReachParticleFog`: the table's LUT constants, then the fog light.
    fog: array<vec4<f32>, 7>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var map: texture_2d<f32>;
@group(1) @binding(1) var map_sampler: sampler;
@group(1) @binding(2) var scene_depth: texture_2d<f32>;
@group(1) @binding(4) var fog_table: texture_2d<f32>;
@group(1) @binding(5) var fog_sampler: sampler;

struct Record {
    position: vec4<f32>,
    // u, v.
    uv: vec4<f32>,
    color: vec4<f32>,
    // The profile's centre (`STATE.m_position`), which it fogs at.
    centre: vec4<f32>,
};
@group(2) @binding(0) var<storage, read> records: array<Record>;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) add: vec3<f32>,
};

// Reach's `get_atmosphere_fog_optimized_LUT` with its fog light
// (`shared\atmosphere_core.fx`, `atmosphere_lut.fx`): (inscatter, extinction).
// The particle program's `reach_particle_fog`.
fn reach_fog(world: vec3<f32>) -> vec4<f32> {
    let eye = draw.eye.xyz;
    var direction = world - eye;
    let distance = length(direction);
    direction = direction / max(distance, 1e-6);
    let lut0 = draw.fog[0];
    let lut1 = draw.fog[1];
    let lut2 = draw.fog[2];
    let z_geom = abs(world.z - eye.z) + 0.0001;
    let z_table = abs(clamp(world.z, lut0.z, lut0.w) - lut1.z) + 0.0001;
    let x = clamp(sqrt(distance * lut0.y * z_table / z_geom), 0.0, 1.0);
    let relative = max(world.z - lut0.z, 0.0001);
    let y = clamp(exp2(log2(relative) * lut2.x - lut2.y), 0.0, 1.0);
    var fog = textureSampleLevel(fog_table, fog_sampler, vec2<f32>(x, y), 0.0);
    fog = vec4<f32>(fog.rgb * fog.rgb, fog.a);
    let light0 = draw.fog[4];
    let light1 = draw.fog[5];
    let light2 = draw.fog[6];
    var scale = 1.0 - fog.a;
    scale = clamp((scale - light2.z) / (1.0 - light2.z), 0.0, 1.0);
    scale = pow(max(scale, 0.0000001), light2.y);
    let ratio = clamp(dot(direction, light0.xyz) * light0.w + light1.w, 0.0, 1.0);
    let light = light1.xyz * pow(ratio, light2.x);
    return vec4<f32>(fog.rgb + scale * light, fog.a);
}

@vertex
fn vs_volume(@location(0) unused: f32, @builtin(vertex_index) index: u32) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0) + vec4<f32>(unused * 0.0);
    out.uv = vec2<f32>(0.0);
    out.color = vec4<f32>(0.0);
    out.add = vec3<f32>(0.0);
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
    // `IF_CATEGORY_OPTION(fog, on)`: at the profile, not the corner.
    if (draw.fog_on.x > 0.5) {
        let fog = reach_fog(r.centre.xyz);
        out.color = vec4<f32>(out.color.rgb * fog.a, out.color.a);
        out.add = fog.rgb * draw.fog_on.y;
    }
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
fn fs_volume(i: VsOut) -> @location(0) vec4<f32> {
    // `sample_diffuse`.
    var texel = textureSample(map, map_sampler, i.uv);
    let centre = draw.shape.x;
    if (centre > 0.0) {
        let delta = 2.0 * i.uv - vec2<f32>(1.0);
        let disc = pow(clamp(centre - centre * dot(delta, delta), 0.0, 1.0), draw.shape.y);
        texel = vec4<f32>(vec3<f32>(disc), 1.0);
    }
    // `compute_depth_fade`.
    let range = draw.shape.z;
    if (range > 0.0) {
        let size = vec2<i32>(textureDimensions(scene_depth));
        let at = clamp(vec2<i32>(i.clip.xy), vec2<i32>(0), size - vec2<i32>(1));
        let scene = textureLoad(scene_depth, at, 0).r;
        let behind = view_depth(scene) - view_depth(i.clip.z);
        texel.a = texel.a * clamp(behind / range, 0.0, 1.0);
    }
    var blended = texel * i.color;
    if (draw.shape.w > 0.5) {
        blended = vec4<f32>(mix(vec3<f32>(1.0), blended.rgb, blended.a), blended.a);
    } else {
        blended = vec4<f32>(blended.rgb * blended.a + i.add, 1.0);
    }
    return blended;
}
"#;

fn volume_stage(entry: &str) -> ShaderStage {
    ShaderStage { label: "reach level light volumes", source: StageSource::Wgsl(Arc::from(VOLUME_WGSL)), entry: entry.to_owned() }
}

/// One profile quad's six records in the world: each corner of `corners`
/// (`[x, y, z, u, v]` in the object's space) carried by `to_world`, with
/// `color`, and the quad's centre (the profile's place) on each.
pub fn volume_records(corners: &[[f32; 5]; 4], color: [f32; 4], to_world: &[f32; 12], out: &mut Vec<f32>) {
    let world = corners.map(|[x, y, z, u, v]| {
        let [x, y, z] = transform_point(to_world, [x, y, z]);
        [x, y, z, u, v]
    });
    let centre: [f32; 3] = std::array::from_fn(|axis| world.iter().map(|corner| corner[axis]).sum::<f32>() * 0.25);
    for corner in QUAD_TRIANGLES {
        let [x, y, z, u, v] = world[corner];
        out.extend_from_slice(&[x, y, z, 1.0, u, v, 0.0, 0.0]);
        out.extend_from_slice(&color);
        out.extend_from_slice(&[centre[0], centre[1], centre[2], 0.0]);
    }
}

/// The volume's draw constants after the depth terms: its shape (`circular`'s
/// centre offset and falloff, the depth fade's range, the multiply), then
/// the fog where the volume's `fog` is on and the view has one.
pub fn volume_constants(circular: Option<[f32; 2]>, fade: Option<f32>, blend: Gen3Blend, fogs: bool, fog: Option<ReachParticleFog>) -> Vec<f32> {
    let [centre, falloff] = circular.unwrap_or([0.0; 2]);
    let mut out = vec![centre, falloff, fade.unwrap_or(0.0), f32::from(blend == Gen3Blend::Multiply)];
    let fog = fog.filter(|_| fogs);
    out.extend_from_slice(&[f32::from(fog.is_some()), fog.map_or(0.0, |fog| fog.exposure), 0.0, 0.0]);
    let lut = fog.map_or([[0.0; 4]; 4], |fog| fog.lut);
    let light = fog.map_or([[0.0; 4]; 3], |fog| fog.light);
    out.extend(lut.iter().chain(light.iter()).flatten());
    out
}

#[derive(Default)]
struct FeedState {
    view: Option<View>,
    /// The view's exposure in stops, which the parts' colours stand at.
    stops: f32,
    /// The view's fog (`ReachParticleFog`), which a fogging part reads.
    fog: Option<ReachParticleFog>,
    /// The level's live clock (`advance_level`), in place of each part's
    /// own still moment once it runs.
    time: Option<f32>,
    parts: Vec<StorageData>,
    drawn: Vec<usize>,
}

/// The parts' records (volumes) and corners (beams) for the views they are
/// drawn from.
pub struct ReachPartFeed {
    parts: Vec<LevelPart>,
    state: Mutex<FeedState>,
}

fn empty() -> StorageData {
    StorageData::new(Arc::from(Vec::new()))
}

impl ReachPartFeed {
    fn lock(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Draw at the view's exposure `stops` and through its `fog`, dropping
    /// what was kept when either changes.
    pub fn set_view_terms(&self, stops: f32, fog: Option<ReachParticleFog>) {
        let mut state = self.lock();
        if state.stops != stops || state.fog != fog {
            state.stops = stops;
            state.fog = fog;
            state.view = None;
        }
    }

    /// Draw at the level's clock `time`.
    pub fn advance_to(&self, time: f32) {
        let mut state = self.lock();
        if state.time != Some(time) {
            state.time = Some(time);
            state.view = None;
        }
    }

    /// What each part drew at its last view: a volume's records, a beam's
    /// corners.
    #[cfg(test)]
    pub fn drawn(&self) -> Vec<usize> {
        self.lock().drawn.clone()
    }

    fn refresh(&self, state: &mut FeedState, view: &View) {
        let same = state.view.as_ref().is_some_and(|last| View { size: [0, 0], ..*last } == View { size: [0, 0], ..*view });
        if same {
            return;
        }
        let (stops, time) = (state.stops, state.time);
        let built: Vec<(Vec<u8>, usize)> = self
            .parts
            .iter()
            .map(|part| match part {
                LevelPart::Volume(volume) => {
                    let floats = volume_floats(volume, view, stops, time.unwrap_or(volume.time));
                    let count = floats.len() / VOLUME_RECORD_FLOATS;
                    (floats.iter().flat_map(|value| value.to_le_bytes()).collect(), count)
                }
                LevelPart::Beam(beam) => {
                    let corners = beam_corners(beam, view, stops, time.unwrap_or(beam.time));
                    (pack_corners(&corners), corners.len())
                }
                // Halo 3's and ODST's projectile contrails only: `attach` keeps none.
                LevelPart::Contrail(_) => (Vec::new(), 0),
            })
            .collect();
        state.drawn = built.iter().map(|(_, count)| *count).collect();
        state.parts = built.into_iter().map(|(bytes, _)| StorageData::new(Arc::from(bytes))).collect();
        state.view = Some(*view);
    }
}

impl CornerFeed for ReachPartFeed {
    fn corners(&self, part: usize, view: &View) -> StorageData {
        let mut state = self.lock();
        self.refresh(&mut state, view);
        state.parts.get(part).cloned().unwrap_or_else(empty)
    }

    fn reach_fog(&self) -> Option<ReachParticleFog> {
        self.lock().fog
    }
}

/// A volume's records seen from `view` at `stops` (module doc); one
/// degenerate quad when it has none, so its binding holds a whole record.
fn volume_floats(volume: &LevelVolume, view: &View, stops: f32, time: f32) -> Vec<f32> {
    let local = local_frame(&volume.to_world, &view_frame_of(view));
    let quads = volume.at.quads(volume.values.as_deref(), None, &local, time, 0.0, stops);
    let mut floats = Vec::with_capacity(quads.len() * 6 * VOLUME_RECORD_FLOATS);
    for quad in quads.iter().take(VOLUME_CORNERS as usize / 6) {
        volume_records(&quad.corners, quad.color, &volume.to_world, &mut floats);
    }
    if floats.is_empty() {
        floats.resize(6 * VOLUME_RECORD_FLOATS, 0.0);
    }
    floats
}

/// A beam's triangles seen from `view` at `stops`, in the world (module doc).
fn beam_corners(beam: &LevelBeam, view: &View, stops: f32, time: f32) -> Vec<blam_sim::effects::particles::ParticleCorner> {
    let local = local_frame(&beam.to_world, &view_frame_of(view));
    let draw = ParticleDraw { values: beam.values.as_deref(), bones: None, view: &local, lighting: &beam.lighting, time, onset: 0.0, stops, diffuse: [0.0; 3] };
    // A beam is worked out whole: the field keeps nothing for it.
    let mut corners = Gen3StripField::default().vertices(0, &beam.strip, draw);
    corners.truncate(STRIP_CORNERS as usize);
    for corner in &mut corners {
        corner.place = transform_point(&beam.to_world, corner.place);
        corner.normal = normalize(transform_vector(&beam.to_world, corner.normal));
        corner.lean = corner.lean.map(|side| transform_vector(&beam.to_world, side));
    }
    corners
}

/// One light volume (module doc).
pub struct ReachVolumeMaterial {
    map: MaterialTexture,
    fog_table: MaterialTexture,
    state: PassState,
    sort_layer: SortLayer,
    circular: Option<[f32; 2]>,
    fade: Option<f32>,
    blend: Gen3Blend,
    fogs: bool,
    feed: Arc<ReachPartFeed>,
    part: usize,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl MaterialPasses for ReachVolumeMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == PARTICLE_ENTRY).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: particle_layout().id(), interface: None, state: self.state.clone() })
    }

    /// The map, the depth the fade reads, the fog table.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        if entry != PARTICLE_ENTRY {
            return Vec::new();
        }
        vec![self.map.clone(), MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()), self.fog_table.clone()]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != PARTICLE_ENTRY {
            return Vec::new();
        }
        let fog = self.feed.reach_fog();
        let mut floats = depth_terms(draw.view).to_vec();
        floats.extend(volume_constants(self.circular, self.fade, self.blend, self.fogs, fog));
        floats.iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        if entry != PARTICLE_ENTRY {
            return Vec::new();
        }
        vec![self.feed.corners(self.part, draw.view)]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        self.sort_layer
    }
}

/// `gen3_sort_layer`'s layer as the renderer's.
fn sort_layer_of(layer: blam_sim::render::render_quads::GlobalSortLayer) -> SortLayer {
    use blam_sim::render::render_quads::GlobalSortLayer;
    match layer {
        GlobalSortLayer::PrePass => SortLayer::PRE,
        GlobalSortLayer::PostPass => SortLayer::POST,
        _ => SortLayer::NORMAL,
    }
}

/// The fog table as the screen fog and the particles read it: linear,
/// clamped.
fn fog_table_texture(table: TargetRef) -> MaterialTexture {
    MaterialTexture::frame(table, SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] })
}

/// A level's light volumes and beams in its scene (module doc).
pub struct ReachLevelParts {
    pub feed: Arc<ReachPartFeed>,
    /// Each part's scene instance, in part order.
    pub instances: Vec<u32>,
    /// Each part's object (`Level::objects` index), in part order.
    pub objects: Vec<usize>,
    /// How many of them are volumes and beams.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub volumes: usize,
    #[allow(dead_code)]
    pub beams: usize,
    pub notes: Vec<String>,
}

impl ReachLevelParts {
    /// Each of `parts` (with its object) that draws as its own part of `scene` (a volume with a
    /// map or a disc, a beam), at `stops` until a view gives its own, the
    /// beams lit by their `lighting` and at the particles' `stops` for their
    /// constant light, fogging through `fog_table`; none when none draws.
    pub fn attach(parts: Vec<(usize, LevelPart)>, scene: &mut Scene, stops: f32, fog_table: TargetRef) -> Option<Self> {
        let mut notes = Vec::new();
        let (objects, kept): (Vec<usize>, Vec<LevelPart>) = parts
            .into_iter()
            .filter(|(_, part)| match part {
                // `draw_volume`: no map and no disc draws nothing.
                LevelPart::Volume(volume) => {
                    let draws = volume.at.bitmap().is_some() || volume.at.circular().is_some();
                    if !draws {
                        notes.push("light volume with no map and no disc: not drawn".to_owned());
                    }
                    draws && volume.at.h4_material().is_none()
                }
                LevelPart::Beam(_) => true,
                // The loader reads projectile parts for Halo 3 and ODST only.
                LevelPart::Contrail(_) => false,
            })
            .unzip();
        if kept.is_empty() {
            return None;
        }
        let mut made: Vec<(Arc<dyn MaterialPasses>, u32, [f32; 3])> = Vec::with_capacity(kept.len());
        let (mut volumes, mut beams) = (0, 0);
        let feed = Arc::new(ReachPartFeed { parts: kept, state: Mutex::new(FeedState { stops, ..FeedState::default() }) });
        for (part, held) in feed.parts.iter().enumerate() {
            match held {
                LevelPart::Volume(volume) => {
                    let at = &volume.at;
                    let material = ReachVolumeMaterial {
                        map: map_texture(at.bitmap(), at.sampler()),
                        fog_table: fog_table_texture(fog_table),
                        state: quad_state(PARTICLE_ENTRY, QuadBlend::Gen3(at.blend())),
                        sort_layer: sort_layer_of(at.sort_layer()),
                        circular: at.circular(),
                        fade: at.depth_fade(),
                        blend: at.blend(),
                        fogs: at.definition.fog,
                        feed: Arc::clone(&feed),
                        part,
                        vertex: volume_stage("vs_volume"),
                        fragment: volume_stage("fs_volume"),
                    };
                    made.push((Arc::new(material), VOLUME_CORNERS, volume.origin()));
                    volumes += 1;
                }
                LevelPart::Beam(beam) => {
                    // `add_element` takes the look's sort bias off its view depth.
                    let fed = MaterialFeed { feed: feed.clone(), part, sort_offset: -beam.strip.sort_bias() };
                    let material = ParticleMaterial::new(Arc::clone(beam.strip.shader_shared()), beam.lighting, stops, Some(TargetRef::Depth), fed).reading_fog_table(fog_table);
                    made.push((Arc::new(material), STRIP_CORNERS, beam.origin()));
                    beams += 1;
                }
                LevelPart::Contrail(_) => {}
            }
        }
        let mut instances = Vec::with_capacity(made.len());
        for (material, capacity, origin) in made {
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: material });
            let mesh = placeholder_mesh(capacity, id, origin, Aabb { min: [-REACH; 3], max: [REACH; 3] });
            instances.push(add_part(scene, mesh, None));
        }
        notes.push(format!("light volumes and beams: {volumes} volumes, {beams} beams"));
        Some(Self { feed, instances, objects, volumes, beams, notes })
    }

}


/// The lightprobe an object's attached effects light their particles by
/// (REACH-FX-AUDIT), as a set's ten lighting constants
/// ([`pack_probe_lighting`](blam_sim::render::render_exposure::pack_probe_lighting)).
/// `effect_lightprobe_update_from_effect` (the 360's 0x82ED2688) takes an
/// effect with an object, unless its definition is `force use own
/// lightprobe` (none at rest in the census), to the object's cached render
/// lighting (`object_update_cached_render_lighting`), whose sample
/// `effect_lightprobe_setup_lighting_constants` (0x82ED2E90) turns into the
/// particles' bright direction, bright, dark and ambient colours: here the
/// object's ultimate parent's sample from the assembly (its raw dual vMF
/// and analytical light; an omni light's "direction" is its position, taken
/// toward the object), as the object's own lighting reads it
/// (`render_objects_static_lighting_reach::level_object_lights`). `created` is the set's
/// `Level::objects` index; none where it has no sample.
pub fn effect_probe_lighting(
    objects: &crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects,
    assembly: &blam_sim::scenario::scenario_level_assembly_reach::ReachLevelAssembly,
    level: &blam_sim::scenario::scenario_zone_state::Level,
    created: Option<u32>,
) -> Option<[[f32; 4]; 10]> {
    let probe = effect_probe(objects, assembly, level, created?)?;
    Some(blam_sim::render::render_exposure::pack_probe_lighting(&probe))
}

/// [`effect_probe_lighting`]'s light itself, for the object `created`
/// (`Level::objects` index).
pub(in crate::app::model_preview) fn effect_probe(
    objects: &crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects,
    assembly: &blam_sim::scenario::scenario_level_assembly_reach::ReachLevelAssembly,
    level: &blam_sim::scenario::scenario_zone_state::Level,
    created: u32,
) -> Option<blam_sim::render::render_exposure::ProbeParticleLight> {
    use blam_sim::render::render_exposure::ProbeParticleLight;
    let object = objects.objects.iter().find(|object| object.created == created)?;
    let root = objects.objects.get(object.root as usize).map_or(object.created, |root| root.created);
    let sample = assembly.object_lights.get(root as usize)?;
    let (direction, colour) = match assembly.analytical_light(sample.analytical_light_index) {
        Some(light) if light.directional => (light.vector, light.colour),
        Some(light) => {
            let at = level
                .objects
                .get(root as usize)
                .and_then(|root| level.scenario.placements.get(root.placement as usize))
                .map_or([0.0; 3], |placement| [placement.position.x, placement.position.y, placement.position.z]);
            (normalize(std::array::from_fn(|k| light.vector[k] - at[k])), light.colour)
        }
        None => ([0.0, 0.0, 1.0], [0.0; 3]),
    };
    Some(ProbeParticleLight::of_sample(&sample.terms, direction, colour))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("the WGSL validates");
    }

    /// The volume program parses and validates (the control: a broken copy
    /// does not parse).
    #[test]
    fn the_reach_volume_program_validates() {
        validate(VOLUME_WGSL);
        assert!(naga::front::wgsl::parse_str(&VOLUME_WGSL.replace("fn fs_volume", "fn fs_volume(")).is_err());
    }

    /// A profile's records carry the profile's place, the quad's middle, on
    /// every corner, in the world (`compute_scattering(Camera_Position,
    /// STATE.m_position)` fogs there, not at the corner): a quad about the
    /// object's origin placed at (10, 20, 30) fogs at (10, 20, 30). Control:
    /// each corner's own place is elsewhere.
    #[test]
    fn a_volume_fogs_at_its_profile_not_its_corners() {
        let corners = [[-1.0, 0.0, -2.0, 0.0, 0.0], [1.0, 0.0, -2.0, 1.0, 0.0], [-1.0, 0.0, 2.0, 0.0, 1.0], [1.0, 0.0, 2.0, 1.0, 1.0]];
        let to_world = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, 20.0, 30.0];
        let mut out = Vec::new();
        volume_records(&corners, [0.5, 0.25, 1.0, 0.75], &to_world, &mut out);
        assert_eq!(out.len(), 6 * VOLUME_RECORD_FLOATS);
        for record in out.chunks(VOLUME_RECORD_FLOATS) {
            assert_eq!(&record[12..15], &[10.0, 20.0, 30.0], "the profile's place");
            assert_ne!(&record[0..3], &record[12..15], "control: a corner is not the profile");
            assert_eq!(&record[8..12], &[0.5, 0.25, 1.0, 0.75]);
        }
        // The two triangles as the object view's strip winds them: corner
        // 3 (u 1, v 1) is the last.
        assert_eq!(&out[5 * VOLUME_RECORD_FLOATS + 4..5 * VOLUME_RECORD_FLOATS + 6], &[1.0, 1.0]);
    }

    /// The fog goes to the program only where the volume's `fog` is `on` and
    /// the view has one, with `v_exposure.x`; the shape carries the disc, the
    /// fade and the multiply. Control: the same view fog on a volume whose
    /// `fog` is `off` sends none (as `IF_CATEGORY_OPTION(fog, on)` skips it).
    #[test]
    fn only_a_fogging_volume_takes_the_views_fog() {
        let fog = ReachParticleFog { lut: [[1.0, 2.0, 3.0, 4.0], [5.0; 4], [6.0; 4], [7.0; 4]], light: [[8.0; 4], [9.0; 4], [10.0; 4]], exposure: 0.5 };
        let on = volume_constants(Some([1.1, 2.0]), Some(0.3), Gen3Blend::Additive, true, Some(fog));
        assert_eq!(on.len(), 4 + 4 + 28);
        assert_eq!(&on[..4], &[1.1, 2.0, 0.3, 0.0]);
        assert_eq!(&on[4..6], &[1.0, 0.5]);
        assert_eq!(&on[8..12], &[1.0, 2.0, 3.0, 4.0]);
        let off = volume_constants(Some([1.1, 2.0]), Some(0.3), Gen3Blend::Additive, false, Some(fog));
        assert_eq!(&off[4..6], &[0.0, 0.0], "control: fog off sends none");
        assert!(off[8..].iter().all(|value| *value == 0.0));
        let multiply = volume_constants(None, None, Gen3Blend::Multiply, true, None);
        assert_eq!(&multiply[..6], &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0], "a multiply, no fog without a view's");
    }
}
