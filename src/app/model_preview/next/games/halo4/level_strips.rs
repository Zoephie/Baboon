//! Halo 4's light volumes and point-to-point tracers in a level (RH-FX).
//!
//! FX-AUDIT found Halo 3's levels drew only the particle systems of each
//! started effect; Halo 4's did the same. `event_generate_part` makes a
//! `ltvl` and a `trac` part of every effect the level starts (an object's
//! attachments, `attachments_update`; a `structure_meta` flag's effect,
//! `EffectsSpawnScenarioEffects`), as it makes the particle systems, and
//! `c_light_volume::submit` and the tracer's submit queue them on the same
//! `c_transparency_renderer` as the particles (`effects::sorted`). Halo 4
//! has no `beam` group; its tracers stand in for beams and contrails.
//!
//! Each is drawn as the object view draws it (`super::object_strips`, the
//! material's own `light_volume` / `tracer` vertex pass and `_default`
//! pixel pass, translated for wgpu), with three level terms:
//!
//! - **Placement.** Its draw is worked out in its object's (or flag's) space
//!   from the view taken there (`Gen3LightVolumeAt::h4_draw` faces the
//!   profiles to the eye; `H4TracerAt::draw` reads the eye), then carried
//!   into the world ([`placed_strip`]): the profiles' places, the overall
//!   state's origin and direction. The pass reads the world view's matrices,
//!   as a level particle's does (`H4ParticleMaterial::draw_values`).
//! - **Globals.** What the pass reads of the engine (the exposures
//!   `vs_bungie_exposure` and `vs_bungie_additive_scale_and_exposure` above
//!   all) is the level's ([`H4LevelGlobals`], asked with no instance), as a
//!   level particle's is (`level_effect_value`).
//! - **Clock.** The level's: a still holds the still's moment, the live
//!   view runs it ([`H4LevelStrips::advance_to`]).
//!
//! Each is one placeholder instance tagged `PARTICLES` answering the
//! particle entry, so the compose puts it in the sorted transparents with
//! the particles, at its origin and sort layer (a tracer pulled nearer by
//! its sort bias). Not carried `[named]`: atmosphere fog (the particles'
//! `s_atmosphere_fog_enable` stays 0, `level_effect_value`); a volume whose
//! profile count passes its room at attach (twice its count from the
//! starting view, at least [`ROOM`]) draws what fits.

use std::sync::{Arc, Mutex, PoisonError};

use super::materials::{H4LevelGlobals, H4ObjectValues};
use super::object_strips::{StripDraw, StripKind, StripPass, placed_strip, reach_of, sort_layer_of, strip_block_bytes, strip_mesh, strip_pass, strip_state_bytes, tracer_strip_draw, volume_strip_draw};
use super::shaders::H4Shaders;
use crate::app::model_preview::common::view::ViewFrame;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::gen3::effects::light_volumes::Gen3LightVolumeAt;
use crate::app::model_preview::h4::materials::H4EffectMaterial;
use crate::app::model_preview::h4::materials::submit::{DrawnObject, H4Draw};
use crate::app::model_preview::h4::tracers::H4TracerAt;
use crate::app::model_preview::next::cache::shaders::{ShaderCache, ShaderStage};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::effects::PARTICLE_ENTRY;
use crate::app::model_preview::next::effects::halo4_material::{billboard_indices, level_effect_value, model_indices, object_effect_value};
use crate::app::model_preview::next::effects::layer::add_part;
use crate::app::model_preview::next::effects::scenery::local_frame;
use crate::app::model_preview::next::effects::shader::particle_layout;
use crate::app::model_preview::next::effects::systems::view_frame_of;
use crate::app::model_preview::next::games::halo3::materials::camera_matrices;
use crate::app::model_preview::next::gpu::ShaderId;
use crate::app::model_preview::next::scene::material::{MaterialEntry, MaterialTexture, SortLayer, StorageData};
use crate::app::model_preview::next::scene::{DrawContext, EntryName, MaterialId, MaterialPasses, PassRef, Scene, VertexKind};

/// Profiles a volume's mesh holds at least.
pub const ROOM: u32 = 16;

/// What one part draws: a light volume or a point-to-point tracer, with its
/// placement, its object's own function values and its still moment.
pub enum H4LevelStrip {
    Volume(Gen3LightVolumeAt),
    Tracer(H4TracerAt),
}

/// One placed part (module doc).
pub struct H4PlacedStrip {
    pub strip: H4LevelStrip,
    /// Its object's (or flag's) space to the world.
    pub to_world: [f32; 12],
    pub values: Option<Arc<FunctionValues>>,
    /// The still's moment.
    pub time: f32,
}

impl H4PlacedStrip {
    fn kind(&self) -> StripKind {
        match self.strip {
            H4LevelStrip::Volume(_) => StripKind::Volume(0),
            H4LevelStrip::Tracer(_) => StripKind::Tracer(0),
        }
    }

    fn material(&self) -> Option<&H4EffectMaterial> {
        match &self.strip {
            H4LevelStrip::Volume(at) => at.h4_material(),
            H4LevelStrip::Tracer(at) => Some(&at.definition.material),
        }
    }

    /// Its draw seen from `view` (world) at `time`, in the world.
    pub fn draw(&self, view: &ViewFrame, time: f32) -> Option<StripDraw> {
        let local = local_frame(&self.to_world, view);
        let values = self.values.as_deref();
        let draw = match &self.strip {
            H4LevelStrip::Volume(at) => volume_strip_draw(at, values, None, &local, time),
            H4LevelStrip::Tracer(at) => tracer_strip_draw(at, values, None, local.eye, time),
        }?;
        Some(placed_strip(draw, &self.to_world))
    }

    fn sort(&self) -> (SortLayer, f32) {
        match &self.strip {
            H4LevelStrip::Volume(at) => (sort_layer_of(at.sort_layer()), 0.0),
            // GL sorts it at `distance − bias`; the executor's `z_sort` is
            // `−depth − offset`, so the offset is −bias.
            H4LevelStrip::Tracer(at) => (sort_layer_of(at.sort_layer()), -at.sort_bias()),
        }
    }
}

/// What one draw read, kept while the view and the clock hold.
struct Drawn {
    view: View,
    time: f32,
    draw: StripDraw,
    states: StorageData,
}

/// One level part's material (module doc).
pub struct H4LevelStripMaterial {
    part: H4PlacedStrip,
    shared: Arc<StripPass>,
    capacity: usize,
    sort_layer: SortLayer,
    sort_offset: f32,
    level: Mutex<Option<Arc<dyn H4LevelGlobals>>>,
    /// The level's live clock, in place of the still's moment once it runs.
    clock: Mutex<Option<f32>>,
    drawn: Mutex<Option<Arc<Drawn>>>,
}

impl H4LevelStripMaterial {
    fn time(&self) -> f32 {
        self.clock.lock().unwrap_or_else(PoisonError::into_inner).unwrap_or(self.part.time)
    }

    /// The draw for `view`, built once per view and clock; a part that draws
    /// nothing keeps its last members over zero states.
    fn drawn(&self, view: &View) -> Arc<Drawn> {
        let time = self.time();
        let mut held = self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        let plain = |v: &View| View { size: [0, 0], ..*v };
        if let Some(drawn) = held.as_ref().filter(|drawn| plain(&drawn.view) == plain(view) && drawn.time == time) {
            return Arc::clone(drawn);
        }
        let last = held.as_ref().map(|drawn| drawn.draw.clone());
        let draw = self.part.draw(&view_frame_of(view), time).unwrap_or_else(|| StripDraw { states: Vec::new(), ..last.unwrap_or_default() });
        let states = StorageData::new(Arc::from(strip_state_bytes(&draw.states, self.shared.words, self.capacity)));
        let made = Arc::new(Drawn { view: *view, time, draw, states });
        *held = Some(Arc::clone(&made));
        made
    }

    /// Every uniform its pass reads, by name.
    pub fn uniform_names(&self) -> Vec<&str> {
        self.shared.pass.interface.block.as_ref().map(|block| block.members.iter().map(|member| member.name.as_str()).collect()).unwrap_or_default()
    }

    /// The view's matrices and the part's functions (owner 0), as a level
    /// particle's draw takes them.
    fn values(&self, view: &View, time: f32) -> H4ObjectValues {
        let vp = view.view_projection();
        let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
        let (_, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
        H4ObjectValues {
            view_projection: std::array::from_fn(|i| vp[i / 4][i % 4]),
            camera_to_world,
            time,
            owner: 0,
            functions: self.part.values.as_deref().cloned(),
            ..H4ObjectValues::default()
        }
    }
}

impl MaterialPasses for H4LevelStripMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == PARTICLE_ENTRY).then(|| PassRef {
            vertex: self.shared.pass.vertex.id(),
            fragment: Some(self.shared.pass.fragment.id()),
            layout: particle_layout().id(),
            interface: Some(Arc::clone(&self.shared.pass.interface)),
            state: self.shared.state.clone(),
        })
    }

    /// Never: each draw's block holds its own part.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == PARTICLE_ENTRY { self.shared.textures.clone() } else { Vec::new() }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != PARTICLE_ENTRY {
            return Vec::new();
        }
        let (Some(block), Some(material)) = (self.shared.pass.interface.block.as_ref(), self.part.material()) else { return Vec::new() };
        let drawn = self.drawn(draw.view);
        let values = self.values(draw.view, drawn.time);
        // `material_functions`: the material's submit for the owner's draw.
        let object = DrawnObject { values: values.functions.as_ref(), time: values.time, owner: 0 };
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let functions = material.submit.draw_values(H4Draw::Lit, &object, identity);
        let level = self.level.lock().unwrap_or_else(PoisonError::into_inner).clone();
        strip_block_bytes(block, self.part.kind(), &drawn.draw, &values, |name| match level.as_deref() {
            Some(globals) => level_effect_value(name, &values, &functions, &material.values, material.blend_mode, (globals, draw.view)),
            None => object_effect_value(name, &values, &functions, &material.values, material.blend_mode),
        })
    }

    /// The pass's storage buffers in its interface's order: the states; an
    /// empty buffer for anything else.
    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        if entry != PARTICLE_ENTRY {
            return Vec::new();
        }
        let drawn = self.drawn(draw.view);
        let mut buffers: Vec<_> = self.shared.pass.interface.buffers.iter().collect();
        buffers.sort_by_key(|buffer| buffer.binding);
        buffers.iter().map(|buffer| if buffer.name == self.part.kind().buffer() { drawn.states.clone() } else { StorageData::new(Arc::from(Vec::new())) }).collect()
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.shared.pass.vertex, &self.shared.pass.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        self.sort_layer
    }

    fn sort_offset(&self) -> f32 {
        self.sort_offset
    }
}

/// A level's Halo 4 light volumes and tracers in its scene (module doc).
pub struct H4LevelStrips {
    pub materials: Vec<Arc<H4LevelStripMaterial>>,
    /// Each part's instance, and the index of the part it came from.
    pub instances: Vec<u32>,
    pub sources: Vec<usize>,
    pub volumes: usize,
    pub tracers: usize,
    pub notes: Vec<String>,
}

impl H4LevelStrips {
    /// Each of `parts` that draws from `view` (the starting camera, which
    /// sizes a volume's mesh), translated through `shaders` for `depth`;
    /// none when none draws.
    pub fn attach(parts: Vec<H4PlacedStrip>, scene: &mut Scene, shaders: &mut H4Shaders, view: &View, depth: DepthConvention) -> Option<Self> {
        let mut strips = Self { materials: Vec::new(), instances: Vec::new(), sources: Vec::new(), volumes: 0, tracers: 0, notes: Vec::new() };
        let mut passes: std::collections::HashMap<(usize, &'static str), Result<Arc<StripPass>, String>> = std::collections::HashMap::new();
        let frame = view_frame_of(view);
        for (index, part) in parts.into_iter().enumerate() {
            let kind = part.kind();
            let Some(material) = part.material() else { continue };
            // A part drawing nothing from the starting view (its event not
            // yet running) is sized from its definition's most at the clock.
            let Some(draw) = part.draw(&frame, part.time) else {
                strips.notes.push("a light volume or tracer draws nothing at the still's moment".to_owned());
                continue;
            };
            let key = (std::ptr::from_ref(material) as usize, kind.pass());
            let shared = passes.entry(key).or_insert_with(|| strip_pass(shaders, material, kind, depth)).clone();
            let shared = match shared {
                Ok(shared) => shared,
                Err(why) => {
                    if !strips.notes.contains(&why) {
                        strips.notes.push(why);
                    }
                    continue;
                }
            };
            let (capacity, instances, list) = match kind {
                StripKind::Volume(_) => {
                    let room = (2 * draw.instances).max(ROOM);
                    (room as usize, room, billboard_indices(room))
                }
                StripKind::Tracer(_) => (draw.states.len(), draw.instances, model_indices(draw.instances, draw.vertices)),
            };
            let (sort_layer, sort_offset) = part.sort();
            match kind {
                StripKind::Volume(_) => strips.volumes += 1,
                StripKind::Tracer(_) => strips.tracers += 1,
            }
            let mesh_bounds = reach_of(&draw);
            let origin = draw.origin;
            let made = Arc::new(H4LevelStripMaterial {
                part,
                shared,
                capacity,
                sort_layer,
                sort_offset,
                level: Mutex::new(None),
                clock: Mutex::new(None),
                drawn: Mutex::new(None),
            });
            scene.materials.push(MaterialEntry { passes: made.clone() });
            let id = MaterialId(scene.materials.len() as u32 - 1);
            let mesh = strip_mesh(list, (instances * draw.vertices) as usize, id, origin, grown(mesh_bounds));
            strips.instances.push(add_part(scene, mesh, None));
            strips.sources.push(index);
            strips.materials.push(made);
        }
        strips.notes.push(format!("light volumes and tracers: {} volumes, {} tracers", strips.volumes, strips.tracers));
        (!strips.materials.is_empty()).then_some(strips)
    }

    /// The level whose globals every draw reads before the preview's.
    pub fn set_level(&self, globals: &Arc<dyn H4LevelGlobals>) {
        for material in &self.materials {
            *material.level.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(globals));
        }
    }

    /// Draw at the level's clock `time`.
    pub fn advance_to(&self, time: f32) {
        for material in &self.materials {
            *material.clock.lock().unwrap_or_else(PoisonError::into_inner) = Some(time);
        }
    }

    /// Every part's instance, whole.
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.instances.iter().map(|&instance| (instance, 1.0)).collect()
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        for material in &self.materials {
            cache.register(material.shared.pass.vertex.clone());
            cache.register(material.shared.pass.fragment.clone());
        }
    }

    /// Each part's states at its last draw, for a report.
    pub fn drawn_states(&self) -> Vec<usize> {
        self.materials.iter().map(|material| material.drawn.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map_or(0, |drawn| drawn.draw.states.len())).collect()
    }
}

/// A part's bounds from the starting view, grown so a turning camera's
/// profiles stay inside: the volume's billboards turn about their places.
fn grown(bounds: crate::app::model_preview::next::scene::bounds::Aabb) -> crate::app::model_preview::next::scene::bounds::Aabb {
    let reach = (0..3).map(|axis| bounds.max[axis] - bounds.min[axis]).fold(1.0f32, f32::max);
    crate::app::model_preview::next::scene::bounds::Aabb { min: bounds.min.map(|v| v - reach), max: bounds.max.map(|v| v + reach) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip draw carried into the world moves its states' places, its
    /// origin and the overall origin, and turns (not moves) its direction.
    /// Control: the identity placement leaves the draw as it was.
    #[test]
    fn a_strip_is_carried_into_the_world() {
        let state = |p: [f32; 3]| vec![p[0].to_bits(), p[1].to_bits(), p[2].to_bits(), 0.5f32.to_bits(), 7, 8, 0, 0];
        let draw = StripDraw {
            members: vec![
                ("vs_lightVolumeOverallState.origin".to_owned(), vec![1.0, 0.0, 0.0]),
                ("vs_lightVolumeOverallState.direction".to_owned(), vec![1.0, 0.0, 0.0]),
                ("vs_lightVolumeOverallState.offset".to_owned(), vec![2.0]),
            ],
            index_range: Some([0, 1]),
            states: vec![state([1.0, 2.0, 3.0])],
            instances: 1,
            vertices: 4,
            origin: [1.0, 0.0, 0.0],
            object: 0,
        };
        // A quarter turn about z, then up by 10.
        let turn = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 10.0];
        let placed = placed_strip(draw.clone(), &turn);
        let place: Vec<f32> = placed.states[0][..3].iter().map(|word| f32::from_bits(*word)).collect();
        assert_eq!(place, [-2.0, 1.0, 13.0]);
        assert_eq!(&placed.states[0][3..], &draw.states[0][3..], "the rest of the state stays");
        assert_eq!(placed.members[0].1, [0.0, 1.0, 10.0], "the overall origin is a place");
        assert_eq!(placed.members[1].1, [0.0, 1.0, 0.0], "the direction turns without moving");
        assert_eq!(placed.members[2].1, [2.0], "a scalar stays");
        assert_eq!(placed.origin, [0.0, 1.0, 10.0]);
        let identity = crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM;
        assert_eq!(placed_strip(draw.clone(), &identity), draw, "control: the identity leaves it");
    }
}
