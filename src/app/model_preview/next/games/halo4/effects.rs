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
//!   axes ([`flag_markers`]), placed by [`flag_transform`].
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
//! are not started; a `gravity` or `up` location keeps the world's direction
//! whatever the flag's facing `[inferred from the names]`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use blam_sim::geometry::geometry_sampling::Sh9Light;
use blam_sim::geometry::lightprobe_definitions::Sh9Rgb;
use blam_sim::render::render_objects_static_lighting::{euler_basis, ravi_constants};
use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4AttachedAtFlag, Halo4LevelAssembly};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_tags::math::RealEulerAngles3d;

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
use crate::app::model_preview::next::scene::bounds::normalize;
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

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A flag's frame: forward, left and up from its facing (yaw, pitch, roll;
/// the placements' `euler_basis`, H3 G `0x1800A1540`) at its position,
/// scale 1 [the flag-to-matrix call inside `effect_new_unattached_from_
/// markers` is not read: the placements' convention].
pub fn flag_transform(position: [f32; 3], facing: [f32; 3]) -> [f32; 12] {
    let [yaw, pitch, roll] = facing;
    frame(euler_basis(RealEulerAngles3d { yaw, pitch, roll }), position, 1.0)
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

/// `build_common_effect_vectors`' named directions in the world (forward,
/// left, up), as the GL preview's `effect_vector` lays them: `gravity` looks
/// down, `up` up; `None` for any other name.
pub fn named_direction(name: &str) -> Option<[[f32; 3]; 3]> {
    if name.eq_ignore_ascii_case("gravity") {
        Some([[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]])
    } else if name.eq_ignore_ascii_case("up") {
        Some([[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]])
    } else {
        None
    }
}

/// The markers an effect started at a flag locates at, in the flag's space
/// (`transform` its frame): every location name in `names` at the flag's
/// origin along the flag's own axes; a named direction keeps its world
/// direction, carried into the flag's space (so the set's turn gives it
/// back).
pub fn flag_markers(names: &[String], transform: &[f32; 12]) -> Vec<RenderModelPreviewMarker> {
    let axis = |c: usize| normalize([transform[c * 3], transform[c * 3 + 1], transform[c * 3 + 2]]);
    let (x, y, z) = (axis(0), axis(1), axis(2));
    let to_local = |v: [f32; 3]| [dot(x, v), dot(y, v), dot(z, v)];
    names
        .iter()
        .map(|name| RenderModelPreviewMarker {
            name: name.clone(),
            node_index: 0,
            position: [0.0; 3],
            axes: named_direction(name).map_or(IDENTITY_AXES, |world| world.map(to_local)),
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

/// Particle systems read once per (effect path, facing): the systems, or
/// why the effect has none.
type SystemsByEffect = HashMap<(String, Option<[u32; 3]>), Result<Vec<Arc<ParticleSystem>>, String>>;

/// Reads flagged effects' systems, each effect's locations and systems
/// once (an effect with a named direction once per facing).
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
        let turned = names.iter().any(|name| named_direction(name).is_some());
        let key = (path.to_ascii_lowercase(), turned.then(|| flag.facing.map(f32::to_bits)));
        let systems = match self.systems.get(&key) {
            Some(known) => known.clone(),
            None => {
                let read = self.read_systems(path, &flag_markers(&names, &transform));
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
    pub counts: H4EffectCounts,
    pub notes: Vec<String>,
}

impl H4Effects {
    /// Every set's instances, whole (fade 1).
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.sets.iter().flat_map(|set| set.instances.iter()).map(|&instance| (instance, 1.0)).collect()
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
    notes.extend(loader.notes.iter().take(20).cloned());
    counts.scenery_sets = sets.len();

    // Effects at flags.
    let spawned = spawned_flag_effects(&assembly.effects);
    (counts.flags, counts.flags_spawned) = (assembly.effects.len(), spawned.len());
    let mut reader = FlagEffectReader::new(&tag_source, &source.definitions_root, source.game);
    let mut failed: Vec<String> = Vec::new();
    for (index, flag) in spawned.iter().enumerate() {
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
    if sets.is_empty() {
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
    let sets = described
        .into_iter()
        .zip(sources)
        .enumerate()
        .map(|(k, ((name, place), source))| H4EffectSet { name, source, place, instances: layer.instances_of(k).iter().chain(parts.instances_of(k)).copied().collect() })
        .collect();
    Some(H4Effects { sets, layer, parts, counts, notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::tag_files::TagRef;

    fn flag(path: &str, position: [f32; 3]) -> Halo4AttachedAtFlag {
        Halo4AttachedAtFlag { bsp: 0, position, facing: [0.0; 3], tag: TagRef { group: "effect".to_owned(), path: path.to_owned() } }
    }

    /// A flag's frame stands at the flag and turns by its facing: no facing
    /// keeps the world's axes; a quarter yaw turns forward onto +y (the
    /// control: the unturned forward stays on +x).
    #[test]
    fn a_flag_places_and_turns_its_effect() {
        let still = flag_transform([1.0, 2.0, 3.0], [0.0; 3]);
        assert_eq!(&still[9..], &[1.0, 2.0, 3.0]);
        assert_eq!(&still[..3], &[1.0, 0.0, 0.0]);
        let turned = flag_transform([0.0; 3], [std::f32::consts::FRAC_PI_2, 0.0, 0.0]);
        assert!(turned[0].abs() < 1e-6 && (turned[1] - 1.0).abs() < 1e-6, "forward {:?}", &turned[..3]);
        assert!((turned[3] + 1.0).abs() < 1e-6, "left onto −x: {:?}", &turned[3..6]);
        assert_ne!(still[..3], turned[..3]);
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

    /// Every location sits at the flag's origin on the flag's axes; a
    /// `gravity` location, carried out by a pitched flag's turn, still
    /// looks down the world (the control: the world's gravity axes taken as
    /// the flag's would look along the pitched flag's own down).
    #[test]
    fn named_directions_keep_the_worlds_way() {
        let names = vec![String::new(), "Gravity".to_owned(), "smoke_marker".to_owned()];
        let pitched = flag_transform([5.0, 0.0, 0.0], [0.4, 0.7, 0.2]);
        let markers = flag_markers(&names, &pitched);
        assert_eq!(markers.len(), 3);
        assert!(markers.iter().all(|m| m.position == [0.0; 3] && m.scale == 1.0));
        assert_eq!(markers[0].axes, IDENTITY_AXES);
        assert_eq!(markers[2].axes, IDENTITY_AXES);
        let out = |v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|r| pitched[r] * v[0] + pitched[3 + r] * v[1] + pitched[6 + r] * v[2]) };
        let down = out(markers[1].axes[0]);
        assert!((down[2] + 1.0).abs() < 1e-5 && down[0].abs() < 1e-5 && down[1].abs() < 1e-5, "gravity's forward in the world: {down:?}");
        let world = named_direction("gravity").expect("gravity is named");
        let naive = out(world[0]);
        assert!((naive[2] + 1.0).abs() > 0.05, "the control: the unconverted axes miss the world's down ({naive:?})");
        assert!(named_direction("smoke_marker").is_none());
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
        // The particle instances, from the frame's own per-view stage.
        let start = crate::app::model_preview::next::level::scene_build::starting_camera(&loaded.scene.scene);
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        visible_level(&loaded.level, &loaded.scene, &start, SIZE, true, &mut walk);
        let frame = loaded.scene.frame(DebugColour::Game);
        let particles: Vec<u32> = frame
            .stages
            .iter()
            .filter(|stage| stage.name == "particles")
            .flat_map(|stage| stage.view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.iter().map(|(i, _)| *i).collect::<Vec<_>>()).unwrap_or_default())
            .collect();
        println!("ca_warhouse: {} particle instances in the frame's stage", particles.len());
        assert!(!particles.is_empty(), "the Halo 4 frame has no particle stage (W1's wiring of `H4Effects::stage` at H4Slot::Transparents)");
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
        // 0: the particle stage dropped; 1: kept; 2: kept with nothing visible.
        let mut draw = |camera: FreeCamera, keep: u8| -> Vec<u8> {
            let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut walk);
            let view = camera.view(SIZE);
            let mut frame: FrameDesc = loaded.scene.frame(DebugColour::Game);
            match keep {
                0 => frame.stages.retain(|stage| stage.name != "particles"),
                2 => {
                    for stage in frame.stages.iter_mut().filter(|stage| stage.name == "particles") {
                        stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet::default()), viewport: None }));
                    }
                }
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
