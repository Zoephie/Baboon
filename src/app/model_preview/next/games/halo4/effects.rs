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
use blam_sim::geometry::lightprobe_definitions::Sh9Rgb;
use blam_sim::render::render_objects_static_lighting::ravi_constants;
use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4AttachedAtFlag, Halo4LevelAssembly};
use blam_sim::scenario::scenario_zone_state::Level;

use crate::app::model_preview::common::fields::elements;
use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::data::RenderModelPreviewMarker;
use crate::app::model_preview::effects::marker_name;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::effects::halo4_material::{H4Counts, H4ParticleParts};
use crate::app::model_preview::next::effects::layer::{EffectsLayer, LayerCounts, particle_stage};
use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
use crate::app::model_preview::next::effects::systems::{ParticleSet, STILL_TIME};
use crate::app::model_preview::next::effects::weather::stand_in_object;
use crate::app::model_preview::next::games::halo3::level_frame::LevelSource;
use crate::app::model_preview::next::games::halo3::objects::frame;
use crate::app::model_preview::next::games::halo4::materials::H4LevelGlobals;
use crate::app::model_preview::next::games::halo4::shaders::H4Shaders;
use crate::app::model_preview::next::scene::bounds::cross;
use crate::app::model_preview::next::scene::{Scene, VisibleSet};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{StageDesc, StageView};
use crate::app::model_preview::particles::{ParticleSystem, read_particles};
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

/// The ten lighting constants a scenery set's gen3 quads read: the probe's
/// SH through `calculate_and_set_ravi_constants` at scale 1.
pub fn scenery_lighting(sh: &[[f32; 9]; 3]) -> [[f32; 4]; 10] {
    ravi_constants(&Sh9Light { sh: Sh9Rgb(*sh), ..Sh9Light::default() }, 1.0)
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
    pub name: String,
    pub source: H4EffectSource,
    /// Its place in the world.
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
    pub parts: H4ParticleParts,
    /// The light volumes and point-to-point tracers of the same effects
    /// (RH-FX, `super::level_strips`).
    pub strips: Option<super::level_strips::H4LevelStrips>,
    pub counts: H4EffectCounts,
    pub notes: Vec<String>,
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
    let mut loader = EffectSceneryLoader::new(&tag_source, source.game);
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
            Ok(set) => {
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

    let described: Vec<(String, [f32; 3])> = sets.iter().map(|set| (set.name.clone(), set.origin())).collect();
    let layer = EffectsLayer::attach(sets, scene, view, Some(TargetRef::Depth));
    let parts = H4ParticleParts::attach(&layer, scene, shaders, view, Some(TargetRef::Depth), DepthConvention::Direct);
    if let Some(globals) = globals {
        parts.set_level(globals);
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
    Some(H4Effects { sets, layer, parts, strips, counts, notes })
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
    /// 1), each `size`·`scale`·`scale y` = 3·1·2.6 or 4·1·2.6 long. The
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
        assert_eq!(fades, [[12.0, 18.0], [25.0, 40.0], [25.0, 40.0], [25.0, 40.0], [25.0, 40.0], [0.000_099_999_997, 10_000.0]]);
        let origin = beams.origin();
        let probe = crate::app::model_preview::common::view::ViewFrame { eye: [origin[0] + 12.0, origin[1], origin[2] + 2.0], forward: [-1.0, 0.0, 0.0], right: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0] };
        let streams: Vec<usize> = (0..beams.len()).filter(|&k| beams.system(k).far_fade == [25.0, 40.0]).collect();
        for k in streams {
            let live: Vec<_> = beams.live_emitters(k, &probe).into_iter().flat_map(|emitter| emitter.particles).collect();
            assert!(live.len() <= 1, "system {k}: max count 1, {} live", live.len());
            for particle in &live {
                assert!((particle.size - 7.8).abs() < 1e-3 || (particle.size - 10.4).abs() < 1e-3, "system {k}: size {}", particle.size);
            }
        }
        let impact = reader.set(&at("levels\\firefight\\ff92_valhalla\\fx\\waterfall\\main_impact"), 1).expect("the impact reads");
        assert_eq!(impact.system(0).far_fade, [0.000_099_999_997, 10_000.0], "the control: no cutoff, no fade");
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
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root: definitions.clone() };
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
}
