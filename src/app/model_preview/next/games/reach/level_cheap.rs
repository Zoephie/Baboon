//! Reach's cheap particles in a level (RH-FX): what the effects a level's
//! objects start emit through their `cpem` parts.
//!
//! `event_generate_part` (reach_tag_test 0x140374BC0) makes nothing of a
//! `cpem` part: the effect update every frame (0x140372B60) walks each live
//! effect's running events and, for each `cpem` part at each of its
//! location's markers, submits the emitter (0x1403E7D70: the location's
//! frame, the emitter tag, the effect's A × B scale where the part's `A/B
//! scales values` flags take it, the object's intensity). The one global
//! `s_cheap_particle_system` updates, spawns and renders them in stage 14
//! (`level_frame`'s "the cheap particles and rain alone"), after the
//! sorted transparents (a stage of their own, [`cheap_stage`], before the
//! rain's).
//!
//! Each object's started effects' emitters, read at its markers in the
//! world and run by its own `CheapField` on its functions at rest, are the
//! engine's (`blam_sim::effects::cheap_attachments_reach`: `CheapHost`,
//! `ObjectCheap`), to the still's moment from the first view's eye. Each
//! view's quads (`each_vertex`, facing that view) are drawn by
//! the object view's cheap program (`object_sprites::CHEAP_WGSL`, the render
//! texture array at the view's exposure, Reach's one exposure twice),
//! premultiplied, tested and not written.
//!
//! Not the game's `[named]`: each object runs a field of its own, so the
//! global pool of `k_max_particles` (0x2000) is per object here (no level
//! in the census comes near it); the objects' fields advance on the first
//! view's eye and hold (a still), or on the level's live clock.

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::render::render_exposure::stops_exposure;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::effects::layer::{add_part, placeholder_mesh};
use crate::app::model_preview::next::effects::shader::particle_layout;
use blam_sim::render::render_view::view_frame_of;
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use crate::app::model_preview::particles::cheap::CheapRenderTexture;
use blam_sim::effects::cheap_attachments_reach::{CheapHost, ObjectCheap, object_hosts};
use blam_shade::interface::{SamplerBinding, StorageBinding, TextureBinding, TextureKind as InterfaceTextureKind, WgpuInterface, sampler_binding, texture_binding};
use crate::core::source::TagSource;

use super::object_sprites::{CHEAP_CORNERS, CHEAP_RECORD_FLOATS, CHEAP_WGSL, cheap_state, cheap_texture_bytes};

/// The cheap particles' entry: their own stage's, which draws them alone.
pub const CHEAP_ENTRY: EntryName = EntryName("reach level cheap particles");

/// `c_player_view::render` (reach_tag_test 0x140834490) draws the cheap
/// particles (`sub_1403E8C90`, "cheap particles render") at a fixed point:
/// right after `c_player_view::render_transparents` and before
/// `render_rain` and `apply_distortions`. Their stage: the particles' state
/// (into the light, depth tested and read only), selecting only them.
pub fn cheap_stage() -> blam_render::render::StageDesc {
    use blam_render::render::render_stages::TargetRef;
    blam_render::render::StageDesc {
        name: "reach cheap particles",
        entry: CHEAP_ENTRY,
        ..crate::app::model_preview::next::effects::layer::particle_stage(TargetRef::Hdr, TargetRef::Depth)
    }
}

/// Where the particles reach: anywhere (no bounds to cull by).
const REACH: f32 = 1.0e5;

struct FeedState {
    view: Option<View>,
    /// The level's clock: the still's moment until the live view runs it.
    time: f32,
    /// The view's exposure in stops.
    stops: f32,
    objects: Vec<ObjectCheap>,
    parts: Vec<StorageData>,
    drawn: Vec<usize>,
}

/// Every object's cheap particles for the views they are drawn from.
pub struct CheapFeed {
    state: Mutex<FeedState>,
    exposure: CheapExposure,
}

/// The two exposures `cheap_particles_render`'s pixel shader mixes by the
/// texel's alpha: `lerp(ps_view_exposure.x, ps_view_self_illum_exposure.y,
/// a)`.
pub enum CheapExposure {
    /// Reach's one exposure twice, at the view's stops (`set_stops`).
    Reach,
    /// Halo 4's pair (H4EK `cheap_particles_render.fx`, the kit's
    /// `cheap_particles_render` material shader's source): the view's
    /// `E/8` and its self-illumination's `illum·E/8`, as the level's
    /// exposure holds them per view.
    Halo4(Arc<crate::app::model_preview::next::games::halo4::level_frame::H4Exposure>),
}

impl CheapExposure {
    fn pair(&self, stops: f32) -> [f32; 2] {
        match self {
            Self::Reach => {
                let exposure = stops_exposure(stops)[0];
                [exposure, exposure]
            }
            Self::Halo4(exposure) => {
                use blam_sim::render_methods::render_method_types::Gen3Value;
                let at = |name: &str, k: usize| match exposure.value(name) {
                    Some(Gen3Value::Floats(value)) => value[k],
                    _ => 1.0,
                };
                [at("ps_view_exposure", 0), at("ps_view_self_illum_exposure", 1)]
            }
        }
    }
}

impl CheapFeed {
    fn lock(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Draw at the view's exposure `stops`.
    pub fn set_stops(&self, stops: f32) {
        self.lock().stops = stops;
    }

    /// Run to the level's clock `time`.
    pub fn advance_to(&self, time: f32) {
        let mut state = self.lock();
        if state.time != time {
            state.time = time;
            state.view = None;
        }
    }

    fn records(&self, part: usize, view: &View) -> (StorageData, f32) {
        let mut state = self.lock();
        let same = state.view.as_ref().is_some_and(|last| View { size: [0, 0], ..*last } == View { size: [0, 0], ..*view });
        if !same {
            let frame = view_frame_of(view);
            let time = state.time;
            let mut parts = Vec::with_capacity(state.objects.len());
            let mut drawn = Vec::with_capacity(state.objects.len());
            for object in &mut state.objects {
                let floats = object_floats(object, &frame, time);
                drawn.push(floats.len() / CHEAP_RECORD_FLOATS);
                parts.push(StorageData::new(Arc::from(padded(floats).iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())));
            }
            state.parts = parts;
            state.drawn = drawn;
            state.view = Some(*view);
        }
        (state.parts.get(part).cloned().unwrap_or_else(|| StorageData::new(Arc::from(padded(Vec::new()).iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()))), state.stops)
    }
}

/// `floats` with at least one whole triangle of records (a binding must
/// hold a whole record; three zero corners draw nothing).
fn padded(mut floats: Vec<f32>) -> Vec<f32> {
    if floats.is_empty() {
        floats.resize(3 * CHEAP_RECORD_FLOATS, 0.0);
    }
    floats
}

/// One object's field run to `time` from `frame`'s eye, and its quads
/// facing `frame`, as the object view packs them.
fn object_floats(object: &mut ObjectCheap, frame: &blam_sim::render::render_view::ViewFrame, time: f32) -> Vec<f32> {
    let Some(first) = object.emitters.first() else { return Vec::new() };
    let library = Arc::clone(first.library());
    object.advance(frame.eye, time);
    let mut floats = Vec::new();
    object.field.each_vertex(&library, frame, |vertex| {
        let ([x, y, z], [u, v, layer]) = (vertex.place, vertex.texcoord);
        floats.extend_from_slice(&[x, y, z, 1.0, u, v, layer, 0.0]);
        floats.extend_from_slice(&vertex.color);
    });
    floats.truncate(CHEAP_CORNERS as usize * CHEAP_RECORD_FLOATS);
    floats
}

struct CheapSource {
    render: CheapRenderTexture,
}

impl TextureSource for CheapSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        cheap_texture_bytes(&self.render)
    }
}

fn cheap_shader(entry: &str) -> ShaderStage {
    ShaderStage { label: "reach level cheap particles", source: StageSource::Wgsl(Arc::from(CHEAP_WGSL)), entry: entry.to_owned() }
}

/// One object's cheap particles (module doc).
pub struct CheapLevelPart {
    texture: MaterialTexture,
    interface: Arc<WgpuInterface>,
    state: PassState,
    feed: Arc<CheapFeed>,
    part: usize,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl MaterialPasses for CheapLevelPart {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == CHEAP_ENTRY).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: particle_layout().id(), interface: Some(Arc::clone(&self.interface)), state: self.state.clone() })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == CHEAP_ENTRY { vec![self.texture.clone()] } else { Vec::new() }
    }

    /// The game's exposure pair ([`CheapExposure`]) at the view's stops.
    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != CHEAP_ENTRY {
            return Vec::new();
        }
        let (_, stops) = self.feed.records(self.part, draw.view);
        let [exposure, illum] = self.feed.exposure.pair(stops);
        [exposure, illum, 0.0, 0.0].iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        if entry != CHEAP_ENTRY {
            return Vec::new();
        }
        vec![self.feed.records(self.part, draw.view).0]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// A level's cheap particles in its scene (module doc).
pub struct ReachLevelCheap {
    pub feed: Arc<CheapFeed>,
    /// Each host's instance.
    pub instances: Vec<u32>,
    /// The hosts' objects (a flag's effect has none).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub objects: Vec<usize>,
    /// Each object's cluster (`Halo3LevelObject::cluster`), its part's.
    pub clusters: Vec<Option<(u8, u16)>>,
    /// Emitters read, over every object.
    #[allow(dead_code)]
    pub emitters: usize,
    pub notes: Vec<String>,
}

impl ReachLevelCheap {
    /// Every object of `objects` whose started effects emit cheap
    /// particles, one part each in `scene`, at `stops` until a view gives
    /// its own, run to `time`; none when none does.
    /// `intensity_of` gives object `index`'s effect lightprobe intensity
    /// (`ProbeParticleLight::intensity` of its sample), none for 1.
    pub fn attach(objects: &Halo3LevelObjects, source: &TagSource, scene: &mut Scene, stops: f32, time: f32, intensity_of: &dyn Fn(usize) -> Option<f32>) -> Option<Self> {
        let hosts = object_hosts(objects, &TagReader::new(source), intensity_of);
        Self::attach_hosts(objects, hosts, source, scene, stops, time, CheapExposure::Reach)
    }

    /// [`Self::attach`] for any `hosts`, drawn at `exposure`.
    pub(in crate::app::model_preview) fn attach_hosts(objects: &Halo3LevelObjects, hosts: Vec<CheapHost>, source: &TagSource, scene: &mut Scene, stops: f32, time: f32, exposure: CheapExposure) -> Option<Self> {
        let reader = TagReader::new(source);
        let mut held = Vec::new();
        let mut kept = Vec::new();
        let mut render: Option<(CheapRenderTexture, usize)> = None;
        let mut notes = Vec::new();
        for (at, host) in hosts.into_iter().enumerate() {
            let Some(object) = ObjectCheap::read(objects, &host, at, &reader, time) else { continue };
            let first = &object.emitters[0];
            if render.is_none() {
                match first.library().render_texture() {
                    Some(texture) => render = Some((texture.clone(), Arc::as_ptr(first.library()) as usize)),
                    None => notes.push("cheap particles: their library has no render texture (the game draws none)".to_owned()),
                }
            }
            held.push(object);
            kept.push(host);
        }
        let (render, library) = render?;
        let emitters = held.iter().map(|object| object.emitters.len()).sum();
        let feed = Arc::new(CheapFeed { state: Mutex::new(FeedState { view: None, time, stops, objects: held, parts: Vec::new(), drawn: Vec::new() }), exposure });
        let interface = Arc::new(WgpuInterface {
            textures: vec![TextureBinding { name: "render".to_owned(), kind: InterfaceTextureKind::D2Array, binding: texture_binding(0), sampler_slot: 0 }],
            samplers: vec![SamplerBinding { slot: 0, binding: sampler_binding(0) }],
            buffers: vec![StorageBinding { name: "corners".to_owned(), binding: 0 }],
            ..WgpuInterface::default()
        });
        // `upload_cheap_render_texture`: clamped, trilinear.
        let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] };
        let texture = MaterialTexture { key: TextureKey::new(&format!("<reach cheap render {library:x}>"), 0), sampler, source: Arc::new(CheapSource { render }) };
        let mut instances = Vec::with_capacity(kept.len());
        for (part, host) in kept.iter().enumerate() {
            let material = CheapLevelPart {
                texture: texture.clone(),
                interface: Arc::clone(&interface),
                state: cheap_state(),
                feed: Arc::clone(&feed),
                part,
                vertex: cheap_shader("vs_cheap"),
                fragment: cheap_shader("fs_cheap"),
            };
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: Arc::new(material) });
            let mesh = placeholder_mesh(CHEAP_CORNERS, id, host.origin, Aabb { min: [-REACH; 3], max: [REACH; 3] });
            instances.push(add_part(scene, mesh, None));
        }
        notes.push(format!("cheap particles: {} objects and effects, {emitters} emitters", kept.len()));
        let clusters = kept.iter().map(|host| host.cluster).collect();
        let objects = kept.iter().filter_map(|host| host.object).collect();
        Some(Self { feed, instances, objects, clusters, emitters, notes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty draw still binds a whole triangle of records, which draws
    /// nothing; a drawn one is left as it is (the control).
    #[test]
    fn an_empty_draw_binds_a_whole_triangle() {
        assert_eq!(padded(Vec::new()), vec![0.0; 3 * CHEAP_RECORD_FLOATS]);
        let some = vec![1.0; 6 * CHEAP_RECORD_FLOATS];
        assert_eq!(padded(some.clone()), some);
    }
}
