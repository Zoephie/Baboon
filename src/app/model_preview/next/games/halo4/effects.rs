//! Halo 4's particles in a level (W2): the effects the engine starts at
//! load, run to the still's moment and drawn by FX's two paths (the gen3
//! quads of `effects::layer` for systems without a material, Halo 4's own
//! materials through `effects::halo4_material` for the rest), in one
//! per-view particle stage at [`H4Slot::Transparents`](super::level_frame::H4Slot).
//!
//! What starts (2-h4 §10, §8.6):
//!
//! - **Effects at flags.** `StructureMetaDataMerger::CopyMarkers` (X
//!   0x82D85D40 / M 0x140162460) turns each `structure_meta` `Effects
//!   markers[k]` with an `effe` into a cutscene flag and a `scenario attached
//!   effects` entry; H4-A's assembly carries them for the active BSPs
//!   (`Halo4LevelAssembly::effects`). `EffectsSpawnScenarioEffects` (X
//!   0x82F05B88 / M 0x14036B3C0) creates each, once per BSP activation, with
//!   `effect_new_unattached_from_markers` at the flag, unless an effect of
//!   the same tag already stands at that point ([`spawned_flag_effects`]).
//!   Each is read as the GL preview reads an attached effect, on the game's
//!   stand-in object (`effects::weather::stand_in_object`) whose one
//!   attachment is the effect, every location at the flag along the flag's
//!   axes ([`flag_markers`]), placed by [`flag_transform`]. The spawn hands
//!   `effect_new_unattached_from_markers` one effect vector (named 355) at
//!   the flag, and `effect_build_locations` (X 0x82F0F9D0) puts every
//!   location whose name no vector carries (`gravity` and `up` included) on
//!   that vector (`find_string_id_from_effect_vector_list` X 0x82F0BD90).
//! - **Object attachments.** Every created object's effect attachments
//!   that start at rest (`attachments_new` X 0x84A4DC88 runs for every
//!   object, and `attachments_update` X 0x84A4E458 starts an effect while
//!   its scale is unset, forced or on: `EffectSceneryLoader`, FX's loader,
//!   with Halo 4's function exporters at rest), each set's gen3 quads lit by its object's H4-A sample as
//!   `effect_lightprobe_setup_lighting_constants` lights a probe
//!   (`calculate_and_set_ravi_constants` of the probe's SH, Ares
//!   `effects/effects.cpp:2968`; [`scenery_lighting`]).
//!
//! A still holds one moment ([`STILL_TIME`]), every set run from a fresh
//! field with the effect's own seed, so a level shows the same particles
//! every load. The draws read the level's engine globals (the exposure)
//! through [`H4ParticleParts::set_level`].
//!
//! Not done (named): Halo 4's own `effect_lightprobe_setup_lighting_constants`
//! (the own-material particles keep the GL preview's default probe: the
//! four constants' rule from a Halo 4 sample is not traced); atmosphere fog
//! on particles; `effect size scale` (scenario `effect scenery` +160, X
//! 0x862D8070) is not read into the placement's scale; particles land on no
//! structure (a flag's effect has no ground, scenery the GL preview's); the
//! particle stage draws before the sorted transparents, not among them (one
//! stage draws one entry); flags whose BSP activates later (a zone switch)
//! are not started.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use blam_sim::geometry::geometry_sampling::Sh9Light;
use blam_sim::geometry::geometry_sampling_halo4::Halo4Sample;
use blam_sim::geometry::lightprobe_definitions::Sh9Rgb;
use blam_sim::render::render_objects_static_lighting::ravi_constants;
use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4AttachedAtFlag, Halo4LevelAssembly};
use blam_sim::scenario::scenario_zone_state::Level;

use blam_sim::tag_files::tag_fields::elements;
use blam_sim::objects::object_markers::MarkerFrame;
use crate::app::model_preview::data::RenderModelPreviewMarker;
use blam_sim::effects::effects::marker_name;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::effects::halo4_material::{H4Counts, H4ParticleParts};
use crate::app::model_preview::next::effects::layer::{EffectsLayer, LayerCounts};
#[cfg(test)]
use crate::app::model_preview::next::effects::layer::particle_stage;
use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
use crate::app::model_preview::next::effects::systems::{ParticleSet, STILL_TIME};
use crate::app::model_preview::next::effects::weather::stand_in_object;
use crate::app::model_preview::next::games::halo3::level_frame::LevelSource;
use crate::app::model_preview::next::games::halo3::objects::frame;
use crate::app::model_preview::next::games::halo4::materials::H4LevelGlobals;
use crate::app::model_preview::next::games::halo4::shaders::H4Shaders;
use blam_sim::math::bounds::cross;
use crate::app::model_preview::next::scene::Scene;
#[cfg(test)]
use crate::app::model_preview::next::scene::VisibleSet;
use crate::app::model_preview::next::stages::desc::TargetRef;
#[cfg(test)]
use crate::app::model_preview::next::stages::{StageDesc, StageView};
use blam_sim::effects::particles::ParticleSystem;
use blam_sim::effects::particles::ParticleThrottle;
use blam_sim::effects::particles::read_particles;
use crate::core::game::GameId;

/// Where a flag's effect lands its particles, in its own space: nowhere
/// (no structure collision here; the GL preview's ground plane would stop
/// falling smoke at the flag's height).
pub const FLAG_GROUND: f32 = -1.0e9;

/// What a flag's set runs for (`ParticleSet::load`), past every object
/// index the scenery sets use.
pub const FLAG_LOAD_BASE: u64 = 1 << 32;

const IDENTITY_AXES: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The forward and up `EffectsSpawnScenarioEffects` hands its effect
/// vector from a flag's facing (yaw, pitch, roll):
/// `Vectors3dFromEulerAngles3dYPR` (X 0x829F8A40, M 0x1400A8660). The
/// facing comes from the marker's quaternion (`quaternion_to_euler`), whose
/// roll sits a quarter turn off the quaternion's own up: this "up" is the
/// quaternion's left, and the game keeps it.
pub fn flag_vectors(facing: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let [yaw, pitch, roll] = facing;
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let (sr, cr) = roll.sin_cos();
    let forward = [cp * cy, cp * sy, sp];
    let up = [-sr * cy * sp - cr * sy, -sr * sy * sp + cr * cy, sr * cp];
    (forward, up)
}

/// A flag's frame at its position, scale 1: the effect vector's forward and
/// up ([`flag_vectors`]) through `matrix4x3_from_point_and_vectors`, as
/// `effect_marker_list_get_marker` (X 0x82F10CD0) builds each location's
/// matrix (left = up × forward).
pub fn flag_transform(position: [f32; 3], facing: [f32; 3]) -> [f32; 12] {
    let (forward, up) = flag_vectors(facing);
    frame([forward, cross(up, forward), up], position, 1.0)
}

/// The flagged effects `EffectsSpawnScenarioEffects` creates, in list
/// order: each with a tag, unless one of the same tag (letter case folded)
/// already stands at the same point [the point comparison's tolerance is
/// not read: exact].
pub fn spawned_flag_effects(effects: &[Halo4AttachedAtFlag]) -> Vec<&Halo4AttachedAtFlag> {
    let mut spawned: Vec<&Halo4AttachedAtFlag> = Vec::new();
    for effect in effects {
        if effect.tag.path.is_empty() {
            continue;
        }
        let standing = spawned.iter().any(|known| known.position == effect.position && known.tag.path.eq_ignore_ascii_case(&effect.tag.path));
        if !standing {
            spawned.push(effect);
        }
    }
    spawned
}

/// The markers an effect started at a flag locates at, in the flag's space:
/// every location name in `names` at the flag's origin along the flag's own
/// axes. The spawn's one effect vector is the flag, so no name (`gravity`
/// and `up` included) finds another (module doc).
pub fn flag_markers(names: &[String]) -> Vec<RenderModelPreviewMarker> {
    names
        .iter()
        .map(|name| RenderModelPreviewMarker {
            name: name.clone(),
            node_index: 0,
            position: [0.0; 3],
            axes: IDENTITY_AXES,
            scale: 1.0,
            only_under: None,
        })
        .collect()
}

/// The particle terms of the level's current performance throttle
/// (`next::effects::systems::level_particle_throttle`). z11_valhalla's
/// `default_mp_big` entry 0 has scale 1 and `disable particles continue
/// offscreen`.
pub fn h4_particle_throttle(reader: &TagReader, scenario: &str) -> ParticleThrottle {
    crate::app::model_preview::next::effects::systems::level_particle_throttle(reader, scenario, crate::app::model_preview::next::games::halo4::engine_game(reader.source.game()))
}

/// The ten lighting constants a scenery set's gen3 quads read: the probe's
/// SH through `calculate_and_set_ravi_constants` at scale 1.
pub fn scenery_lighting(sh: &[[f32; 9]; 3]) -> [[f32; 4]; 10] {
    ravi_constants(&Sh9Light { sh: Sh9Rgb(*sh), ..Sh9Light::default() }, 1.0)
}

/// `effect_lightprobe_setup_lighting_constants` (X 0x82A13950): the four
/// vectors a lit Halo 4 particle (`LightingPerParticle` / `LightingSmooth`,
/// `set_particle_lightmap_lit` in `c_particle_definition::postprocess` X
/// 0x831F0A18) reads at VS 252 / PS 204 (`vsLighting*`, `psLighting*`), from
/// its effect's lightprobe sample (`sample`; `None` lights as
/// `s_lightmap_sample::SetDefaultLighting`). With the sample's dual vMF `v`
/// (`s_lightmap_sample` floats 0–15) and its analytic light (floats 16–21,
/// `s_analytical_light::clear`: up and black when there is none):
///
/// - bright direction: the analytic light's vector (`get_bright_direction`
///   X 0x82B61550);
/// - bright colour: `(v1·v0.w + v3 + v3.w·analytic) / π` (`get_bright_color`
///   X 0x829C5448);
/// - dark colour: `(v3 + v1·(1 − v0.w)) / π` (`get_dark_color` X 0x82B61458);
/// - ambient: a pure air-probe sample's SH DC terms plus `v1.w·analytic`
///   (`ConvertAirProbeSampleToAmbient` X 0x834E0288), else `v0.w·v1 + v2.w·v3
///   + v1.w·analytic` (`ConvertLinearSHToAmbient(.., true)` X 0x82B4C8A0).
///
/// Every `w` is 0 (the constant block is zeroed first).
pub fn effect_lighting_constants(sample: Option<&Halo4Sample>) -> [[f32; 4]; 4] {
    use blam_sim::scenario::scenario_lightmap_halo4::DEFAULT_LIGHTING;
    let vmf = sample.map_or(DEFAULT_LIGHTING, |s| s.vmf);
    let (direction, analytic) = sample.and_then(|s| s.analytic).map_or(([0.0, 0.0, 1.0], [0.0; 3]), |light| (light.vector, light.colour));
    let rgb = |row: usize| [vmf[row][0], vmf[row][1], vmf[row][2]];
    let (c0, c1) = (rgb(1), rgb(3));
    let pi = std::f32::consts::PI;
    let bright: [f32; 3] = std::array::from_fn(|k| (c0[k] * vmf[0][3] + c1[k] + vmf[3][3] * analytic[k]) / pi);
    let dark: [f32; 3] = std::array::from_fn(|k| (c1[k] + c0[k] * (1.0 - vmf[0][3])) / pi);
    let ambient: [f32; 3] = match sample.filter(|s| s.pure_air_probe) {
        Some(s) => std::array::from_fn(|k| s.sh[k][0] + vmf[1][3] * analytic[k]),
        None => std::array::from_fn(|k| vmf[0][3] * c0[k] + vmf[2][3] * c1[k] + vmf[1][3] * analytic[k]),
    };
    let w = |v: [f32; 3]| [v[0], v[1], v[2], 0.0];
    [w(direction), w(bright), w(dark), w(ambient)]
}

/// `s_lightmap_sample::get_intensity(sample, true)` (MCC 0x1408E71A0), as
/// `EffectsSubmitCheapAttachment` (MCC 0x14036B960) reads the effect
/// lightprobe's for a `cpem` part: with the sample's dual
/// vMF `v` and analytic colour `a`, per channel `v0.w·v1 + v2.w·v3 + v1.w·a`,
/// weighed 0.3, 0.59, 0.11. `None` reads the default lighting (as
/// [`effect_lighting_constants`]).
pub fn effect_probe_intensity(sample: Option<&Halo4Sample>) -> f32 {
    use blam_sim::scenario::scenario_lightmap_halo4::DEFAULT_LIGHTING;
    let vmf = sample.map_or(DEFAULT_LIGHTING, |s| s.vmf);
    let analytic = sample.and_then(|s| s.analytic).map_or([0.0; 3], |light| light.colour);
    let rgb: [f32; 3] = std::array::from_fn(|k| vmf[0][3] * vmf[1][k] + vmf[2][3] * vmf[3][k] + vmf[1][3] * analytic[k]);
    rgb[0] * 0.3 + rgb[1] * 0.59 + rgb[2] * 0.11
}

/// Particle systems read once per effect path: the systems, or why the
/// effect has none.
type SystemsByEffect = HashMap<String, Result<Vec<Arc<ParticleSystem>>, String>>;

/// Reads flagged effects' systems, each effect's locations and systems
/// once.
pub struct FlagEffectReader<'a> {
    reader: TagReader,
    definitions: &'a Path,
    game: GameId,
    names: HashMap<String, Result<Vec<String>, String>>,
    systems: SystemsByEffect,
}

impl<'a> FlagEffectReader<'a> {
    pub(in crate::app::model_preview) fn new(source: &crate::core::source::TagSource, definitions: &'a Path, game: GameId) -> Self {
        Self { reader: TagReader::new(source), definitions, game, names: HashMap::new(), systems: HashMap::new() }
    }

    /// `effect`'s location names (and the attachment's own, no name), once.
    fn location_names(&mut self, effect: &str) -> Result<Vec<String>, String> {
        let key = effect.to_ascii_lowercase();
        if let Some(known) = self.names.get(&key) {
            return known.clone();
        }
        let read = self.reader.load(effect, "effect", *b"effe").map_err(|error| error.to_string()).map(|tag| {
            let mut names = vec![String::new()];
            for location in elements(tag.root(), "locations") {
                let name = marker_name(location, "marker name");
                if !names.iter().any(|known| known.eq_ignore_ascii_case(&name)) {
                    names.push(name);
                }
            }
            names
        });
        self.names.insert(key, read.clone());
        read
    }

    /// The set of the effect at `flag`, the `index`-th spawned, run to the
    /// still's moment.
    pub fn set(&mut self, flag: &Halo4AttachedAtFlag, index: usize) -> Result<ParticleSet, String> {
        let path = flag.tag.path.as_str();
        let transform = flag_transform(flag.position, flag.facing);
        let names = self.location_names(path)?;
        let key = path.to_ascii_lowercase();
        let systems = match self.systems.get(&key) {
            Some(known) => known.clone(),
            None => {
                let read = self.read_systems(path, &flag_markers(&names));
                self.systems.insert(key, read.clone());
                read
            }
        }?;
        let mut set = ParticleSet::new(format!("{path} (flag {index})"), systems, transform);
        set.ground = FLAG_GROUND;
        set.load = FLAG_LOAD_BASE + index as u64;
        set.advance_still(STILL_TIME);
        Ok(set)
    }

    /// The light volumes and point-to-point tracers of the effect at `flag`
    /// (RH-FX), read on the stand-in object as its systems are, placed by
    /// the flag's frame at the still's moment.
    pub fn strips(&mut self, flag: &Halo4AttachedAtFlag) -> Result<Vec<super::level_strips::H4PlacedStrip>, String> {
        use super::level_strips::{H4LevelStrip, H4PlacedStrip};
        let path = flag.tag.path.as_str();
        let to_world = flag_transform(flag.position, flag.facing);
        let markers = flag_markers(&self.location_names(path)?);
        let object = stand_in_object(self.definitions, self.game, path)?;
        let frame = |marker: &RenderModelPreviewMarker| (MarkerFrame { axes: marker.axes, position: marker.position, node: marker.node_index, bind: None }, 0);
        let volumes = crate::app::model_preview::gen3::effects::light_volumes::read_h3_light_volumes(&self.reader, &object, 0, &markers, frame);
        let tracers = crate::app::model_preview::h4::tracers::read_h4_tracers(&self.reader, &object, 0, &markers, frame);
        let place = |strip| H4PlacedStrip { strip, to_world, values: None, time: STILL_TIME };
        Ok(volumes
            .into_iter()
            .filter(|at| at.h4_material().is_some())
            .map(|at| place(H4LevelStrip::Volume(at)))
            .chain(tracers.into_iter().filter(|at| !at.trails()).map(|at| place(H4LevelStrip::Tracer(at))))
            .collect())
    }

    fn read_systems(&self, effect: &str, markers: &[RenderModelPreviewMarker]) -> Result<Vec<Arc<ParticleSystem>>, String> {
        let object = stand_in_object(self.definitions, self.game, effect)?;
        let frame = |marker: &RenderModelPreviewMarker| (MarkerFrame { axes: marker.axes, position: marker.position, node: marker.node_index, bind: None }, 0);
        let systems: Vec<Arc<ParticleSystem>> = read_particles(&self.reader, &object, 0, markers, frame).into_iter().map(Arc::new).collect();
        if systems.is_empty() {
            return Err(format!("effect {effect}: no particle system read"));
        }
        Ok(systems)
    }
}

/// Where a set came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H4EffectSource {
    /// An effect scenery object (`Level::objects` index).
    Scenery(u32),
    /// The `n`-th spawned flagged effect.
    Flag(usize),
}

/// One set in the scene.
#[derive(Debug, Clone)]
pub struct H4EffectSet {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub name: String,
    #[allow(dead_code)]
    pub source: H4EffectSource,
    /// Its place in the world.
    #[allow(dead_code)]
    pub place: [f32; 3],
    /// Its scene instances: the gen3 quads' and its own-material slots'.
    pub instances: Vec<u32>,
}

/// What [`h4_effects_layer`] composed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct H4EffectCounts {
    /// Effect scenery sets with particle systems.
    pub scenery_sets: usize,
    /// Flagged effects in the active BSPs, those spawned (one a tag a
    /// point), and those read into a set.
    pub flags: usize,
    pub flags_spawned: usize,
    pub flag_sets: usize,
    /// The gen3 quads (`EffectsLayer`) and the own-material slots.
    pub layer: LayerCounts,
    pub own: H4Counts,
}

/// The level's particles (module doc).
pub struct H4Effects {
    pub sets: Vec<H4EffectSet>,
    pub layer: EffectsLayer,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub parts: H4ParticleParts,
    /// The light volumes and point-to-point tracers of the same effects
    /// (RH-FX, `super::level_strips`).
    pub strips: Option<super::level_strips::H4LevelStrips>,
    pub counts: H4EffectCounts,
    pub notes: Vec<String>,
    /// The view's particle collision heap the sets run together with
    /// (REACH-FX-AUDIT: Halo 4's `x_particle_collision_heap`, as Reach's).
    pub(in crate::app::model_preview) collision_heap: Option<Arc<blam_sim::effects::particles::collision_heap::CollisionHeap>>,
}

impl H4Effects {
    /// Every set's instances, whole (fade 1).
    pub fn instances(&self) -> Vec<(u32, f32)> {
        let strips = self.strips.iter().flat_map(|strips| strips.instances.iter());
        self.sets.iter().flat_map(|set| set.instances.iter()).chain(strips).map(|&instance| (instance, 1.0)).collect()
    }

    /// The particle stage for `view`: FX's stage into the light, depth read
    /// only and sampled by the soft fade, over its own visible set (every
    /// set: effects carry no cluster). `None` with nothing to draw.
    #[cfg(test)]
    pub fn stage(&self, view: View) -> Option<StageDesc> {
        let instances = self.instances();
        if instances.is_empty() {
            return None;
        }
        let mut stage = particle_stage(TargetRef::Hdr, TargetRef::Depth);
        stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None }));
        Some(stage)
    }
}

/// The level's effect scenery and flagged effects (module doc) into
/// `scene`, sized and sorted from `view` (the starting camera), their soft
/// fade reading the level's depth (direct form), their draws reading
/// `globals` (the level's) where given. `None` when nothing has particles.
pub fn h4_effects_layer(
    level: &Level,
    assembly: &Halo4LevelAssembly,
    source: &LevelSource,
    scene: &mut Scene,
    shaders: &mut H4Shaders,
    view: &View,
    globals: Option<&Arc<dyn H4LevelGlobals>>,
) -> Option<H4Effects> {
    let tag_source = source.tag_source();
    let mut notes = Vec::new();
    let mut counts = H4EffectCounts::default();
    let mut sets: Vec<ParticleSet> = Vec::new();
    let mut sources: Vec<H4EffectSource> = Vec::new();

    // Effect scenery, each lit by its object's sample.
    // REACH-FX-AUDIT: one collision heap for the view; the sets come back
    // unrun and run together below.
    let heap = Arc::new(blam_sim::effects::particles::collision_heap::CollisionHeap::default());
    let object_colliders: Arc<dyn crate::app::model_preview::next::effects::object_collision::ObjectColliders> =
        Arc::new(crate::app::model_preview::next::effects::object_collision::ObjectCollision::build(level, &tag_source, source.game));
    let mut loader = EffectSceneryLoader::new(&tag_source, source.game).with_collision_heap(Arc::clone(&heap)).with_object_collision(object_colliders);
    for mut set in loader.sets(level, STILL_TIME, None) {
        let object = set.object.unwrap_or(u32::MAX);
        if let Some(light) = assembly.object_lights.get(object as usize) {
            set.lighting = scenery_lighting(&light.sh);
        }
        sources.push(H4EffectSource::Scenery(object));
        sets.push(set);
    }
    // RH-FX: the same started attachments' light volumes and
    // point-to-point tracers (`event_generate_part`'s `ltvl` and `trac`).
    let mut strips: Vec<super::level_strips::H4PlacedStrip> = Vec::new();
    {
        use super::level_strips::{H4LevelStrip, H4PlacedStrip};
        use crate::app::model_preview::next::games::halo3::level_volumes::LevelPart;
        for (_, part) in loader.effect_parts(level, STILL_TIME) {
            match part {
                LevelPart::Volume(volume) if volume.at.h4_material().is_some() => {
                    strips.push(H4PlacedStrip { strip: H4LevelStrip::Volume(volume.at), to_world: volume.to_world, values: volume.values, time: volume.time });
                }
                LevelPart::Volume(_) => notes.push("light volume without a Halo 4 material: not drawn".to_owned()),
                LevelPart::Beam(_) => notes.push("beam (Halo 4 draws tracers): not drawn".to_owned()),
                // The loader reads projectile parts for Halo 3 and ODST only.
                LevelPart::Contrail(_) => {}
            }
        }
        for (_, at, to_world, values) in loader.effect_tracers(level, STILL_TIME) {
            strips.push(H4PlacedStrip { strip: H4LevelStrip::Tracer(at), to_world, values, time: STILL_TIME });
        }
    }
    notes.extend(loader.notes.iter().take(20).cloned());
    counts.scenery_sets = sets.len();

    // Effects at flags.
    let spawned = spawned_flag_effects(&assembly.effects);
    // The spawned flags' lightprobe samples, by their place in `spawned`.
    let spawned_samples: Vec<Option<&Halo4Sample>> = spawned
        .iter()
        .map(|flag| assembly.effects.iter().position(|known| std::ptr::eq(known, *flag)).and_then(|at| assembly.effect_samples.get(at)).and_then(Option::as_ref))
        .collect();
    (counts.flags, counts.flags_spawned) = (assembly.effects.len(), spawned.len());
    let mut reader = FlagEffectReader::new(&tag_source, &source.definitions_root, source.game);
    let mut failed: Vec<String> = Vec::new();
    for (index, flag) in spawned.iter().enumerate() {
        match reader.strips(flag) {
            Ok(found) => strips.extend(found),
            Err(why) => {
                if !failed.contains(&why) {
                    failed.push(why);
                }
            }
        }
        match reader.set(flag, index) {
            Ok(mut set) => {
                // REACH-FX-AUDIT: its colliders meet the level too, keyed
                // apart from the objects' sets.
                if set.surface.is_none() {
                    set.surface = loader.surface_for(level, set.transform, (1 << 40) | index as u64);
                }
                sources.push(H4EffectSource::Flag(index));
                sets.push(set);
                counts.flag_sets += 1;
            }
            Err(why) => {
                if !failed.contains(&why) {
                    failed.push(why);
                }
            }
        }
    }
    notes.extend(failed.into_iter().take(20).map(|why| format!("flagged effect: {why}")));
    if sets.is_empty() && strips.is_empty() {
        return None;
    }

    // Every set pulses under the scenario's throttle.
    let throttle = h4_particle_throttle(&TagReader::new(&tag_source), &level.scenario.path);
    // (H3, ODST and Reach levels set theirs where their sets are composed.)
    for set in &mut sets {
        set.set_throttle(throttle);
    }
    {
        let mut together: Vec<&mut ParticleSet> = sets.iter_mut().collect();
        crate::app::model_preview::next::effects::systems::advance_sets_lockstep(&mut together, &heap, STILL_TIME, view, None);
    }
    let described: Vec<(String, [f32; 3])> = sets.iter().map(|set| (set.name.clone(), set.origin())).collect();
    let layer = EffectsLayer::attach(sets, scene, view, Some(TargetRef::Depth));
    let parts = H4ParticleParts::attach(&layer, scene, shaders, view, Some(TargetRef::Depth), DepthConvention::Direct);
    if let Some(globals) = globals {
        parts.set_level(globals);
    }
    // Each set's lightprobe (`effect_lightprobe_update_from_effect`, X
    // 0x82A65A48): an attached effect adopts its object's cached render
    // lighting (`object_get_cached_render_lighting`); a flag's is sampled
    // at the flag (`Halo4LevelAssembly::effect_samples`). Not done: an
    // attachment's `force use own lightprobe` (effect flag 7), which samples
    // at the effect's own location: it keeps its object's here.
    for (k, source) in sources.iter().enumerate() {
        let sample = match *source {
            H4EffectSource::Scenery(object) => assembly.object_lights.get(object as usize).and_then(|light| light.sample.as_ref()),
            H4EffectSource::Flag(index) => spawned_samples.get(index).copied().flatten(),
        };
        parts.set_lighting(k, effect_lighting_constants(sample));
    }
    // The layer's own-material note is answered here, by `parts`.
    notes.extend(layer.notes.iter().filter(|note| !note.contains("material of their own")).cloned());
    notes.extend(parts.notes.iter().cloned());
    counts.layer = layer.counts;
    counts.own = parts.counts;
    let strips = super::level_strips::H4LevelStrips::attach(strips, scene, shaders, view, DepthConvention::Direct);
    if let Some(strips) = &strips {
        if let Some(globals) = globals {
            strips.set_level(globals);
        }
        notes.extend(strips.notes.iter().cloned());
    }
    let sets = described
        .into_iter()
        .zip(sources)
        .enumerate()
        .map(|(k, ((name, place), source))| H4EffectSet { name, source, place, instances: layer.instances_of(k).iter().chain(parts.instances_of(k)).copied().collect() })
        .collect();
    Some(H4Effects { sets, layer, parts, strips, counts, notes, collision_heap: Some(heap) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::tag_files::TagRef;

    fn flag(path: &str, position: [f32; 3]) -> Halo4AttachedAtFlag {
        Halo4AttachedAtFlag { bsp: 0, position, facing: [0.0; 3], tag: TagRef { group: "effect".to_owned(), path: path.to_owned() } }
    }

    /// A flag's frame stands at the flag and turns by its facing as the
    /// game's spawn does (`Vectors3dFromEulerAngles3dYPR`, then left = up ×
    /// forward): no facing looks down +x with up on +y; a quarter yaw turns
    /// forward onto +y (the control: the unturned forward stays on +x).
    #[test]
    fn a_flag_places_and_turns_its_effect() {
        let still = flag_transform([1.0, 2.0, 3.0], [0.0; 3]);
        assert_eq!(&still[9..], &[1.0, 2.0, 3.0]);
        assert_eq!(&still[..3], &[1.0, 0.0, 0.0]);
        assert_eq!(&still[6..9], &[0.0, 1.0, 0.0], "up of no facing is +y");
        assert_eq!(&still[3..6], &[0.0, 0.0, -1.0], "left = up × forward");
        let turned = flag_transform([0.0; 3], [std::f32::consts::FRAC_PI_2, 0.0, 0.0]);
        assert!(turned[0].abs() < 1e-6 && (turned[1] - 1.0).abs() < 1e-6, "forward {:?}", &turned[..3]);
        assert!((turned[6] + 1.0).abs() < 1e-6, "up onto −x: {:?}", &turned[6..9]);
        assert_ne!(still[..3], turned[..3]);
    }

    /// z11_valhalla's `structure_meta` markers (quaternions copied from the
    /// kit tag) through the cutscene flag's facing (`quaternion_to_euler`)
    /// and the spawn's vectors: forward is the quaternion's forward, the
    /// effect's up the quaternion's left, its left the quaternion's down.
    /// The east launch pad (`fx_launchpad_rt_04`) points up and west, away
    /// from its base at x 162; the waterfall ridge's sheet stands upright.
    /// The control: the placements' `euler_basis` of the same facing points
    /// the launch pad down into its base (the reported backwards man cannon)
    /// and lays the waterfall's up sideways.
    #[test]
    fn valhalla_markers_face_as_the_game_turns_them() {
        use blam_sim::geometry::geometry_sampling::quaternion_basis;
        use blam_sim::render::render_objects_static_lighting::euler_basis;
        use blam_sim::scenario::structure_meta_halo4::quaternion_to_euler;
        use blam_tags::math::{RealEulerAngles3d, RealQuaternion};
        let near = |a: &[f32], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        let launch_pad = RealQuaternion { i: -0.365283, j: -0.000000000000000022367137, k: -0.9308965, w: 0.00000000000000005700098 };
        let ridge = RealQuaternion { i: 0.30031478, j: -0.6461943, k: -0.63600403, w: 0.29621428 };
        let marker_2 = RealQuaternion { i: -0.13882121, j: -0.3378763, k: -0.35377556, w: 0.86105233 };
        for q in [launch_pad, ridge, marker_2] {
            let a = quaternion_to_euler(q);
            let t = flag_transform([0.0; 3], [a.yaw, a.pitch, a.roll]);
            let [forward, left, up] = quaternion_basis(q);
            assert!(near(&t[..3], forward), "forward {:?} vs the quaternion's {forward:?}", &t[..3]);
            assert!(near(&t[6..9], left), "up {:?} vs the quaternion's left {left:?}", &t[6..9]);
            assert!(near(&t[3..6], up.map(|v| -v)), "left {:?} vs the quaternion's down", &t[3..6]);
        }
        let pad = quaternion_to_euler(launch_pad);
        let t = flag_transform([162.615, 93.3352, 6.0714], [pad.yaw, pad.pitch, pad.roll]);
        assert!(t[0] < -0.7 && t[2] > 0.6, "the launch pad points up and west: {:?}", &t[..3]);
        let control = euler_basis(RealEulerAngles3d { yaw: pad.yaw, pitch: pad.pitch, roll: pad.roll });
        assert!(control[0][2] < -0.6, "the control: the placements' basis points the pad down ({:?})", control[0]);
        let a = quaternion_to_euler(ridge);
        let t = flag_transform([0.0; 3], [a.yaw, a.pitch, a.roll]);
        assert!(t[8] > 0.99, "the ridge sheet's up is the world's: {:?}", &t[6..9]);
        let control = euler_basis(RealEulerAngles3d { yaw: a.yaw, pitch: a.pitch, roll: a.roll });
        assert!(control[2][2].abs() < 0.1, "the control: the placements' basis lays it sideways ({:?})", control[2]);
    }

    /// One effect a tag a point: a second of the same tag at the same point
    /// (letter case folded) is not started; the same tag elsewhere, or
    /// another tag at the point, is; a flag with no tag starts nothing.
    #[test]
    fn one_effect_of_a_tag_stands_at_a_point() {
        let flags = [
            flag("fx\\smoke", [1.0, 0.0, 0.0]),
            flag("FX\\Smoke", [1.0, 0.0, 0.0]),
            flag("fx\\smoke", [2.0, 0.0, 0.0]),
            flag("fx\\sparks", [1.0, 0.0, 0.0]),
            flag("", [3.0, 0.0, 0.0]),
        ];
        let spawned: Vec<(&str, f32)> = spawned_flag_effects(&flags).iter().map(|f| (f.tag.path.as_str(), f.position[0])).collect();
        assert_eq!(spawned, [("fx\\smoke", 1.0), ("fx\\smoke", 2.0), ("fx\\sparks", 1.0)]);
        // The control: every flag at its own point starts every tagged one.
        let apart: Vec<Halo4AttachedAtFlag> = flags.iter().enumerate().map(|(k, f)| Halo4AttachedAtFlag { position: [k as f32 * 10.0, 0.0, 0.0], ..f.clone() }).collect();
        assert_eq!(spawned_flag_effects(&apart).len(), 4);
    }

    /// With the Halo 4 kit: z11_valhalla's launch pad beams
    /// (`valhalla_launchpad_energy_rt`'s `light_streams` event, four systems
    /// of `launchpad_tech_streams_01/02`) carry their tag's far fade, 25 over
    /// a cutoff of 40 (gone past 40 units), one particle a system (`max count`
    /// 1), each `size`·`scale`·`scale y`·`GetSizeScale` = 3·1·2.6·0.25 or
    /// 4·1·2.6·0.25 long: the effect's `global size scale` 0.25 (H4-MANCANNON:
    /// left out, the beams were four times too long, 7.8 and 10.4). The
    /// control: `main_impact`'s first system, with no far cutoff, fades never
    /// (10000).
    #[test]
    fn valhalla_launch_pad_beams_fade_with_distance() {
        use blam_sim::scenario::structure_meta_halo4::quaternion_to_euler;
        use blam_tags::math::RealQuaternion;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/firefight/ff92_valhalla/fx/energy/valhalla_launchpad_energy_rt.effect");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = crate::core::source::TagSource::LooseFolder { root: tags, game: Some(GameId::Halo4), definitions_root: definitions.clone() };
        let mut reader = FlagEffectReader::new(&source, &definitions, GameId::Halo4);
        let pad = quaternion_to_euler(RealQuaternion { i: 0.0, j: -0.365283, k: 0.0, w: 0.9308965 });
        let at = |path: &str| Halo4AttachedAtFlag { bsp: 0, position: [83.016685, 93.36719, 5.0813503], facing: [pad.yaw, pad.pitch, pad.roll], tag: TagRef { group: "effect".to_owned(), path: path.to_owned() } };
        let mut beams = reader.set(&at("levels\\firefight\\ff92_valhalla\\fx\\energy\\valhalla_launchpad_energy_rt"), 0).expect("the beams read");
        // The beams' event's four systems, the fill glow's (12 over 18) and
        // the glow disc's (none).
        let mut fades: Vec<[f32; 2]> = (0..beams.len()).map(|k| beams.system(k).far_fade).collect();
        fades.sort_by(|a, b| a[1].total_cmp(&b[1]));
        assert_eq!(fades, [[12.0, 18.0], [25.0, 40.0], [25.0, 40.0], [25.0, 40.0], [25.0, 40.0], [0.000_1, 10_000.0]]);
        let origin = beams.origin();
        let probe = crate::app::model_preview::common::view::ViewFrame { eye: [origin[0] + 12.0, origin[1], origin[2] + 2.0], forward: [-1.0, 0.0, 0.0], right: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0] };
        let streams: Vec<usize> = (0..beams.len()).filter(|&k| beams.system(k).far_fade == [25.0, 40.0]).collect();
        for k in streams {
            let live: Vec<_> = beams.live_emitters(k, &probe).into_iter().flat_map(|emitter| emitter.particles).collect();
            assert!(live.len() <= 1, "system {k}: max count 1, {} live", live.len());
            for particle in &live {
                assert!((particle.size - 1.95).abs() < 1e-3 || (particle.size - 2.6).abs() < 1e-3, "system {k}: size {}", particle.size);
            }
        }
        let impact = reader.set(&at("levels\\firefight\\ff92_valhalla\\fx\\waterfall\\main_impact"), 1).expect("the impact reads");
        assert_eq!(impact.system(0).far_fade, [0.000_1, 10_000.0], "the control: no cutoff, no fade");
    }

    /// z11_valhalla's four launch pads as `EffectsSpawnScenarioEffects` (X
    /// 0x82F05B88) and `effect_build_locations` (X 0x82F0F9D0) place them
    /// (`todo/scenario-preview/briefs/notes-f15-h4-mancannon.md` §2, §4):
    /// each flag's position, its forward (`Vectors3dFromEulerAngles3dYPR` of
    /// `quaternion_to_euler_angles` of the marker) and its up (the
    /// quaternion's left), worked from the decompiled formulas, not from
    /// this code.
    const VALHALLA_PADS: [([f32; 3], [f32; 3], [f32; 3]); 4] = [
        ([81.3696, 89.882_095, 5.1125], [0.521_36, -0.515_43, 0.680_08], [0.703_05, 0.711_14, 0.0]),
        ([83.016_685, 93.367_19, 5.081_350_3], [0.733_14, 0.0, 0.680_08], [0.0, 1.0, 0.0]),
        ([162.615, 93.3352, 6.0714], [-0.733_14, 0.0, 0.680_08], [0.0, -1.0, 0.0]),
        ([164.2566, 89.8506, 6.0902], [-0.516, -0.5208, 0.680_08], [0.710_37, -0.703_83, 0.0]),
    ];

    /// z11_valhalla's assembly (no lighting or decorators) and its source,
    /// or `None` without the Halo 4 kit.
    fn valhalla() -> Option<(Halo4LevelAssembly, LevelSource)> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4AssemblyOptions, halo4_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z11_valhalla/z11_valhalla.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\z11_valhalla\\z11_valhalla", None, &CreationOptions::default()).expect("z11_valhalla loads");
        let options = Halo4AssemblyOptions { object_lighting: false, decorators: false, light_decorators: false };
        let assembly = halo4_level_assembly_with(&level, &mut provider, &options);
        Some((assembly, LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root: definitions, kit_root: None }))
    }

    /// The launch pads' flagged effects, in spawn order.
    fn launch_pads(assembly: &Halo4LevelAssembly) -> Vec<&Halo4AttachedAtFlag> {
        spawned_flag_effects(&assembly.effects).into_iter().filter(|flag| flag.tag.path.to_ascii_lowercase().ends_with("valhalla_launchpad_energy_rt")).collect()
    }

    /// The game's place for a launch pad flag (`VALHALLA_PADS`).
    fn pad_at(position: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
        *VALHALLA_PADS.iter().find(|(at, _, _)| (0..3).all(|k| (at[k] - position[k]).abs() < 1e-3)).unwrap_or_else(|| panic!("an unknown launch pad at {position:?}"))
    }

    /// With the Halo 4 kit: each of z11_valhalla's four launch pads (two a
    /// base; two flags share the marker name `fx_launchpad_rt_02`, and the
    /// game makes one flag a marker) stands its four light streams, one
    /// particle each, at the flag (up to the turbulence's drift by the
    /// still), heading along the flag's forward (the
    /// sprayer's +x with an emission angle of 0, `initialize_particle` X
    /// 0x82BD7A28), each `size` 1.95 or 2.6 (`GetSizeScale` 0.25). The
    /// controls: the placements' convention (`euler_basis` of the same
    /// facing, the reported backwards cannon: it turns the east pads away)
    /// and the flag's up (a stream
    /// turned into the effect's own up, the user's "5 feet to the right")
    /// point elsewhere, and the sizes without the effect's share (7.8,
    /// 10.4) are not these.
    #[test]
    fn valhalla_launch_pad_streams_stand_where_the_game_puts_them() {
        use crate::app::model_preview::common::view::ViewFrame;
        use blam_sim::math::bounds::normalize;
        use blam_sim::math::bounds::transform_point;
        use blam_sim::math::bounds::transform_vector;
        use blam_sim::render::render_objects_static_lighting::euler_basis;
        use blam_tags::math::RealEulerAngles3d;
        // The most a stream drifts from its flag by the still: H4's
        // `particle_update` (the source in `particle_update.material_shader`)
        // pushes every particle by `(turbulence texel − 0.5) · strength · dt`
        // whether or not `disableVelocity` holds it, and the streams'
        // turbulence (texture `default_turbulence` by
        // `c_particle_movement_definition::postprocess_internal`, X 0x831EF4F0;
        // `SetMaterialParticleMovementState` X 0x82A7F1F0 turns it on) has a
        // strength of at most 0.05. Disabled velocity moves them not at all.
        const DRIFT: f32 = 0.5 * 1.732_051 * 0.05 * STILL_TIME;
        let Some((assembly, source)) = valhalla() else { return };
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let pads = launch_pads(&assembly);
        assert_eq!(pads.len(), 4, "two launch pads a base, a flag each");
        let tag_source = source.tag_source();
        let mut reader = FlagEffectReader::new(&tag_source, &source.definitions_root, GameId::Halo4);
        let mut sizes: Vec<f32> = Vec::new();
        let mut turned_away = 0;
        for (index, pad) in pads.iter().enumerate() {
            let (position, forward, up) = pad_at(pad.position);
            let mut set = reader.set(pad, index).expect("the launch pad reads");
            let transform = set.transform;
            let probe = ViewFrame { eye: [position[0] + 3.0, position[1] + 3.0, position[2] + 2.0], forward: [-0.6, -0.6, -0.5], right: [0.707, -0.707, 0.0], up: [0.0, 0.0, 1.0] };
            let streams: Vec<usize> = (0..set.len()).filter(|&k| set.system(k).far_fade == [25.0, 40.0]).collect();
            assert_eq!(streams.len(), 4, "the light streams event's four systems");
            let mut seen = 0;
            for k in streams {
                for emitter in set.live_emitters(k, &probe) {
                    let [f, l, u, o] = emitter.to_world;
                    let turn = |v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|a| f[a] * v[0] + l[a] * v[1] + u[a] * v[2]) };
                    for particle in &emitter.particles {
                        let local = turn(particle.position);
                        let at = transform_point(&transform, std::array::from_fn(|a| o[a] + local[a]));
                        let way = normalize(transform_vector(&transform, turn(particle.velocity)));
                        let off = std::array::from_fn::<f32, 3, _>(|a| at[a] - position[a]);
                        assert!(dot(off, off).sqrt() <= DRIFT, "pad {position:?}: a stream at {at:?}, {} from the flag (turbulence allows {DRIFT})", dot(off, off).sqrt());
                        assert!(dot(way, forward) > 0.9999, "pad {position:?}: a stream along {way:?}, the game's {forward:?}");
                        assert!(dot(way, up).abs() < 0.01, "the control: not along the flag's up {up:?}");
                        sizes.push(particle.size);
                        seen += 1;
                    }
                }
            }
            assert_eq!(seen, 4, "pad {position:?}: one particle a stream");
            let placements = euler_basis(RealEulerAngles3d { yaw: pad.facing[0], pitch: pad.facing[1], roll: pad.facing[2] })[0];
            if dot(placements, forward) < 0.5 {
                turned_away += 1;
            }
        }
        // The placements' convention agrees on the west pads (0.96, 1) and
        // turns both east pads away (0.08, 0.31): the test tells them apart.
        assert_eq!(turned_away, 2, "the control: the placements' convention turns the east pads away");
        assert_eq!(sizes.len(), 16);
        for size in sizes {
            assert!((size - 1.95).abs() < 1e-3 || (size - 2.6).abs() < 1e-3, "a stream {size} long (3 or 4 · 2.6 · 0.25)");
            let whole = size / 0.25;
            assert!(!((whole - 1.95).abs() < 1e-3 || (whole - 2.6).abs() < 1e-3), "the control: without the effect's share, {whole}");
        }
    }

    /// Every light stream's place in the world: `(system, distance from the
    /// pad)` for each live particle of `set`'s stream systems (far fade 25
    /// over 40), read from `eye`.
    fn stream_offsets(set: &mut ParticleSet, pad: [f32; 3], eye: [f32; 3]) -> Vec<f32> {
        use crate::app::model_preview::common::view::ViewFrame;
        use blam_sim::math::bounds::transform_point;
        let probe = ViewFrame { eye, forward: [-0.6, -0.6, -0.5], right: [0.707, -0.707, 0.0], up: [0.0, 0.0, 1.0] };
        let transform = set.transform;
        let streams: Vec<usize> = (0..set.len()).filter(|&k| set.system(k).far_fade == [25.0, 40.0]).collect();
        let mut out = Vec::new();
        for k in streams {
            for emitter in set.live_emitters(k, &probe) {
                let [f, l, u, o] = emitter.to_world;
                for particle in &emitter.particles {
                    let p = particle.position;
                    let at = transform_point(&transform, std::array::from_fn(|a| o[a] + f[a] * p[0] + l[a] * p[1] + u[a] * p[2]));
                    out.push((0..3).map(|a| (at[a] - pad[a]).powi(2)).sum::<f32>().sqrt());
                }
            }
        }
        out
    }

    /// With the Halo 4 kit: a launch pad's streams live forever and the
    /// game's turbulence pushes each by a constant vector (its texel is
    /// fixed by its birth), so they drift for as long as the viewer stays
    /// within their LOD; the game recycles them only when a pulse finds the
    /// location's LOD amount none (`c_particle_location::pulse` X 0x82A95EF0
    /// → `release_particles` X 0x82AB1208), after which the next pulse
    /// spawns afresh at the pad. Seen from beside the centre west pad for 60
    /// s of live clock the streams run past the bound of a 2 s drift (the
    /// control: nothing else brings them back, as in the game); one frame
    /// with the camera past `LOD out distance` (45) and 2 s back beside it,
    /// every stream is within that bound of its pad again.
    #[test]
    fn valhalla_launch_pad_streams_return_to_their_pad_past_their_lod() {
        // As `valhalla_launch_pad_streams_stand_where_the_game_puts_them`:
        // turbulence strength at most 0.05, a texel at most half off, for
        // 2 s and a frame.
        const DRIFT: f32 = 0.5 * 1.732_051 * 0.05 * (2.0 + 1.0 / 30.0);
        let Some((assembly, source)) = valhalla() else { return };
        let pads = launch_pads(&assembly);
        let (index, pad) = pads.iter().enumerate().find(|(_, flag)| (flag.position[0] - 83.016_685).abs() < 1e-3).expect("the centre west launch pad");
        let tag_source = source.tag_source();
        let mut reader = FlagEffectReader::new(&tag_source, &source.definitions_root, GameId::Halo4);
        let mut set = reader.set(pad, index).expect("the launch pad reads");
        let at = pad.position;
        let near = [at[0] + 3.0, at[1] + 3.0, at[2] + 2.0];
        let far = [at[0] + 60.0, at[1], at[2] + 10.0];
        let frame = 1.0 / 30.0;
        let mut time = STILL_TIME;
        let mut run = |set: &mut ParticleSet, seconds: f32, eye: [f32; 3]| {
            for _ in 0..(seconds / frame).round() as usize {
                time += frame;
                set.advance_to(time, eye);
            }
        };
        run(&mut set, 60.0, near);
        let lingering = stream_offsets(&mut set, at, near);
        assert_eq!(lingering.len(), 4, "the four streams live on beside the pad");
        let most = lingering.iter().copied().fold(0.0f32, f32::max);
        assert!(most > DRIFT, "the control: after 60 s beside the pad the streams drift {most} (bound of 2 s: {DRIFT})");
        run(&mut set, frame, far);
        run(&mut set, 2.0, near);
        let back = stream_offsets(&mut set, at, near);
        assert_eq!(back.len(), 4, "the streams spawn again back within their LOD");
        assert!(back.iter().all(|&d| d <= DRIFT), "past their LOD and back, the streams sit {back:?} from the pad (bound {DRIFT})");
    }

    /// The centre west launch pad's set, freshly read, after `frames` frames
    /// past the still with `throttle`, every frame drawn from `camera` (its
    /// view handed back as the game's visibility flags are): the number of
    /// light-stream particles left.
    fn streams_after(
        reader: &mut FlagEffectReader<'_>,
        (index, pad): (usize, &Halo4AttachedAtFlag),
        throttle: ParticleThrottle,
        camera: crate::app::model_preview::next::camera::FreeCamera,
        frames: usize,
    ) -> usize {
        let mut set = reader.set(pad, index).expect("the launch pad reads");
        set.set_throttle(throttle);
        let eye = [camera.position.x, camera.position.y, camera.position.z];
        let planes = camera.view([640, 408]).frustum();
        let mut time = STILL_TIME;
        for _ in 0..frames {
            set.set_drawn_view(Some(&planes));
            time += 1.0 / 30.0;
            set.advance_to(time, eye);
        }
        // What lives, not what `submit` would draw from this view (an
        // off-screen emitter that continues still simulates, undrawn).
        set.set_drawn_view(None);
        stream_offsets(&mut set, pad.position, eye).len()
    }

    /// z11_valhalla's centre west launch pad and its spawn index.
    fn centre_west_pad(assembly: &Halo4LevelAssembly) -> (usize, &Halo4AttachedAtFlag) {
        launch_pads(assembly).into_iter().enumerate().find(|(_, flag)| (flag.position[0] - 83.016_685).abs() < 1e-3).expect("the centre west launch pad")
    }

    /// With the Halo 4 kit: z11_valhalla's throttle (`default_mp_big` entry
    /// 0: `effect lod distance scale` 1, `disable particles continue
    /// offscreen`) stops the launch pads' `continue when offscreen`, so
    /// with the camera beside the pad looking away (the pad behind it, its
    /// emitters' spheres out of the view `c_particle_emitter::submit` tests)
    /// a frame later the streams are released (`c_particle_location::pulse`
    /// X 0x82A95EF0). Controls: looking at the pad they stay; looking away
    /// with no throttle (`continue` honoured) they stay; a scenario with no
    /// throttle reads as none.
    #[test]
    fn valhalla_launch_pad_streams_are_released_off_the_screen() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        let Some((assembly, source)) = valhalla() else { return };
        let tag_source = source.tag_source();
        let throttle = h4_particle_throttle(&TagReader::new(&tag_source), "levels\\multi\\z11_valhalla\\z11_valhalla");
        assert_eq!(throttle, ParticleThrottle::of(1.0, true), "default_mp_big's entry 0");
        assert_eq!(h4_particle_throttle(&TagReader::new(&tag_source), "levels\\multi\\no_such_level\\no_such_level"), ParticleThrottle::NONE, "the control: no scenario: the rasterizer globals' `globals\\defaults\\default` entry 0 (scale 1, motion blur off only)");
        let pad = centre_west_pad(&assembly);
        let at = pad.1.position;
        let mut reader = FlagEffectReader::new(&tag_source, &source.definitions_root, GameId::Halo4);
        let towards = (-3.0f32).atan2(-3.0);
        let camera = |yaw: f32| FreeCamera { position: engine_point([at[0] + 3.0, at[1] + 3.0, at[2] + 2.0]), yaw, pitch: -0.3, fov_y: 0.0, speed: 1.0 };
        assert_eq!(streams_after(&mut reader, pad, throttle, camera(towards), 2), 4, "the control: in view, the streams stay");
        assert_eq!(streams_after(&mut reader, pad, throttle, camera(towards + std::f32::consts::PI), 2), 0, "off the screen under the throttle, released");
        assert_eq!(streams_after(&mut reader, pad, ParticleThrottle::NONE, camera(towards + std::f32::consts::PI), 2), 4, "the control: no throttle, they continue off the screen");
    }

    /// With the Halo 4 kit: `x_distance_lod_scale` scales the distance the
    /// launch pads' LOD (out at 45) is read at. Seen from 30 units under no
    /// throttling (scale 1, the built-in entry 0 and valhalla's) the streams
    /// stay; under a throttle of `effect lod distance scale` 0.5 (scale 2,
    /// 60 units) the next pulse finds no LOD and releases them (the control).
    #[test]
    fn valhalla_launch_pad_lod_distance_takes_the_throttles_scale() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        let Some((assembly, source)) = valhalla() else { return };
        let tag_source = source.tag_source();
        let pad = centre_west_pad(&assembly);
        let at = pad.1.position;
        let mut reader = FlagEffectReader::new(&tag_source, &source.definitions_root, GameId::Halo4);
        // 30 units east, looking back at the pad.
        let camera = FreeCamera { position: engine_point([at[0] + 30.0, at[1], at[2]]), yaw: std::f32::consts::PI, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
        assert_eq!(streams_after(&mut reader, pad, ParticleThrottle::NONE, camera, 2), 4, "no throttling: within the LOD at 30");
        assert_eq!(streams_after(&mut reader, pad, ParticleThrottle::of(0.5, false), camera, 2), 0, "the control: scale 2 reads 60, past 45");
    }

    /// With the Halo 4 kit and a GPU: the user's 321 view of z11_valhalla's
    /// west base (camera 87.51, 93.62, 8.34, yaw 3.118, pitch −0.904: the
    /// screenshot's player start and centre launch pad fit it to a pixel).
    /// The pixels the two west launch pads' sets change (the frame with
    /// them against the frame without them, bloom dropped so nothing
    /// spreads) lie on each pad's launch line: near the pad within the
    /// glows' reach (2.2 units), farther out within 0.8 units of the line
    /// `pad + t·forward`, and no farther than t = 6.5 (streaks 1.95 and 2.6;
    /// at the four-times size they ran past 20). The control: the pixels
    /// out along the launch line are not those of the pads' up axes (the
    /// user's sideways streak).
    #[test]
    fn valhalla_launch_pad_streaks_lie_along_the_launch_line() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::camera::free::FREE_CAMERA_FOV_Y;
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, engine_point, visible_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::stages::{FrameDesc, run_frame};
        const SIZE: [u32; 2] = [640, 408];
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z11_valhalla/z11_valhalla.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let Some(gpu) = device::gpu_for("valhalla_launch_pad_streaks_lie_along_the_launch_line") else { return };
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo4,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\z11_valhalla\\z11_valhalla".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("z11_valhalla loads");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let effects = halo4.effects.as_ref().expect("z11_valhalla starts its flagged effects");
        // The west pads' sets (x under 100) and their game places.
        let west: Vec<&H4EffectSet> = effects.sets.iter().filter(|set| set.name.contains("valhalla_launchpad_energy_rt") && set.place[0] < 100.0).collect();
        assert_eq!(west.len(), 2, "the two west launch pads");
        let lines: Vec<([f32; 3], [f32; 3], [f32; 3])> = west.iter().map(|set| pad_at(set.place)).collect();
        let pads: Vec<u32> = west.iter().flat_map(|set| set.instances.iter().copied()).collect();
        let camera = FreeCamera { position: engine_point([87.51, 93.62, 8.34]), yaw: 3.118, pitch: -0.904, fov_y: FREE_CAMERA_FOV_Y, speed: 1.0 };
        let view = camera.view(SIZE);
        // The sets are composed from the overview camera, past the pads' LOD
        // (REACH-FX-AUDIT's lockstep): as in the app, 2 s of the live clock
        // from this camera spawn them.
        for step in 1..=60 {
            let dt = 1.0 / 30.0;
            crate::app::model_preview::next::level::debug_frame::advance_level(&loaded.scene, &camera, SIZE, crate::app::model_preview::next::level::debug_frame::LevelMoment { time: step as f32 * dt, dt });
        }
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let mut draw = |with_pads: bool| -> Vec<u8> {
            let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut walk);
            if !with_pads {
                visible.visible.instances.retain(|&(i, _)| !pads.contains(&i));
            }
            let mut frame: FrameDesc = loaded.scene.frame(DebugColour::Game);
            frame.stages.retain(|stage| !stage.name.starts_with("halo4 bloom"));
            let targets = SceneTargets::new(gpu, SIZE);
            let mut last = Vec::new();
            for _ in 0..12 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible.visible, &mut caches, &view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = shot.ldr;
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last
        };
        let with = draw(true);
        let without = draw(false);
        // A world point's pixel, top row 0 (the read-back runs bottom up).
        let pixel = |p: [f32; 3]| -> Option<[f32; 2]> {
            let c = view.clip(p);
            (c[3] > 1e-4).then(|| [(c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (1.0 - c[1] / c[3]) * 0.5 * SIZE[1] as f32])
        };
        let right = camera.right();
        // A polyline of `pad + t·axis`, t from −1.5 to 6.5, with each
        // point's reach in pixels (2.2 units by the pad, 0.8 beyond 1.5).
        let polyline = |at: [f32; 3], axis: [f32; 3]| -> Vec<(f32, [f32; 2], f32)> {
            (0..=160)
                .filter_map(|step| {
                    let t = -1.5 + step as f32 * 0.05;
                    let p: [f32; 3] = std::array::from_fn(|k| at[k] + axis[k] * t);
                    let reach = if t < 1.5 { 2.2 } else { 0.8 };
                    let side: [f32; 3] = std::array::from_fn(|k| p[k] + right[k] * reach);
                    let (a, b) = (pixel(p)?, pixel(side)?);
                    Some((t, a, ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()))
                })
                .collect()
        };
        let launch: Vec<_> = lines.iter().map(|&(at, forward, _)| polyline(at, forward)).collect();
        let sideways: Vec<_> = lines.iter().map(|&(at, _, up)| polyline(at, up)).collect();
        // The nearest point of `lines` to `q`: its t and whether `q` is
        // within its reach.
        let nearest = |lines: &[Vec<(f32, [f32; 2], f32)>], q: [f32; 2]| -> Option<(f32, bool)> {
            lines
                .iter()
                .flatten()
                .map(|&(t, a, reach)| {
                    let d = ((a[0] - q[0]).powi(2) + (a[1] - q[1]).powi(2)).sqrt();
                    (d, t, d <= reach.max(2.0))
                })
                .min_by(|x, y| x.0.total_cmp(&y.0))
                .map(|(_, t, within)| (t, within))
        };
        let (mut changed, mut off_line, mut out_along, mut out_sideways) = (0usize, 0usize, 0usize, 0usize);
        let width = SIZE[0] as usize;
        for (index, (a, b)) in with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0.iter()).enumerate() {
            if (0..3).all(|k| a[k].abs_diff(b[k]) <= 8) {
                continue;
            }
            changed += 1;
            let q = [(index % width) as f32 + 0.5, (SIZE[1] as usize - 1 - index / width) as f32 + 0.5];
            match nearest(&launch, q) {
                Some((t, true)) => {
                    if t >= 1.5 {
                        out_along += 1;
                        if nearest(&sideways, q).is_some_and(|(t, within)| within && t >= 1.5) {
                            out_sideways += 1;
                        }
                    }
                }
                _ => off_line += 1,
            }
        }
        println!("z11_valhalla 321: {changed} px changed by the west pads, {off_line} off their launch lines, {out_along} out along them ({out_sideways} also on their up axes)");
        assert!(changed >= 200, "the west pads draw ({changed} px)");
        assert!(off_line * 50 <= changed, "{off_line} of {changed} changed pixels lie off the launch lines (or past t = 6.5)");
        assert!(out_along >= 50, "the streaks run out along the launch lines ({out_along} px)");
        assert!(out_sideways * 5 <= out_along, "the control: {out_sideways} of {out_along} would also fit the pads' up axes");
    }

    /// With the Halo 4 kit and a GPU: the user's 342 view of z11_valhalla's
    /// east base (camera 165.43, 84.81, 10.92, yaw 2.054, pitch −0.42: the
    /// south pad's disc fits it). On the live clock the launch pads'
    /// streams drift with the game's turbulence for as long as a pad stays on
    /// the screen within its LOD (`particle_update`'s push; nothing recycles a
    /// particle that lives forever); z11_valhalla's throttle (`disable
    /// particles continue offscreen`) releases them the first frame a pad is
    /// off the screen (`c_particle_location::pulse` X 0x82A95EF0). After 90 s
    /// watching the pads, one frame looking away and 2 s back, the pixels
    /// the two east pads' sets change (bloom dropped) lie on their launch
    /// lines as in `valhalla_launch_pad_streaks_lie_along_the_launch_line`.
    /// The control: the same 92 s with no look away leaves pixels off the
    /// lines (the user's scattered streaks and the glow on the rocks).
    #[test]
    fn valhalla_east_pads_come_back_to_their_launch_lines_after_a_look_away() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::camera::free::FREE_CAMERA_FOV_Y;
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, engine_point, visible_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::stages::{FrameDesc, run_frame};
        const SIZE: [u32; 2] = [640, 408];
        const FRAME: f32 = 1.0 / 30.0;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z11_valhalla/z11_valhalla.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let Some(gpu) = device::gpu_for("valhalla_east_pads_come_back_to_their_launch_lines_after_a_look_away") else { return };
        let camera = FreeCamera { position: engine_point([165.43, 84.81, 10.92]), yaw: 2.054, pitch: -0.42, fov_y: FREE_CAMERA_FOV_Y, speed: 1.0 };
        let away = FreeCamera { yaw: 2.054 + std::f32::consts::PI, ..camera };
        // Off the launch lines after `seconds` on the clock watching the
        // pads, with or without one frame looking away 2 s before the end.
        let stray = |look_away: bool| -> (usize, usize) {
            let request = LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game: GameId::Halo4,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "levels\\multi\\z11_valhalla\\z11_valhalla".to_owned(),
                document: None,
                selection: None,
            };
            let loaded = load_level(request).expect("z11_valhalla loads");
            let effects = loaded.scene.halo4.as_ref().and_then(|h| h.effects.as_ref()).expect("z11_valhalla starts its flagged effects");
            let east: Vec<&H4EffectSet> = effects.sets.iter().filter(|set| set.name.contains("valhalla_launchpad_energy_rt") && set.place[0] > 100.0).collect();
            assert_eq!(east.len(), 2, "the two east launch pads");
            let lines: Vec<([f32; 3], [f32; 3], [f32; 3])> = east.iter().map(|set| pad_at(set.place)).collect();
            let pads: Vec<u32> = east.iter().flat_map(|set| set.instances.iter().copied()).collect();
            let total = (92.0 / FRAME).round() as usize;
            let turn = total - (2.0 / FRAME).round() as usize;
            for step in 1..=total {
                let seen = if look_away && step == turn { &away } else { &camera };
                advance_level(&loaded.scene, seen, SIZE, LevelMoment { time: step as f32 * FRAME, dt: FRAME });
            }
            let view = camera.view(SIZE);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let mut draw = |with_pads: bool| -> Vec<u8> {
                let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
                let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut walk);
                if !with_pads {
                    visible.visible.instances.retain(|&(i, _)| !pads.contains(&i));
                }
                let mut frame: FrameDesc = loaded.scene.frame(DebugColour::Game);
                frame.stages.retain(|stage| !stage.name.starts_with("halo4 bloom"));
                let targets = SceneTargets::new(gpu, SIZE);
                let mut last = Vec::new();
                for _ in 0..12 {
                    let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible.visible, &mut caches, &view, encoder, &targets));
                    let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                    last = shot.ldr;
                    if settled {
                        break;
                    }
                    caches.pipelines.wait_idle();
                }
                last
            };
            let (with, without) = (draw(true), draw(false));
            let pixel = |p: [f32; 3]| -> Option<[f32; 2]> {
                let c = view.clip(p);
                (c[3] > 1e-4).then(|| [(c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (1.0 - c[1] / c[3]) * 0.5 * SIZE[1] as f32])
            };
            let right = camera.right();
            let launch: Vec<(f32, [f32; 2], f32)> = lines
                .iter()
                .flat_map(|&(at, forward, _)| {
                    (0..=160).filter_map(move |step| {
                        let t = -1.5 + step as f32 * 0.05;
                        let p: [f32; 3] = std::array::from_fn(|k| at[k] + forward[k] * t);
                        let reach = if t < 1.5 { 2.2 } else { 0.8 };
                        let side: [f32; 3] = std::array::from_fn(|k| p[k] + right[k] * reach);
                        let (a, b) = (pixel(p)?, pixel(side)?);
                        Some((t, a, ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()))
                    })
                })
                .collect();
            let (mut changed, mut off) = (0usize, 0usize);
            let width = SIZE[0] as usize;
            for (index, (a, b)) in with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0.iter()).enumerate() {
                if (0..3).all(|k| a[k].abs_diff(b[k]) <= 8) {
                    continue;
                }
                changed += 1;
                let q = [(index % width) as f32 + 0.5, (SIZE[1] as usize - 1 - index / width) as f32 + 0.5];
                let on_line = launch.iter().any(|&(_, a, reach)| ((a[0] - q[0]).powi(2) + (a[1] - q[1]).powi(2)).sqrt() <= reach.max(2.0));
                if !on_line {
                    off += 1;
                }
            }
            (changed, off)
        };
        let (changed, off) = stray(true);
        println!("z11_valhalla 342 after a look away: {changed} px changed by the east pads, {off} off their launch lines");
        assert!(changed >= 200, "the east pads draw ({changed} px)");
        assert!(off * 50 <= changed, "{off} of {changed} changed pixels lie off the launch lines after the look away");
        let (changed, off) = stray(false);
        println!("z11_valhalla 342 watched for 92 s: {changed} px changed, {off} off the launch lines");
        // Over 5% off (2.5× the look-away's 2% bound): the game's emitter
        // draw cull (`submit`, MCC `sub_1407172F0`) leaves out an emitter
        // whose sphere misses the view, and its drifted strays with it.
        assert!(off * 20 > changed, "the control: 92 s on the screen drifts the streams off their lines ({off} of {changed})");
    }

    /// With the Halo 4 kit: the level as the app loads it (`load_level`, the
    /// sets composed from the overview camera, then the live clock through
    /// `advance_level`). Beside the centre west pad (3.6 units, in view) 2 s
    /// of clock at 30 frames a second make its four streams, at the pad
    /// within the drift since the compose's pre-roll (they are made there,
    /// so pre-roll + 2 s of it); the control: 2 s seen from 80 units (past `LOD
    /// out distance` 45) makes none. The counts after composing and after
    /// each phase print, to tell a set that never spawns from one released.
    #[test]
    fn valhalla_level_pads_spawn_on_the_live_clock() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::level::debug_frame::{LevelMoment, advance_level, engine_point};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        const FRAME: f32 = 1.0 / 30.0;
        // The streams were made in the compose's pre-roll and have lived
        // through it and the 2 s since: at most that long's drift.
        const DRIFT: f32 = 0.5 * 1.732_051 * 0.05 * (blam_sim::effects::particles::PRE_ROLL + 2.0);
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z11_valhalla/z11_valhalla.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let pad = [83.016_685f32, 93.367_19, 5.081_350_3];
        let towards = (-3.0f32).atan2(-3.0);
        let near = FreeCamera { position: engine_point([pad[0] + 3.0, pad[1] + 3.0, pad[2] + 2.0]), yaw: towards, pitch: -0.3, fov_y: 0.0, speed: 1.0 };
        let far = FreeCamera { position: engine_point([pad[0] + 80.0, pad[1], pad[2] + 2.0]), yaw: std::f32::consts::PI, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
        let streams = |camera: FreeCamera| -> Vec<f32> {
            let request = LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game: GameId::Halo4,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "levels\\multi\\z11_valhalla\\z11_valhalla".to_owned(),
                document: None,
                selection: None,
            };
            let loaded = load_level(request).expect("z11_valhalla loads");
            let effects = loaded.scene.halo4.as_ref().and_then(|h| h.effects.as_ref()).expect("z11_valhalla starts its flagged effects");
            let index = effects
                .sets
                .iter()
                .position(|set| set.name.contains("valhalla_launchpad_energy_rt") && (0..3).all(|k| (set.place[k] - pad[k]).abs() < 1e-3))
                .expect("the centre west pad's set");
            let eye = [camera.position.x, camera.position.y, camera.position.z];
            let count = |what: &str| {
                let offsets = effects.layer.feeds[index].with_set(|set| stream_offsets(set, pad, eye));
                let time = effects.layer.feeds[index].with_set(|set| set.time());
                println!("  {what}: set at {time} s, {} streams {offsets:?}", offsets.len());
                offsets
            };
            count("composed");
            for step in 1..=(2.0 / FRAME) as usize {
                advance_level(&loaded.scene, &camera, [640, 408], LevelMoment { time: step as f32 * FRAME, dt: FRAME });
            }
            count("after 2 s")
        };
        println!("beside the pad:");
        let beside = streams(near);
        assert_eq!(beside.len(), 4, "beside the pad on the live clock its four streams live");
        assert!(beside.iter().all(|&d| d <= DRIFT), "at the pad within the drift since the pre-roll ({DRIFT}): {beside:?}");
        println!("80 units off:");
        assert!(streams(far).is_empty(), "the control: past its LOD the pad makes none");
    }

    /// With the Halo 4 kit: the user's 349–351 camera beside the south-east
    /// pad (165.56, 90.32, 6.97), turning right until the pad leaves the
    /// view. The game culls an emitter when the sphere `submit` tests (its
    /// place, radius from `calc_bounding_radius` X 0x83823978: 0.34–0.46
    /// for these streams, not the tag's 0.17 estimate) is wholly outside the
    /// view, and valhalla's throttle then releases it: the streak goes with
    /// its emitter even where its length still crosses the frame. With the
    /// pad 0.3 units past the view's edge (inside the game's radius) the
    /// streams stay; the control, 0.6 units past it, releases them.
    #[test]
    fn valhalla_pad_streams_stay_while_their_emitters_sphere_is_in_view() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        let Some((assembly, source)) = valhalla() else { return };
        let tag_source = source.tag_source();
        let throttle = h4_particle_throttle(&TagReader::new(&tag_source), "levels\\multi\\z11_valhalla\\z11_valhalla");
        let (index, pad) = launch_pads(&assembly).into_iter().enumerate().find(|(_, flag)| (flag.position[0] - 164.2566).abs() < 1e-3).expect("the south-east launch pad");
        let at = pad.position;
        let eye = [165.56, 90.32, 6.97];
        let camera = |yaw: f32| FreeCamera { position: engine_point(eye), yaw, pitch: -0.1, fov_y: 0.0, speed: 1.0 };
        // How far past the view's edges the pad stands, for a yaw.
        let outside = |yaw: f32| camera(yaw).view([640, 408]).frustum().iter().map(|p| p[0] * at[0] + p[1] * at[1] + p[2] * at[2] - p[3]).fold(f32::MIN, f32::max);
        let facing = (at[1] - eye[1]).atan2(at[0] - eye[0]);
        // Turn right (yaw down) from facing the pad until it is `past` out.
        let turned = |past: f32| {
            let mut yaw = facing;
            while outside(yaw) < past {
                yaw -= 0.001;
            }
            yaw
        };
        let mut reader = FlagEffectReader::new(&tag_source, &source.definitions_root, GameId::Halo4);
        assert_eq!(streams_after(&mut reader, (index, pad), throttle, camera(turned(0.3)), 2), 4, "0.3 past the edge, inside the game's sphere: kept");
        assert_eq!(streams_after(&mut reader, (index, pad), throttle, camera(turned(0.6)), 2), 0, "the control: 0.6 past it, released");
    }

    /// With the Halo 4 kit: z11_valhalla's `main_falls` flag (the top of the
    /// falls, 170.45, 114.71, 23.98) seen from the user's spot below
    /// (142.05, 89.55, 11.11), pitched down until the top emitter is past the
    /// view's edge by more than the game's emitter sphere (≈13.8 from
    /// `calc_bounding_radius`) while the falls' foot stays in view. Its
    /// systems `freeze when offscreen` and their `continue` is voided by
    /// valhalla's throttle: the game neither moves nor releases them, and
    /// `c_particle_emitter::submit` (MCC `sub_1407172F0`) draws nothing of an
    /// emitter whose sphere is out of view. So no frozen sheet is seen: no
    /// emitter is drawn. The control: the same set with no drawn view handed
    /// back (the rule before) draws them; turned back up so the top is in
    /// view, they are drawn again.
    #[test]
    fn valhalla_falls_off_screen_freeze_unseen() {
        use crate::app::model_preview::common::view::ViewFrame;
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        let Some((assembly, source)) = valhalla() else { return };
        let tag_source = source.tag_source();
        let throttle = h4_particle_throttle(&TagReader::new(&tag_source), "levels\\multi\\z11_valhalla\\z11_valhalla");
        let spawned = spawned_flag_effects(&assembly.effects);
        let (index, falls) = spawned.iter().enumerate().find(|(_, flag)| flag.tag.path.to_ascii_lowercase().ends_with("main_falls")).expect("the falls' flag");
        let top = falls.position;
        let foot = [169.137_8f32, 112.844_44, 4.060_683_7];
        let eye = [142.05f32, 89.55, 11.11];
        let yaw = (foot[1] - eye[1]).atan2(foot[0] - eye[0]);
        let camera = |pitch: f32| FreeCamera { position: engine_point(eye), yaw, pitch, fov_y: 0.0, speed: 1.0 };
        let past = |pitch: f32, p: [f32; 3]| camera(pitch).view([640, 408]).frustum().iter().map(|q| q[0] * p[0] + q[1] * p[1] + q[2] * p[2] - q[3]).fold(f32::MIN, f32::max);
        let mut reader = FlagEffectReader::new(&tag_source, &source.definitions_root, GameId::Halo4);
        // The game's sphere for these emitters (ranged self-acceleration 0..1
        // less air friction 0.5 makes it ≈13.8, gravity not in it).
        let radius = {
            let set = reader.set(falls, index).expect("the falls read");
            (0..set.len()).map(|k| set.system(k).largest_bounding_radius()).fold(0.0, f32::max)
        };
        println!("main_falls culling radius {radius}");
        let mut pitch = 0.0f32;
        // The emitters stand up to ≈1.03 off the flag (their translational
        // offsets (1, −0.25, 0) and (1, 0.5, 0)), and `submit` tests the
        // sphere at the emitter: past the radius by more than that.
        while past(pitch, top) < radius + 1.5 {
            pitch -= 0.005;
            assert!(pitch > -1.5, "no pitch puts the top past its sphere");
        }
        assert!(past(pitch, foot) < 0.0, "the falls' foot stays in view");
        let mut drawn = |planes: Option<Vec<[f32; 4]>>| -> usize {
            let mut set = reader.set(falls, index).expect("the falls read");
            set.set_throttle(throttle);
            set.set_drawn_view(planes.as_deref());
            let probe = ViewFrame { eye, forward: [0.7, 0.7, 0.0], right: [0.7, -0.7, 0.0], up: [0.0, 0.0, 1.0] };
            // Its own-material emitters and its gen3 quads, whichever it draws with.
            let transform = set.transform;
            let live: usize = (0..set.len())
                .map(|k| {
                    let emitters = set.live_emitters(k, &probe);
                    for emitter in &emitters {
                        // Where each drawn emitter's particles are, in the world, and how far past
                        // the drawn view's planes the first one is (a world system's frame is the set's).
                        let [f, l, u, o] = emitter.to_world;
                        if let Some(particle) = emitter.particles.first() {
                            let p = particle.position;
                            let local: [f32; 3] = std::array::from_fn(|a| o[a] + f[a] * p[0] + l[a] * p[1] + u[a] * p[2]);
                            let world = blam_sim::math::bounds::transform_point(&transform, local);
                            let outside = planes.as_ref().map(|planes| planes.iter().map(|q| q[0] * world[0] + q[1] * world[1] + q[2] * world[2] - q[3]).collect::<Vec<f32>>());
                            println!("  system {k}: drawn, emitter at {:?} (world {:?}), a particle at {world:?}, past the planes {outside:?}", o, blam_sim::math::bounds::transform_point(&transform, o));
                        }
                    }
                    emitters.len()
                })
                .sum();
            let quads: usize = set.quads(&probe).iter().map(|q| q.corners.len()).sum();
            live + quads
        };
        let looking_down = drawn(Some(camera(pitch).view([640, 408]).frustum()));
        let unculled = drawn(None);
        let looking_up = drawn(Some(camera(0.25).view([640, 408]).frustum()));
        println!("main_falls emitters drawn: top out of view {looking_down}, no view {unculled}, top in view {looking_up}");
        assert!(unculled > 0, "the control: with no view the falls draw");
        assert_eq!(looking_down, 0, "the top emitter out of view: none of its emitters is drawn");
        assert!(past(0.25, top) < 0.0 && looking_up > 0, "back in view, drawn again");
    }

    /// Every location, `gravity` included, sits at the flag's origin on the
    /// flag's own axes: the spawn's one effect vector is the flag, and a
    /// name no vector carries falls back to it (`effect_build_locations`).
    #[test]
    fn every_location_takes_the_flag() {
        let names = vec![String::new(), "Gravity".to_owned(), "up".to_owned(), "smoke_marker".to_owned()];
        let markers = flag_markers(&names);
        assert_eq!(markers.len(), 4);
        assert!(markers.iter().all(|m| m.position == [0.0; 3] && m.scale == 1.0 && m.axes == IDENTITY_AXES));
        assert_eq!(markers.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["", "Gravity", "up", "smoke_marker"]);
        assert!(flag_markers(&[]).is_empty(), "the control: no names, no markers");
    }

    /// A probe's SH lands in the quads' constants (the DC terms in row 0);
    /// no SH, no light.
    #[test]
    fn scenery_quads_take_their_objects_probe() {
        let mut sh = [[0.0f32; 9]; 3];
        sh[0][0] = 0.5;
        sh[2][0] = 0.25;
        let lit = scenery_lighting(&sh);
        assert_eq!(lit[0], [0.5, 0.0, 0.25, 0.0]);
        assert_eq!(scenery_lighting(&[[0.0; 9]; 3]), [[0.0; 4]; 10]);
    }

    /// The stage draws exactly the sets' instances from the view given, and
    /// there is none with nothing to draw.
    #[test]
    fn the_stage_holds_every_set() {
        let empty = H4Effects {
            sets: Vec::new(),
            layer: EffectsLayer::attach(Vec::new(), &mut Scene::default(), &View::default(), None),
            parts: H4ParticleParts::attach(
                &EffectsLayer::attach(Vec::new(), &mut Scene::default(), &View::default(), None),
                &mut Scene::default(),
                &mut H4Shaders::new(&crate::core::source::TagSource::LooseFolder { root: std::path::PathBuf::new(), game: Some(GameId::Halo4), definitions_root: std::path::PathBuf::new() }),
                &View::default(),
                None,
                DepthConvention::Direct,
            ),
            strips: None,
            counts: H4EffectCounts::default(),
            notes: Vec::new(),
            collision_heap: None,
        };
        assert!(empty.stage(View::default()).is_none());
        let mut effects = empty;
        effects.sets.push(H4EffectSet { name: "a".to_owned(), source: H4EffectSource::Flag(0), place: [0.0; 3], instances: vec![4, 5] });
        effects.sets.push(H4EffectSet { name: "b".to_owned(), source: H4EffectSource::Scenery(2), place: [0.0; 3], instances: vec![9] });
        let stage = effects.stage(View::default()).expect("a stage");
        assert_eq!(stage.name, "particles");
        assert_eq!(stage.targets.color, [TargetRef::Hdr]);
        assert!(stage.depth_read_only);
        let visible = stage.view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.clone());
        assert_eq!(visible, Some(vec![(4, 1.0), (5, 1.0), (9, 1.0)]));
    }

    /// With the Halo 4 kit: `ca_warhouse`'s flagged effects (its
    /// `structure_meta` markers, 2-h4 §8.7) start, read and run to the
    /// still: some set has Halo 4 own-material systems with live particles
    /// seen from six units off. Controls: the list doubled starts no more
    /// (one a tag a point); a missing effect refuses. The counts print.
    #[test]
    fn warhouse_flagged_effects_run_to_the_still() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4AssemblyOptions, halo4_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::common::view::ViewFrame;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_warhouse/ca_warhouse.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\ca_warhouse\\ca_warhouse", None, &CreationOptions::default()).expect("ca_warhouse loads");
        let options = Halo4AssemblyOptions { object_lighting: false, decorators: false, light_decorators: false };
        let assembly = halo4_level_assembly_with(&level, &mut provider, &options);
        let spawned = spawned_flag_effects(&assembly.effects);
        let doubled: Vec<Halo4AttachedAtFlag> = assembly.effects.iter().chain(assembly.effects.iter()).cloned().collect();
        println!("ca_warhouse: {} flagged effects, {} spawned", assembly.effects.len(), spawned.len());
        assert!(!spawned.is_empty(), "ca_warhouse starts no flagged effect");
        assert_eq!(spawned_flag_effects(&doubled).len(), spawned.len(), "the doubled list starts no more");
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root: definitions.clone(), kit_root: None };
        let tag_source = source.tag_source();
        let mut reader = FlagEffectReader::new(&tag_source, &definitions, GameId::Halo4);
        let (mut read, mut own, mut live, mut failures) = (0usize, 0usize, 0usize, Vec::new());
        for (index, flag) in spawned.iter().enumerate() {
            let mut set = match reader.set(flag, index) {
                Ok(set) => set,
                Err(why) => {
                    failures.push(why);
                    continue;
                }
            };
            read += 1;
            let origin = set.origin();
            let eye = [origin[0] - 6.0, origin[1], origin[2] + 1.0];
            let probe = ViewFrame { eye, forward: [1.0, 0.0, 0.0], right: [0.0, -1.0, 0.0], up: [0.0, 0.0, 1.0] };
            for system in 0..set.len() {
                if set.own_material(system) {
                    own += 1;
                    live += set.live_emitters(system, &probe).iter().map(|emitter| emitter.particles.len()).sum::<usize>();
                }
            }
        }
        failures.dedup();
        println!("ca_warhouse: {read} sets read, {own} own-material systems, {live} live particles; failures {:?}", failures.iter().take(5).collect::<Vec<_>>());
        assert!(read > 0, "no flagged effect read into a set");
        assert!(own > 0, "no Halo 4 own-material system among the flagged effects");
        assert!(live > 0, "nothing in flight at the still's moment");
        let missing = Halo4AttachedAtFlag { tag: TagRef { group: "effect".to_owned(), path: "fx\\no\\such\\effect".to_owned() }, ..spawned[0].clone() };
        assert!(reader.set(&missing, 0).is_err(), "the control: a missing effect refuses");
    }

    /// With the Halo 4 kit and a GPU: `ca_warhouse`'s particles drawn through
    /// the level frame change the picture from a camera six units behind
    /// one of up to six sets (the frame with the per-view particle stage
    /// against the frame without it). The control: the stage kept with an
    /// empty visible set must equal the frame without it.
    #[test]
    fn warhouse_particles_change_the_level_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, engine_point, visible_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::stages::{FrameDesc, run_frame};
        const SIZE: [u32; 2] = [640, 360];
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_warhouse/ca_warhouse.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let Some(gpu) = device::gpu_for("warhouse_particles_change_the_level_picture") else { return };
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo4,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\ca_warhouse\\ca_warhouse".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("ca_warhouse loads");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        for note in halo4.notes.iter().filter(|n| n.contains("effect") || n.contains("particle")).take(12) {
            println!("NOTE {note}");
        }
        // The particle instances, from the frame's visible set (the sorted
        // transparents draw them: `TRANSPARENTS_SELECT`).
        use crate::app::model_preview::next::games::halo4::level_frame::{LEVEL_TAGS, TRANSPARENTS_SELECT};
        use crate::app::model_preview::next::scene::DrawableTags;
        let start = crate::app::model_preview::next::level::scene_build::starting_camera(&loaded.scene.scene);
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let seen = visible_level(&loaded.level, &loaded.scene, &start, SIZE, true, &mut walk);
        let frame = loaded.scene.frame(DebugColour::Game);
        assert!(!frame.stages.iter().any(|stage| stage.name == "particles"), "no particle stage of their own");
        let particles: Vec<u32> = seen.visible.instances.iter().map(|&(i, _)| i).filter(|&i| loaded.scene.scene.instances[i as usize].tags.intersects(DrawableTags::PARTICLES)).collect();
        println!("ca_warhouse: {} particle instances in the frame's visible set", particles.len());
        assert!(!particles.is_empty(), "the Halo 4 frame's visible set holds no particles (`add_frame_drawables`)");
        let scene = &loaded.scene.scene;
        let mut places: Vec<[f32; 3]> = Vec::new();
        for &instance in &particles {
            let b = scene.meshes[scene.instances[instance as usize].mesh.0 as usize].desc.bounds;
            let centre: [f32; 3] = std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0);
            if centre.iter().all(|v| v.is_finite()) && !places.iter().any(|p| (0..3).all(|k| (p[k] - centre[k]).abs() < 1.0)) {
                places.push(centre);
            }
        }
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        // 0: the particles out of the visible set; 1: drawn; 2: visible
        // but not selected by the sorted transparents.
        let mut draw = |camera: FreeCamera, keep: u8| -> Vec<u8> {
            let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut walk);
            let view = camera.view(SIZE);
            let mut frame: FrameDesc = loaded.scene.frame(DebugColour::Game);
            let sort = frame.stages.iter_mut().find(|stage| stage.name == "transparents").expect("the sorted transparents");
            assert_eq!(sort.select.tags, TRANSPARENTS_SELECT);
            match keep {
                0 => visible.visible.instances.retain(|&(i, _)| !loaded.scene.scene.instances[i as usize].tags.intersects(DrawableTags::PARTICLES)),
                2 => sort.select.tags = LEVEL_TAGS.union(DrawableTags::PATCHY_FOG),
                _ => {}
            }
            let targets = SceneTargets::new(gpu, SIZE);
            let mut last = Vec::new();
            for _ in 0..12 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible.visible, &mut caches, &view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                if keep == 1 && !shot.stats.errors.is_empty() {
                    println!("  errors {:?}", shot.stats.errors.iter().take(4).collect::<Vec<_>>());
                }
                last = shot.ldr;
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last
        };
        let differing = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x != y).count();
        let mut best = 0;
        for place in places.iter().take(6) {
            let camera = FreeCamera { position: engine_point([place[0] - 6.0, place[1], place[2] + 1.5]), yaw: 0.0, pitch: -0.2, fov_y: 1.2, speed: 1.0 };
            let with = draw(camera, 1);
            let without = draw(camera, 0);
            let empty = draw(camera, 2);
            let (changed, control) = (differing(&with, &without), differing(&empty, &without));
            println!("  at {place:?}: particles change {changed} px; the empty control {control} px");
            assert!(control <= 4, "the particle stage with nothing visible drew ({control} px differ)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw the particles change the picture (best {best} px)");
    }

    /// `effect_lightprobe_setup_lighting_constants`' four vectors: the
    /// default sample (`SetDefaultLighting`, no analytic light: up and black)
    /// gives exactly the GL preview's `DEFAULT_LIGHTING` (that table is this
    /// rule's answer for it); a surface sample with an analytic light gives
    /// the decompile's sums; a pure air-probe sample's ambient is its SH DC
    /// terms. The controls: the same lobes as a surface sample take the
    /// surface ambient, not the DC; the analytic light moves the bright
    /// colour and the direction, not the dark colour.
    #[test]
    fn effect_lighting_follows_the_lightprobe_sample() {
        use crate::app::model_preview::next::effects::halo4_material::DEFAULT_LIGHTING;
        use blam_sim::structures::structure_lighting_info_halo4::Halo4AnalyticLight;
        use blam_tags::math::RealPoint3d;
        let close = |a: [[f32; 4]; 4], b: [[f32; 4]; 4]| (0..4).all(|r| (0..4).all(|c| (a[r][c] - b[r][c]).abs() < 1e-5));
        assert!(close(effect_lighting_constants(None), DEFAULT_LIGHTING), "{:?}", effect_lighting_constants(None));

        let mut surface = Halo4Sample::cleared(RealPoint3d { x: 0.0, y: 0.0, z: 0.0 });
        surface.vmf = [[0.0, 0.0, 1.0, 0.5], [2.0, 1.0, 0.5, 0.25], [1.0, 0.0, 0.0, 0.4], [0.2, 0.4, 0.6, 0.75]];
        let unlit = effect_lighting_constants(Some(&surface));
        surface.analytic = Some(Halo4AnalyticLight { vector: [0.6, 0.0, 0.8], colour: [4.0, 2.0, 1.0], is_sun: false, index: 3 });
        let lit = effect_lighting_constants(Some(&surface));
        let pi = std::f32::consts::PI;
        // bright = (v1·v0.w + v3 + v3.w·analytic) / π
        let bright = [(2.0 * 0.5 + 0.2 + 0.75 * 4.0) / pi, (1.0 * 0.5 + 0.4 + 0.75 * 2.0) / pi, (0.5 * 0.5 + 0.6 + 0.75 * 1.0) / pi, 0.0];
        // dark = (v3 + v1·(1 − v0.w)) / π
        let dark = [(0.2 + 2.0 * 0.5) / pi, (0.4 + 1.0 * 0.5) / pi, (0.6 + 0.5 * 0.5) / pi, 0.0];
        // ambient = v0.w·v1 + v2.w·v3 + v1.w·analytic
        let ambient = [0.5 * 2.0 + 0.4 * 0.2 + 0.25 * 4.0, 0.5 * 1.0 + 0.4 * 0.4 + 0.25 * 2.0, 0.5 * 0.5 + 0.4 * 0.6 + 0.25 * 1.0, 0.0];
        assert!(close(lit, [[0.6, 0.0, 0.8, 0.0], bright, dark, ambient]), "{lit:?}");
        assert_eq!(unlit[0], [0.0, 0.0, 1.0, 0.0], "the control: no analytic light points up");
        assert!(close([unlit[2]; 4], [lit[2]; 4]), "the control: the analytic light leaves the dark colour");
        assert!((unlit[1][0] - lit[1][0]).abs() > 0.5, "the control: it moves the bright colour");

        let mut air = surface;
        air.pure_air_probe = true;
        air.sh[0][0] = 0.7;
        air.sh[1][0] = 0.8;
        air.sh[2][0] = 0.9;
        let probe = effect_lighting_constants(Some(&air));
        let dc = [0.7 + 0.25 * 4.0, 0.8 + 0.25 * 2.0, 0.9 + 0.25 * 1.0, 0.0];
        assert!(close([probe[3]; 4], [dc; 4]), "{:?}", probe[3]);
        assert!((probe[3][0] - lit[3][0]).abs() > 0.1, "the control: a surface sample's ambient is not the DC");
    }

    /// With the Halo 4 kit: z05_cliffside's steam vents (`comp_steam_vent_floor`
    /// / `_ceiling`, `structure_meta` flags whose `ff91_fog_sprite` particle is
    /// `LightingPerParticle`) are lit by a lightprobe sampled at the flag
    /// (`Halo4LevelAssembly::effect_samples`, `effect_lightprobe_update_from_effect`),
    /// not the default probe: each has a sample and constants off the
    /// default's, and they differ between vents. The control: with object
    /// lighting off the assembly has no samples (the default stands).
    #[test]
    fn cliffside_steam_vents_take_their_flags_lightprobe() {
        use crate::app::model_preview::next::effects::halo4_material::DEFAULT_LIGHTING;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4AssemblyOptions, halo4_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z05_cliffside/z05_cliffside.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\z05_cliffside\\z05_cliffside", None, &CreationOptions::default()).expect("z05_cliffside loads");
        let lit = halo4_level_assembly_with(&level, &mut provider, &Halo4AssemblyOptions { object_lighting: true, decorators: false, light_decorators: false });
        assert_eq!(lit.effect_samples.len(), lit.effects.len());
        let vents: Vec<usize> = (0..lit.effects.len()).filter(|&k| lit.effects[k].tag.path.to_ascii_lowercase().contains("comp_steam_vent")).collect();
        assert!(!vents.is_empty(), "z05_cliffside flags no steam vent");
        let mut seen: Vec<[[f32; 4]; 4]> = Vec::new();
        for &k in &vents {
            let sample = lit.effect_samples[k].as_ref().unwrap_or_else(|| panic!("vent {k} at {:?} has no lightprobe sample", lit.effects[k].position));
            let constants = effect_lighting_constants(Some(sample));
            let off = (0..4).flat_map(|r| (0..3).map(move |c| (r, c))).map(|(r, c)| (constants[r][c] - DEFAULT_LIGHTING[r][c]).abs()).fold(0.0f32, f32::max);
            println!("vent {k} at {:?}: air {} {constants:?}", lit.effects[k].position, sample.pure_air_probe);
            assert!(off > 1e-3, "vent {k} lit as the default probe");
            seen.push(constants);
        }
        if seen.len() > 1 {
            assert!(seen.iter().any(|c| c != &seen[0]), "every vent lit alike");
        }
        let unlit = halo4_level_assembly_with(&level, &mut provider, &Halo4AssemblyOptions { object_lighting: false, decorators: false, light_decorators: false });
        assert!(unlit.effect_samples.is_empty(), "the control: no sampling without object lighting");
    }

    /// H4-FALLS-2 diagnostic (the falls' foam reads as stamped tiles): every
    /// live particle of z11_valhalla's `main_falls` (placed by the BSP's
    /// structure meta) at the still, seen from the user's f15-0056 camera:
    /// birth time, age, world place, speed, size, aspect, rotation, frame,
    /// randoms; then per system the spread of each. Its one check: the falls
    /// are placed and have live particles.
    #[test]
    fn valhalla_falls_particle_census() {
        use crate::app::model_preview::common::view::ViewFrame;
        use blam_sim::math::bounds::normalize;
        use blam_sim::math::bounds::transform_point;
        use blam_sim::math::bounds::transform_vector;
        let Some((assembly, source)) = valhalla() else { return };
        let tag_source = source.tag_source();
        let mut reader = FlagEffectReader::new(&tag_source, &source.definitions_root, GameId::Halo4);
        let spawned = spawned_flag_effects(&assembly.effects);
        let falls: Vec<(usize, &&Halo4AttachedAtFlag)> = spawned.iter().enumerate().filter(|(_, f)| f.tag.path.to_ascii_lowercase().ends_with("main_falls")).collect();
        println!("main_falls flags: {:?}", falls.iter().map(|(_, f)| (f.position, f.facing)).collect::<Vec<_>>());
        assert!(!falls.is_empty(), "z11_valhalla places main_falls");
        let eye = [142.05, 89.55, 11.11];
        let mut total = 0;
        for (index, flag) in falls {
            let mut set = reader.set(flag, index).expect("main_falls reads");
            // `BABOON_FALLS_TIME`: the clock the census is taken at.
            let time: f32 = std::env::var("BABOON_FALLS_TIME").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(STILL_TIME);
            set.advance_to(time, eye);
            let origin = set.origin();
            let forward = normalize([origin[0] - eye[0], origin[1] - eye[1], origin[2] - eye[2]]);
            let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
            let probe = ViewFrame { eye, forward, right, up: cross(right, forward) };
            let transform = set.transform;
            println!("flag {index} at {:?} facing {:?}: {} systems, transform {transform:?}", flag.position, flag.facing, set.len());
            for k in 0..set.len() {
                let mut rows: Vec<[f32; 6]> = Vec::new();
                for emitter in set.live_emitters(k, &probe) {
                    let [f, l, u, o] = emitter.to_world;
                    let turn = |v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|a| f[a] * v[0] + l[a] * v[1] + u[a] * v[2]) };
                    let mut particles: Vec<_> = emitter.particles.iter().collect();
                    particles.sort_by(|a, b| a.birth_time.total_cmp(&b.birth_time));
                    for p in particles {
                        let local = turn(p.position);
                        let at = transform_point(&transform, std::array::from_fn(|a| o[a] + local[a]));
                        let v = transform_vector(&transform, turn(p.velocity));
                        let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                        println!(
                            "  sys {k} born {:.3} age {:.3} at [{:.2}, {:.2}, {:.2}] speed {speed:.2} v [{:.2}, {:.2}, {:.2}] size {:.3} aspect {:.3} rot {:.3}/{:.3} rate {:.3} frame {:.2}/{:.2} random {:?} random2 {:?} colour {:?}",
                            p.birth_time, p.age, at[0], at[1], at[2], v[0], v[1], v[2], p.size, p.aspect, p.physical_rotation, p.manual_rotation, p.rotation_rate, p.animated_frame, p.manual_frame, p.random, p.random2, p.color
                        );
                        rows.push([p.birth_time, speed, p.size, p.aspect, p.manual_rotation + p.physical_rotation, p.animated_frame + p.manual_frame]);
                    }
                }
                let spread = |c: usize| -> (f32, f32) { rows.iter().fold((f32::MAX, f32::MIN), |(lo, hi), r| (lo.min(r[c]), hi.max(r[c]))) };
                let gaps: Vec<f32> = rows.windows(2).map(|w| w[1][0] - w[0][0]).collect();
                println!(
                    "  sys {k}: {} live; birth gaps {:?}; speed {:?} size {:?} aspect {:?} rotation {:?} frame {:?}",
                    rows.len(),
                    gaps.iter().map(|g| (g * 1000.0).round() / 1000.0).collect::<Vec<_>>(),
                    spread(1),
                    spread(2),
                    spread(3),
                    spread(4),
                    spread(5)
                );
                total += rows.len();
            }
        }
        assert!(total > 0, "the falls have no live particle at the still");
    }
}
