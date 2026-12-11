//! Effect scenery's particles in a level, for every game that has them.
//!
//! An object draws particles through its `attachments[]`: `attachments_new`
//! runs for every created object, and an attachment of type `effect` starts
//! that effect looping at its marker while its `primary scale` is unset or
//! on (`effect_new_looping`; Ares `effects/effect_scenery.cpp`,
//! `effects/effects.cpp:5444`; B-8's `games::halo3::effects`). Halo CE's
//! attachments also start `particle_system`s (`particle_system_new_attached`).
//! Halo 3, ODST, Reach and Halo 4, reading every attaching object, evaluate
//! the object's functions at rest (`ObjectFunctions::at_rest` with their
//! game's exporters, `functions::RestGame`, placement by placement:
//! [`SceneryFunctions`]) and start an effect whose scale is on, its systems
//! reading the values. Reach's and Halo 4's `attachments_update` (the 360's
//! 0x82B64898 and 0x84A4E458) start one while its `force always on` flag is
//! set, its scale is unset, or `object_get_function_value` answers; a
//! forced effect whose scale is off still stops (`effect_update_object`),
//! so a still shows it only when its scale is on, as an unforced one. The
//! other games' stills have no function on, so an attachment with a named
//! `primary scale` starts nothing there.
//!
//! Which created objects [`EffectSceneryLoader`] reads is
//! [`SceneryObjects::of_game`]: Halo 3 and ODST keep FX's rule, the effect
//! scenery objects (`efsc`) only (FX's gates read them; the Halo 3 level
//! compose asks for every attaching object); Reach, Halo 4, Halo 2 and
//! Halo CE read every created object whose definition attaches an effect it
//! may start at rest (`attachments_new` runs for every created object:
//! Reach 0x82B64148, Halo 4 0x84A4DC88; Halo 2 and Halo CE have no effect
//! scenery group: their scenery carries the effects).
//!
//! Each definition is loaded once as the object preview loads it
//! (`load_model_preview`, as the GL preview's shot of that object does), so
//! its systems are the GL preview's own, at its own markers; each placement
//! gets its own set placed by its game's placement matrix
//! ([`placement_transform_of`]):
//!
//! - gen3 and Halo 2: a [`ParticleSet`] of the preview's `particles`
//!   (`ParticleField`), attached by FX's [`EffectsLayer`](super::layer::EffectsLayer).
//! - Halo CE: a [`CeScenerySet`] of the preview's `ce.effects` (their
//!   particles and the particle systems their parts make) and
//!   `ce.particle_systems`, run by the GL preview's own `CeParticleField` and
//!   `CeParticleSystemField`, attached by [`CeSceneryLayer`]: per set, one
//!   placeholder part per sprite image, framebuffer blend and sort bias,
//!   each fed its corners per view through FX's particle material.
//!
//! A level's parts join the cluster their object's origin is in
//! ([`object_cluster`], [`place_in_cluster`]), so the portal walk and the
//! cull draw them as they draw objects.
//!
//! Not done (named): objects attached to a parent's marker are placed at
//! their own placement, not the parent's marker; outside the gen3 games
//! no function values (a definition with a scaled and an unscaled
//! attachment keeps the GL preview's systems, where a named scale reads 0);
//! a model variant's child is not read (it is no `Level::objects` entry);
//! the systems' ground is
//! the GL preview's (the model's lowest point or its origin), not the
//! structure's collision. Halo CE: its `effect` shader is drawn as FX's
//! particle program with a plain look (the sprite image × the vertex
//! colour) in the gen3 blend of the same factors ([`ce_gen3_blend`]);
//! `subtract` and `component min` draw alpha blended; `nonlinear tint` and
//! second maps (`CeSecondaryDraw`) are not drawn; each part sorts from its
//! set's origin, where the game sorts each submitted group by its centroid
//! (`build_sprites_end`); the simulations' `draw_random` advances per quads
//! call, as the GL preview's does per drawn frame.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::objects::object_placement::ObjectType;
use blam_sim::physics::collisions::LeafLocator as _;
use blam_sim::scenario::scenario::Placement;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_tags::math::RealPoint3d;

use super::layer::{add_part, corner_capacity, placeholder_mesh};
use super::material::{CornerFeed, MaterialFeed, ParticleMaterial};
use super::shader::pack_corners;
use super::systems::{ParticleSet, affine_inverse, view_frame_of};
use crate::app::model_preview::ce::blend::FramebufferBlend;
use crate::app::model_preview::ce::effects::{CeAdvanceTo, CeEffectDef, CeEventPlays, CeObjectInputs, CeParticleField, def_key, reachable_defs};
use crate::app::model_preview::ce::particle_systems::CeParticleSystemField;
use crate::app::model_preview::common::attached::attachment_refs;
use crate::app::model_preview::common::image::{Image, ImageTexels};
use crate::app::model_preview::common::view::ViewFrame;
use crate::app::model_preview::data::RenderModelPreview;
use crate::app::model_preview::gen3::shaders::Gen3Blend;
use crate::app::model_preview::next::camera::{FreeCamera, View};
use crate::app::model_preview::next::games::halo3::objects::placement_transform;
use crate::app::model_preview::next::level::scene_build::{InstanceOrigin, LevelScene, MeshOrigin};
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM, max_axis_scale, normalize, transform_point, transform_vector};
use crate::app::model_preview::next::scene::material::{MaterialEntry, StorageData};
use crate::app::model_preview::next::scene::{MaterialId, Scene};
use crate::app::model_preview::particles::{ParticleCorner, ParticleSystem, SpriteShader};
use crate::app::model_preview::renderer::particle_ground;
use crate::core::game::GameId;
use crate::core::source::TagSource;

/// Which created objects a level reads attached effects from (module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneryObjects {
    /// The effect scenery objects (`efsc`), whatever they attach.
    EffectScenery,
    /// Every created object whose definition attaches an effect (Halo CE:
    /// or a particle system) with no `primary scale`.
    Attached,
}

impl SceneryObjects {
    /// FX's rule for Halo 3 and ODST (effect scenery); every attaching
    /// object for Reach, Halo 4, Halo 2 and Halo CE (module doc).
    pub fn of_game(game: GameId) -> Self {
        match game {
            GameId::Halo3 | GameId::Halo3Odst => Self::EffectScenery,
            _ => Self::Attached,
        }
    }

    /// Whether objects of `kind` are read.
    pub fn takes(self, kind: ObjectType) -> bool {
        match self {
            Self::EffectScenery => kind == ObjectType::EffectScenery,
            Self::Attached => true,
        }
    }
}

/// An object definition group's tag, by the group name the scenario's
/// palettes reference.
pub fn object_group_tag(group: &str) -> Option<[u8; 4]> {
    Some(match group {
        "biped" => *b"bipd",
        "vehicle" => *b"vehi",
        "weapon" => *b"weap",
        "equipment" => *b"eqip",
        "scenery" => *b"scen",
        "crate" => *b"bloc",
        "creature" => *b"crea",
        "giant" => *b"gint",
        "effect_scenery" => *b"efsc",
        "sound_scenery" => *b"ssce",
        "device_machine" => *b"mach",
        "device_control" => *b"ctrl",
        "device_terminal" => *b"term",
        "device_light_fixture" => *b"lifi",
        "device_arg_device" => *b"argd",
        "garbage" => *b"garb",
        _ => return None,
    })
}

/// A placement's matrix in its game's rule: Halo 2's `rotate_euler` frame
/// (H2-E's reading of M `0x423280`), else Halo 3's (`euler_basis`, which
/// Reach and Halo CE's composes place by too).
pub fn placement_transform_of(game: GameId, placement: &Placement) -> [f32; 12] {
    if game == GameId::Halo2 {
        let p = placement.position;
        crate::app::model_preview::next::level::halo2_compose::placement_transform([p.x, p.y, p.z], placement.rotation, placement.scale_or_one())
    } else {
        placement_transform(placement)
    }
}

/// Whether `object` attaches something it starts at rest: an `effect`
/// (Halo CE: or a `particle_system`) whose `primary scale` is unset (a
/// string id from Halo 2 on; Halo CE's `none` of `A out`..`D out`).
fn starts_effects_at_rest(object: &blam_tags::TagFile, game: GameId) -> bool {
    let effect = u32::from_be_bytes(*b"effe");
    let system = u32::from_be_bytes(*b"pctl");
    attachment_refs(object).any(|(group, _, attachment)| {
        let wanted = group == effect || (game == GameId::HaloCe && group == system);
        let scale = attachment.read_string_id("primary scale").or_else(|| attachment.read_enum_option("primary scale"));
        wanted && scale.is_none_or(|name| name.is_empty() || name == "one" || name.eq_ignore_ascii_case("none"))
    })
}

/// A definition as the object preview loads it: its gen3/Halo 2 systems,
/// its Halo CE effects (when it has any), and where its particles land.
#[derive(Default)]
struct LoadedScenery {
    systems: Vec<Arc<ParticleSystem>>,
    ce: Option<Arc<RenderModelPreview>>,
    ground: f32,
    /// The gen3 games: what decides, per placement, which of its effect
    /// attachments start ([`SceneryFunctions`]).
    functions: Option<SceneryFunctions>,
}

/// A gen3 definition's object functions and what of it one placement's
/// values depend on: `attachments_update` (Ares
/// `objects.cpp:10586`) starts an effect attachment (`effect_new_looping`)
/// while its primary scale is unset or on (`object_get_function_value`'s
/// active), and the effect reads the scale's value as its scale A.
#[derive(Default)]
struct SceneryFunctions {
    /// None for a definition with no `functions` block: only an unset
    /// scale (`""`, `one`) reads on.
    functions: Option<Arc<crate::app::model_preview::functions::ObjectFunctions>>,
    /// Each effect attachment's primary scale.
    scales: Vec<String>,
    /// The model's variant names, and the definition's default variant.
    variants: Vec<String>,
    default_variant: String,
}

impl SceneryFunctions {
    /// For `object` (its `model`'s variants, damage info), `game`'s rules.
    fn read(game: crate::app::model_preview::functions::RestGame, object: &blam_tags::TagFile, model: Option<&blam_tags::TagFile>) -> Self {
        use crate::app::model_preview::common::fields::elements;
        let effect = u32::from_be_bytes(*b"effe");
        Self {
            functions: crate::app::model_preview::functions::read_gen3_object_functions(game, object, model).map(Arc::new),
            scales: attachment_refs(object).filter(|(group, ..)| *group == effect).map(|(_, _, a)| a.read_string_id("primary scale").unwrap_or_default()).collect(),
            variants: model.map(|m| elements(m.root(), "variants").iter().map(|v| v.read_string_id("name").unwrap_or_default()).collect()).unwrap_or_default(),
            default_variant: crate::app::editor::object_default_variant(object).unwrap_or_default(),
        }
    }

    /// Whether any placement could start one of its effect attachments: one
    /// is unset, or one is on for a placement with nothing of its own, or
    /// one depends on what placements differ by (their hash, variant or
    /// device state), so each placement is asked. Loading the systems is
    /// what this saves for every vehicle and weapon whose effects wait on
    /// a driver or a trigger.
    fn may_start(&self) -> bool {
        if self.scales.iter().any(|name| name.is_empty() || name == "one") {
            return true;
        }
        let Some(functions) = &self.functions else { return false };
        const PER_PLACEMENT: [&str; 6] = ["random_constant", "variant", "position", "power", "locked", "loop"];
        if functions.reads_any(&self.scales, &PER_PLACEMENT) {
            return !self.scales.is_empty();
        }
        let variant = (!self.variants.is_empty()).then_some((0, self.variants.len()));
        let inputs = crate::app::model_preview::functions::halo3_rest_inputs(0, variant, None);
        self.scales.iter().any(|name| functions.at_rest(name, &inputs, super::systems::STILL_TIME, 0).1)
    }

    /// What one placement gives the functions (`halo3_rest_inputs`): `object`
    /// its `Level::objects` index, its variant (`model_find_variant_by_name`:
    /// an empty name the default, still empty the first) and device state.
    fn inputs(&self, level: &Level, object: usize, placement: &Placement) -> crate::app::model_preview::functions::FunctionValues {
        use crate::app::model_preview::functions::{DeviceRestValues, halo3_rest_inputs};
        let name = placement.variant.as_deref().filter(|v| !v.is_empty()).unwrap_or(self.default_variant.as_str());
        let variant = if name.is_empty() { (!self.variants.is_empty()).then_some(0) } else { self.variants.iter().position(|v| v == name) };
        let device_position = level.objects.get(object).and_then(|o| o.device_position);
        let device = crate::app::model_preview::next::games::halo3::objects::device_rest(&level.scenario, placement, device_position)
            .map(|d| DeviceRestValues { position: d.position, power: d.power });
        halo3_rest_inputs(object as u32, variant.map(|v| (v, self.variants.len())), device)
    }

    /// Each scale's value and whether it is on, at `time`.
    fn scale(&self, name: &str, inputs: &crate::app::model_preview::functions::FunctionValues, time: f32, object: usize) -> (f32, bool) {
        match &self.functions {
            Some(functions) => functions.at_rest(name, inputs, time, object as u32),
            None if name.is_empty() || name == "one" => (1.0, true),
            None => (0.0, false),
        }
    }

    /// The function values the placement's systems read, if any of its
    /// effect attachments starts: every name the functions make or read and
    /// every scale, a scale that is off read as 0 (its effect never
    /// started).
    fn values_if_started(&self, level: &Level, object: usize, placement: &Placement, time: f32) -> Option<crate::app::model_preview::functions::FunctionValues> {
        let inputs = self.inputs(level, object, placement);
        let states: Vec<(f32, bool)> = self.scales.iter().map(|name| self.scale(name, &inputs, time, object)).collect();
        if !states.iter().any(|(_, on)| *on) {
            return None;
        }
        let mut values = self.functions.as_ref().map(|f| f.values_at_rest(&inputs, &[], time, object as u32)).unwrap_or_default();
        for (name, (value, on)) in self.scales.iter().zip(states) {
            if !name.is_empty() {
                values.insert(name.clone(), if on { value } else { 0.0 });
            }
        }
        Some(values)
    }
}

/// A read object of a level: its `Level::objects` index, placement,
/// definition path and loaded definition, and (Halo 3, ODST) the function
/// values its systems read.
struct Placed<'l> {
    index: usize,
    placement: &'l Placement,
    path: &'l str,
    loaded: Rc<LoadedScenery>,
    values: Option<crate::app::model_preview::functions::FunctionValues>,
}

/// Loads object definitions once each, and places them (module doc).
pub struct EffectSceneryLoader<'a> {
    source: &'a TagSource,
    game: GameId,
    objects: SceneryObjects,
    names: Option<Rc<crate::core::format::TagNameIndex>>,
    loaded: HashMap<(String, String), Option<Rc<LoadedScenery>>>,
    /// What did not load, and why.
    pub notes: Vec<String>,
}

impl<'a> EffectSceneryLoader<'a> {
    /// A loader reading `source` (a loose kit) of `game`, its objects
    /// [`SceneryObjects::of_game`].
    pub(in crate::app::model_preview) fn new(source: &'a TagSource, game: GameId) -> Self {
        Self { source, game, objects: SceneryObjects::of_game(game), names: None, loaded: HashMap::new(), notes: Vec::new() }
    }

    /// The same loader reading `objects` instead.
    pub fn with_objects(mut self, objects: SceneryObjects) -> Self {
        self.objects = objects;
        self
    }

    /// `path` of `group` as the object preview loads it, once.
    fn definition(&mut self, path: &str, group: &str) -> Option<Rc<LoadedScenery>> {
        let key = (path.to_ascii_lowercase(), group.to_owned());
        if let Some(known) = self.loaded.get(&key) {
            return known.clone();
        }
        let loaded = match self.load(path, group) {
            Ok(loaded) => Some(Rc::new(loaded)),
            Err(why) => {
                self.notes.push(format!("{group} {path}: {why}"));
                None
            }
        };
        self.loaded.insert(key, loaded.clone());
        loaded
    }

    fn load(&mut self, path: &str, group: &str) -> Result<LoadedScenery, String> {
        use crate::core::format::TagNameIndexExt as _;
        let group_tag = object_group_tag(group).ok_or_else(|| format!("`{group}` is not an object group"))?;
        let root = self.source.loose_root().ok_or("only a loose kit's objects are read")?;
        let tag = crate::app::export::load_referenced_tag_from_source(self.source, path, group, group_tag).map_err(|error| error.to_string())?;
        // Effect scenery is read whatever it attaches (FX's rule); another
        // object only when it starts something at rest: the gen3 games by
        // its functions' values ([`SceneryFunctions`]), placement by
        // placement; other games while a scale is unset.
        let rest_game = crate::app::model_preview::functions::RestGame::of(self.game);
        let functions = if let (SceneryObjects::Attached, Some(rest_game)) = (self.objects, rest_game) {
            let model = crate::app::editor::object_reference(&tag, "model")
                .filter(|path| !path.is_empty())
                .and_then(|path| crate::app::export::load_referenced_tag_from_source(self.source, &path, "model", *b"hlmt").ok());
            let functions = SceneryFunctions::read(rest_game, &tag, model.as_ref());
            if !functions.may_start() {
                return Ok(LoadedScenery::default());
            }
            Some(functions)
        } else {
            if self.objects == SceneryObjects::Attached && !starts_effects_at_rest(&tag, self.game) {
                return Ok(LoadedScenery::default());
            }
            None
        };
        if self.names.is_none() {
            let definitions = self.source.definitions_root().ok_or("the source names no definitions")?;
            let names = crate::core::format::TagNameIndex::load_game(definitions, self.game).map_err(|error| error.to_string())?;
            self.names = Some(Rc::new(names));
        }
        let names = self.names.clone().ok_or("no tag names")?;
        let key = format!("{path}.{group}");
        let entry = crate::core::source::TagEntry {
            display_path: key.clone(),
            group_tag: u32::from_be_bytes(group_tag),
            group_name: Some(crate::core::source::intern_group_name(group)),
            location: crate::core::source::TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
            key,
        };
        let settings = crate::app::model_preview::load::PreviewLoadSettings { game_shaders: true, ..Default::default() };
        let data = crate::app::model_preview::load::load_model_preview(&tag, &entry, &names, Some(self.source), &settings)?;
        let features = &data.preview.ce;
        let ce = (!features.effects.is_empty() || !features.particle_systems.is_empty()).then(|| Arc::clone(&data.preview));
        let mut systems = data.preview.particles.clone();
        if let Some(functions) = &functions {
            // Only the attachments start with the object (`attachments_new`,
            // Ares `objects.cpp:10430`): the object's and model's event effects
            // (a turret's `transition effect`, damage effects) wait on their
            // events, which a level at rest never sends. A child goes with
            // the system before it that starts it.
            let mut kept = true;
            systems.retain(|system| {
                if !system.is_child() {
                    kept = functions.scales.iter().any(|scale| scale == system.scale_name());
                }
                kept
            });
        }
        Ok(LoadedScenery { systems, ce, ground: particle_ground(&data.preview), functions })
    }

    /// Every created object of `level` this loader reads, with its
    /// placement, definition path and loaded definition.
    fn placed<'l>(&mut self, level: &'l Level, time: f32) -> Vec<Placed<'l>> {
        let mut out = Vec::new();
        for (index, object) in level.objects.iter().enumerate() {
            let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
            if !self.objects.takes(placement.kind) {
                continue;
            }
            let Some(definition) = placement.definition.as_ref().filter(|d| !d.path.is_empty()) else { continue };
            let Some(loaded) = self.definition(&definition.path, &definition.group) else { continue };
            let values = match &loaded.functions {
                Some(functions) => match functions.values_if_started(level, index, placement, time) {
                    Some(values) => Some(values),
                    None => continue,
                },
                None => None,
            };
            out.push(Placed { index, placement, path: definition.path.as_str(), loaded, values });
        }
        out
    }

    /// A set for every read object of `level` whose definition has gen3 or
    /// Halo 2 particle systems, each run to `time` as seen from `eye` (the
    /// eye picks each system's level of detail; `None` sees each from
    /// [`STILL_EYE_OFFSET`](super::systems::STILL_EYE_OFFSET) off its place,
    /// whole for unset LODs). None for Halo CE ([`Self::ce_sets`]).
    pub fn sets(&mut self, level: &Level, time: f32, eye: Option<[f32; 3]>) -> Vec<ParticleSet> {
        let game = self.game;
        let mut sets = Vec::new();
        for Placed { index, placement, path, loaded, values } in self.placed(level, time) {
            if loaded.systems.is_empty() {
                continue;
            }
            let mut set = ParticleSet::new(format!("{path} (object {index})"), loaded.systems.clone(), placement_transform_of(game, placement));
            set.object = Some(index as u32);
            set.ground = loaded.ground;
            set.load = index as u64;
            if let Some(values) = values {
                // The object's own systems are owner 0.
                set.values.insert(0, values);
            }
            match eye {
                Some(eye) => set.advance_to(time, eye),
                None => set.advance_still(time),
            }
            sets.push(set);
        }
        sets
    }

    /// Halo CE: a set for every read object of `level` whose definition
    /// brings effects or particle systems, each run to `time`.
    pub fn ce_sets(&mut self, level: &Level, time: f32) -> Vec<CeScenerySet> {
        let game = self.game;
        let mut sets = Vec::new();
        for Placed { index, placement, path, loaded, .. } in self.placed(level, time) {
            let Some(preview) = &loaded.ce else { continue };
            let mut set = CeScenerySet::new(format!("{path} (object {index})"), Arc::clone(preview), placement_transform_of(game, placement), loaded.ground, index as u64);
            set.object = Some(index as u32);
            set.advance_to(time);
            sets.push(set);
        }
        sets
    }
}

/// The cluster `object`'s origin is in (`Level::objects` index; the
/// collision's leaf at its placement, among its BSPs), `None` outside every
/// cluster or without an object.
pub fn object_cluster(level: &Level, object: Option<u32>) -> Option<(u8, u16)> {
    let created = level.objects.get(object? as usize)?;
    let placement = level.scenario.placements.get(created.placement as usize)?;
    level.collision.cluster_at(created.bsps, placement.position).map(|c| (c.bsp, c.cluster))
}

/// `instances` of `scene` put in `cluster`.
pub fn place_in_cluster(scene: &mut Scene, instances: &[u32], cluster: Option<(u8, u16)>) {
    for &index in instances {
        if let Some(instance) = scene.instances.get_mut(index as usize) {
            instance.cluster = cluster;
        }
    }
}

/// Name `instances` and the meshes from `first_mesh` on as layer `layer`'s
/// in `out.origins` and `out.meshes`, so the origins cover the scene
/// (Reach's `name_layer` rule, for a compose that pushed through `Scene`).
pub fn name_layer_origins(out: &mut LevelScene, layer: u16, instances: std::ops::Range<u32>, first_mesh: u32) {
    for index in instances {
        if out.origins.len() == index as usize {
            let pick = out.scene.instances[index as usize].pick;
            out.origins.push(InstanceOrigin::Layer { layer, pick });
        }
    }
    for (local, mesh) in (first_mesh..out.scene.meshes.len() as u32).enumerate() {
        if out.meshes.len() == mesh as usize {
            out.meshes.push(MeshOrigin { bsp: 0, mesh: u16::try_from(local).unwrap_or(u16::MAX), layer: Some(layer) });
        }
    }
}

// ---------------------------------------------------------------- Halo CE

/// How much nearer `sort bias` sorts a group
/// (`_rasterizer_dynamic_unlit_geometry_draw`); the executor's offset adds
/// to the distance, so it is taken off.
const CE_SORT_BIAS: f32 = 0.25;

/// What a sphere behind the eye covers on screen, for
/// `render_frustum_sphere_diameter_in_pixels`: drawn, at its own size.
const BEHIND_EYE: f32 = 1.0e6;

/// A build_sprite strip's corners (left bottom, right bottom, right top,
/// left top: `sprite_vertices`' 00, 01, 11, 10) as two triangles, each
/// wound as the strip winds it.
const STRIP_TRIANGLES: [usize; 6] = [0, 1, 2, 2, 1, 3];

/// Each strip corner's unit square place (the zsprite stream).
const STRIP_UNITS: [[f32; 2]; 4] = [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]];

/// A Halo CE framebuffer blend as the gen3 blend of the same factors
/// (`srcblend_table`, `destblend_table`, `blendop_table`); `subtract` and
/// `component min` have none and draw alpha blended.
pub(in crate::app::model_preview) fn ce_gen3_blend(blend: FramebufferBlend) -> Gen3Blend {
    match blend {
        FramebufferBlend::Multiply => Gen3Blend::Multiply,
        FramebufferBlend::DoubleMultiply => Gen3Blend::DoubleMultiply,
        FramebufferBlend::Add => Gen3Blend::Additive,
        FramebufferBlend::ComponentMax => Gen3Blend::Maximum,
        FramebufferBlend::AlphaMultiplyAdd => Gen3Blend::PreMultiplied,
        FramebufferBlend::AlphaBlend | FramebufferBlend::Subtract | FramebufferBlend::ComponentMin => Gen3Blend::AlphaBlend,
    }
}

/// `render_frustum_sphere_diameter_in_pixels` (the GL preview's `pixels`):
/// how many pixels across a sphere of `radius` at `center` (world space)
/// covers in `view`, `right` its right axis, `half_width` half the
/// viewport's width. Behind the eye: [`BEHIND_EYE`].
fn screen_diameter(view: &View, center: [f32; 3], right: [f32; 3], radius: f32, half_width: f32) -> f32 {
    let middle = view.clip(center);
    let side = view.clip(std::array::from_fn(|k| center[k] + right[k] * radius));
    if middle[3] <= 1.0e-6 || side[3] <= 1.0e-6 {
        return BEHIND_EYE;
    }
    ((side[0] / side[3] - middle[0] / middle[3]).abs() * half_width * 2.0).max(0.0)
}

/// `world` in the space `to_world` takes to the world.
fn local_frame(to_world: &[f32; 12], world: &ViewFrame) -> ViewFrame {
    if *to_world == IDENTITY_TRANSFORM {
        return *world;
    }
    let inverse = affine_inverse(to_world);
    let turn = |v: [f32; 3]| normalize(transform_vector(&inverse, v));
    ViewFrame { eye: transform_point(&inverse, world.eye), forward: turn(world.forward), right: turn(world.right), up: turn(world.up) }
}

/// One Halo CE sprite strip (`[x, y, z, u, v]` in the object's space) as
/// two triangles in the world: each corner carried by `to_world`, its uv
/// and unit square kept, `color` (red, green, blue, alpha) on every corner,
/// facing `normal`.
pub(in crate::app::model_preview) fn ce_world_corners(corners: [[f32; 5]; 4], color: [f32; 4], to_world: &[f32; 12], normal: [f32; 3]) -> [ParticleCorner; 6] {
    STRIP_TRIANGLES.map(|k| {
        let [x, y, z, u, v] = corners[k];
        ParticleCorner { place: transform_point(to_world, [x, y, z]), sprite: [u, v], next_sprite: [u, v], billboard: STRIP_UNITS[k], color, normal, ..ParticleCorner::default() }
    })
}

/// What a Halo CE part draws: its sprite image, blend and sort bias.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CePartKey {
    /// The image's address (one decoded image per sheet entry).
    pub image: usize,
    /// The framebuffer blend's list number.
    pub blend: i32,
    pub sort_bias: bool,
}

/// One Halo CE sprite in the world, and what it draws with.
pub(in crate::app::model_preview) struct CeQuad {
    pub(in crate::app::model_preview) key: CePartKey,
    pub(in crate::app::model_preview) image: Arc<Image>,
    pub(in crate::app::model_preview) blend: FramebufferBlend,
    pub(in crate::app::model_preview) corners: [ParticleCorner; 6],
    /// Whether it has a second map (not drawn).
    pub(in crate::app::model_preview) secondary: bool,
}

/// A Halo CE object's effects and particle systems placed in the world
/// (module doc), run by the GL preview's own simulations in the object's
/// space, at rest: no function on, white change colours, no pose.
pub struct CeScenerySet {
    /// What it is, for notes: the object definition and placement.
    pub name: String,
    /// The level object it belongs to (`Level::objects` index).
    pub object: Option<u32>,
    /// The object's space to the world.
    pub transform: [f32; 12],
    preview: Arc<RenderModelPreview>,
    /// Every effect its effects can run, by `def_key`.
    defs: HashMap<usize, Arc<CeEffectDef>>,
    effects: CeParticleField,
    systems: CeParticleSystemField,
    ground: f32,
    load: u64,
    time: f32,
}

impl CeScenerySet {
    fn new(name: String, preview: Arc<RenderModelPreview>, transform: [f32; 12], ground: f32, load: u64) -> Self {
        let defs = reachable_defs(&preview.ce.effects).into_iter().map(|def| (def_key(&def), def)).collect();
        Self { name, object: None, transform, preview, defs, effects: CeParticleField::default(), systems: CeParticleSystemField::default(), ground, load, time: 0.0 }
    }

    /// Where its object's space starts, in the world.
    pub fn origin(&self) -> [f32; 3] {
        [self.transform[9], self.transform[10], self.transform[11]]
    }

    /// The time it was last run to.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Run everything to `time` (seconds) as the GL preview does a frame:
    /// the effects first (`effects_update` in the tick, `advance_ce_effects`),
    /// then the attached particle systems (`particle_systems_update`), each
    /// counting the other's particles against the shared array; a fresh set
    /// starts a pre-roll short of `time`.
    pub fn advance_to(&mut self, time: f32) {
        let at_rest = |_object: u8| CeObjectInputs { outputs: [0.0; 4], active: [false; 4], change_colors: [[1.0; 3]; 4] };
        let others = self.systems.particle_count();
        let to = CeAdvanceTo { bones: None, ground: self.ground, time, load: self.load };
        self.effects.advance(&self.preview.ce.effects, &CeEventPlays::default(), at_rest, to, others);
        let others = self.effects.system_particle_count();
        let to = CeAdvanceTo { bones: None, ground: self.ground, time, load: self.load };
        self.systems.advance(&self.preview.ce.particle_systems, |_object: u8| ([0.0; 4], [false; 4], [[1.0; 3]; 4]), to, others);
        self.time = time;
    }

    /// Every sprite for `view` (world space), as `ce_groups` builds them:
    /// the particle systems effects' parts made, the attached particle
    /// systems, then the effects' particles; each with its image (a sprite
    /// whose image did not decode is left out).
    pub(in crate::app::model_preview) fn quads(&mut self, view: &View) -> Vec<CeQuad> {
        let world = view_frame_of(view);
        let to_world = self.transform;
        let local = local_frame(&to_world, &world);
        let scale = max_axis_scale(&to_world);
        let half_width = view.size[0].max(1) as f32 * 0.5;
        let right = world.right;
        let pixels = |center: [f32; 3], radius: f32| screen_diameter(view, transform_point(&to_world, center), right, radius * scale, half_width);
        let pixel_of = |center: [f32; 3]| 2.0 / pixels(center, 1.0).max(1.0e-4);
        let normal = world.forward.map(|axis| -axis);
        let preview = Arc::clone(&self.preview);
        let mut out = Vec::new();
        let mut push = |image: Option<Arc<Image>>, blend: FramebufferBlend, sort_bias: bool, secondary: bool, color: [f32; 4], corners: [[f32; 5]; 4]| {
            let Some(image) = image else { return };
            let key = CePartKey { image: Arc::as_ptr(&image) as usize, blend: blend.shader_number(), sort_bias };
            out.push(CeQuad { key, image, blend, corners: ce_world_corners(corners, color, &to_world, normal), secondary });
        };
        for (effect, system, quad) in self.effects.system_quads(&preview.ce.effects, &local, pixel_of) {
            let image = self
                .defs
                .get(&effect)
                .and_then(|def| def.systems.get(system))
                .and_then(|def| def.sheets.get(quad.sheet))
                .and_then(|sheet| sheet.images.get(quad.image))
                .cloned()
                .flatten();
            push(image, quad.blend, quad.sort_bias, quad.secondary.is_some(), quad.color, quad.corners);
        }
        for quad in self.systems.quads(&preview.ce.particle_systems, &local, pixel_of) {
            let image = preview
                .ce
                .particle_systems
                .get(quad.system)
                .and_then(|system| system.def.sheets.get(quad.sheet))
                .and_then(|sheet| sheet.images.get(quad.image))
                .cloned()
                .flatten();
            push(image, quad.blend, quad.sort_bias, quad.secondary.is_some(), quad.color, quad.corners);
        }
        for quad in self.effects.quads(&preview.ce.effects, None, &local, pixels) {
            let image = self.defs.get(&quad.effect).and_then(|def| def.particles.get(quad.def)).and_then(|particle| particle.images.get(quad.image)).cloned().flatten();
            push(image, quad.blend, quad.sort_bias, quad.secondary.is_some(), quad.color, quad.corners);
        }
        out
    }
}

/// The sets' corners for the views they are drawn from, by part.
pub struct CeSceneryFeed {
    state: Mutex<CeFeedState>,
}

struct CeFeedState {
    sets: Vec<CeScenerySet>,
    /// (set, key) → part index.
    parts: HashMap<(usize, CePartKey), usize>,
    view: Option<View>,
    data: Vec<StorageData>,
}

impl CeSceneryFeed {
    /// Every part's corners for `view`, kept for the next ask from the same view.
    fn refresh(state: &mut CeFeedState, view: &View) {
        if state.view.as_ref() == Some(view) {
            return;
        }
        let mut corners: Vec<Vec<ParticleCorner>> = (0..state.parts.len()).map(|_| Vec::new()).collect();
        for (set, scenery) in state.sets.iter_mut().enumerate() {
            for quad in scenery.quads(view) {
                if let Some(part) = state.parts.get(&(set, quad.key)).and_then(|&part| corners.get_mut(part)) {
                    part.extend(quad.corners);
                }
            }
        }
        state.data = corners.iter().map(|part| StorageData::new(Arc::from(pack_corners(part)))).collect();
        state.view = Some(*view);
    }
}

impl CornerFeed for CeSceneryFeed {
    fn corners(&self, part: usize, view: &View) -> StorageData {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Self::refresh(&mut state, view);
        state.data.get(part).cloned().unwrap_or_else(|| StorageData::new(Arc::from(Vec::new())))
    }
}

/// What a Halo CE layer attached.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CeSceneryCounts {
    pub sets: usize,
    /// Parts drawn (an image, blend and sort bias of a set).
    pub parts: usize,
    /// The most sprites the parts drew over the load's and probe views.
    pub quads: usize,
}

/// Halo CE's effect scenery in a scene (module doc).
pub struct CeSceneryLayer {
    pub feed: Option<Arc<CeSceneryFeed>>,
    instances: Vec<u32>,
    set_instances: Vec<Vec<u32>>,
    /// What was left out, and why.
    pub notes: Vec<String>,
    pub counts: CeSceneryCounts,
}

/// Six views of `origin`, each from six units off it, looking at it: four
/// round it level, one from above, one from below.
fn probe_views(origin: [f32; 3]) -> Vec<View> {
    const SIZE: [u32; 2] = [640, 360];
    let quarter = std::f32::consts::FRAC_PI_2;
    let turns = [(0.0, 0.0), (quarter, 0.0), (2.0 * quarter, 0.0), (-quarter, 0.0), (0.0, -1.4), (0.0, 1.4)];
    turns
        .iter()
        .map(|&(yaw, pitch)| {
            let camera = |p: [f32; 3]| FreeCamera { position: RealPoint3d { x: p[0], y: p[1], z: p[2] }, yaw, pitch, fov_y: 1.2, speed: 1.0 };
            let forward = camera(origin).view(SIZE).forward;
            camera(std::array::from_fn(|k| origin[k] - forward[k] * 6.0)).view(SIZE)
        })
        .collect()
}

/// What one part of a set showed over the views it was sized from.
struct PartSeen {
    key: CePartKey,
    image: Arc<Image>,
    blend: FramebufferBlend,
    most: usize,
    reach: Aabb,
    secondary: bool,
}

impl CeSceneryLayer {
    /// `sets` into `scene`: per set, a material, placeholder mesh and
    /// instance (tagged [`PARTICLES`](super::layer::PARTICLES), in no
    /// cluster) for each part it showed from `view` (the load's camera) or
    /// from six units off it along each way, sized for twice its most
    /// sprites there and bounded by every corner it drew. A part no such
    /// view showed has no instance. Halo CE's sprites read no depth.
    pub fn attach(mut sets: Vec<CeScenerySet>, scene: &mut Scene, view: &View) -> Self {
        let mut layer = Self { feed: None, instances: Vec::new(), set_instances: Vec::new(), notes: Vec::new(), counts: CeSceneryCounts::default() };
        let mut seen: Vec<Vec<PartSeen>> = Vec::with_capacity(sets.len());
        let origins: Vec<[f32; 3]> = sets.iter().map(CeScenerySet::origin).collect();
        for (set, origin) in sets.iter_mut().zip(&origins) {
            let mut parts: Vec<PartSeen> = Vec::new();
            for probe in std::iter::once(*view).chain(probe_views(*origin)) {
                let mut drawn: HashMap<CePartKey, usize> = HashMap::new();
                for quad in set.quads(&probe) {
                    *drawn.entry(quad.key).or_default() += 1;
                    let at = match parts.iter().position(|part| part.key == quad.key) {
                        Some(at) => at,
                        None => {
                            let reach = Aabb { min: *origin, max: *origin };
                            parts.push(PartSeen { key: quad.key, image: Arc::clone(&quad.image), blend: quad.blend, most: 0, reach, secondary: false });
                            parts.len() - 1
                        }
                    };
                    let part = &mut parts[at];
                    part.secondary |= quad.secondary;
                    for corner in &quad.corners {
                        part.reach.min = std::array::from_fn(|k| part.reach.min[k].min(corner.place[k]));
                        part.reach.max = std::array::from_fn(|k| part.reach.max[k].max(corner.place[k]));
                    }
                }
                for part in &mut parts {
                    part.most = part.most.max(drawn.get(&part.key).copied().unwrap_or(0));
                }
            }
            seen.push(parts);
        }
        layer.counts.sets = sets.len();
        let feed = Arc::new(CeSceneryFeed { state: Mutex::new(CeFeedState { sets, parts: HashMap::new(), view: None, data: Vec::new() }) });
        let mut keys: HashMap<(usize, CePartKey), usize> = HashMap::new();
        let (mut secondary, mut unported) = (0usize, 0usize);
        for (set, parts) in seen.into_iter().enumerate() {
            let mut own = Vec::new();
            for part in parts {
                let capacity = corner_capacity(part.most * STRIP_TRIANGLES.len());
                if capacity == 0 {
                    continue;
                }
                secondary += usize::from(part.secondary);
                unported += usize::from(matches!(part.blend, FramebufferBlend::Subtract | FramebufferBlend::ComponentMin));
                let index = keys.len();
                keys.insert((set, part.key), index);
                let look = SpriteShader { base_map: Some((part.image, ImageTexels::Linear, None)), ..SpriteShader::plain(ce_gen3_blend(part.blend)) };
                let sort_offset = if part.key.sort_bias { -CE_SORT_BIAS } else { 0.0 };
                let fed = MaterialFeed { feed: Arc::clone(&feed) as Arc<dyn CornerFeed>, part: index, sort_offset };
                scene.materials.push(MaterialEntry { passes: Arc::new(ParticleMaterial::new(Arc::new(look), [[0.0; 4]; 10], 0.0, None, fed)) });
                let material = MaterialId(scene.materials.len() as u32 - 1);
                let instance = add_part(scene, placeholder_mesh(capacity, material, origins[set], part.reach), None);
                own.push(instance);
                layer.instances.push(instance);
                layer.counts.parts += 1;
                layer.counts.quads += part.most;
            }
            layer.set_instances.push(own);
        }
        {
            let mut state = feed.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.data = (0..keys.len()).map(|_| StorageData::new(Arc::from(Vec::new()))).collect();
            state.parts = keys;
        }
        if secondary > 0 {
            layer.notes.push(format!("{secondary} Halo CE particle parts draw without their second map"));
        }
        if unported > 0 {
            layer.notes.push(format!("{unported} Halo CE particle parts blend by subtract or component min, drawn alpha blended"));
        }
        layer.feed = Some(feed);
        layer
    }

    /// Set `set`'s scene instances (in the order the sets were given).
    pub fn instances_of(&self, set: usize) -> &[u32] {
        self.set_instances.get(set).map(Vec::as_slice).unwrap_or_default()
    }

    /// The layer's instances, whole (fade 1), for a stage's visible set.
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.instances.iter().map(|&instance| (instance, 1.0)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::effects::systems::STILL_TIME;
    use crate::app::model_preview::next::scene::bounds::translation;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::scenario::scenario_zone_state::level_load;

    /// Halo 3 and ODST read only effect scenery; Reach, Halo 4, Halo 2 and
    /// Halo CE read scenery too (control: Halo 3 does not).
    #[test]
    fn objects_follow_the_game() {
        for game in [GameId::Halo3, GameId::Halo3Odst] {
            let objects = SceneryObjects::of_game(game);
            assert!(objects.takes(ObjectType::EffectScenery), "{game:?}");
            assert!(!objects.takes(ObjectType::Scenery), "{game:?} keeps FX's rule");
        }
        for game in [GameId::HaloReach, GameId::Halo4, GameId::Halo2, GameId::HaloCe] {
            let objects = SceneryObjects::of_game(game);
            assert!(objects.takes(ObjectType::Scenery) && objects.takes(ObjectType::EffectScenery), "{game:?}");
        }
    }

    /// Group names give their tags; a name that is no object group none.
    #[test]
    fn object_groups_name_their_tags() {
        assert_eq!(object_group_tag("effect_scenery"), Some(*b"efsc"));
        assert_eq!(object_group_tag("scenery"), Some(*b"scen"));
        assert_eq!(object_group_tag("device_machine"), Some(*b"mach"));
        assert_eq!(object_group_tag("effect"), None);
        assert_eq!(object_group_tag("Scenery"), None, "names are the definitions' own, lower case");
    }

    /// Each Halo CE blend that has a gen3 match draws with the factors and
    /// operation `FramebufferBlend::gl` gives (the particle pass state's
    /// colour blend); `subtract` and `component min` fall back to alpha
    /// blend. Control: add's factors are not alpha blend's state.
    #[test]
    fn ce_blends_draw_with_the_same_factors() {
        use crate::app::model_preview::dx9::passes::{Dx9BlendEquation, Dx9BlendFactor};
        use crate::app::model_preview::next::effects::material::particle_state;
        use wgpu::{BlendComponent, BlendFactor, BlendOperation};
        let factor = |f: Dx9BlendFactor| match f {
            Dx9BlendFactor::Zero => BlendFactor::Zero,
            Dx9BlendFactor::One => BlendFactor::One,
            Dx9BlendFactor::SrcColor => BlendFactor::Src,
            Dx9BlendFactor::OneMinusSrcColor => BlendFactor::OneMinusSrc,
            Dx9BlendFactor::SrcAlpha => BlendFactor::SrcAlpha,
            Dx9BlendFactor::OneMinusSrcAlpha => BlendFactor::OneMinusSrcAlpha,
            Dx9BlendFactor::DstColor => BlendFactor::Dst,
            Dx9BlendFactor::OneMinusDstColor => BlendFactor::OneMinusDst,
            Dx9BlendFactor::DstAlpha => BlendFactor::DstAlpha,
            Dx9BlendFactor::OneMinusDstAlpha => BlendFactor::OneMinusDstAlpha,
            _ => BlendFactor::Constant,
        };
        let operation = |e: Dx9BlendEquation| match e {
            Dx9BlendEquation::Add => BlendOperation::Add,
            Dx9BlendEquation::Subtract => BlendOperation::Subtract,
            Dx9BlendEquation::ReverseSubtract => BlendOperation::ReverseSubtract,
            Dx9BlendEquation::Min => BlendOperation::Min,
            Dx9BlendEquation::Max => BlendOperation::Max,
        };
        let of_ce = |blend: FramebufferBlend| {
            let dx9 = blend.gl();
            BlendComponent { src_factor: factor(dx9.source), dst_factor: factor(dx9.destination), operation: operation(dx9.equation) }
        };
        let drawn = |blend: Gen3Blend| particle_state(&SpriteShader::plain(blend)).blend[0].state().map(|state| state.color);
        for blend in [
            FramebufferBlend::AlphaBlend,
            FramebufferBlend::Multiply,
            FramebufferBlend::DoubleMultiply,
            FramebufferBlend::Add,
            FramebufferBlend::ComponentMax,
            FramebufferBlend::AlphaMultiplyAdd,
        ] {
            assert_eq!(drawn(ce_gen3_blend(blend)), Some(of_ce(blend)), "{blend:?}");
        }
        assert_eq!(ce_gen3_blend(FramebufferBlend::Subtract), Gen3Blend::AlphaBlend);
        assert_eq!(ce_gen3_blend(FramebufferBlend::ComponentMin), Gen3Blend::AlphaBlend);
        assert_ne!(drawn(Gen3Blend::AlphaBlend), Some(of_ce(FramebufferBlend::Add)), "another blend's factors disagree");
    }

    /// A strip becomes the two triangles it draws, (0, 1, 2) and (2, 1, 3),
    /// each corner keeping its uv, unit square and colour; a placement
    /// carries every corner (control: at rest they stay put, moved they
    /// all move).
    #[test]
    fn ce_quads_become_two_triangles_in_the_world() {
        let strip = [[0.0, 0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0, 1.0], [0.0, 1.0, 0.0, 0.0, 0.0], [1.0, 1.0, 0.0, 1.0, 0.0]];
        let color = [0.25, 0.5, 0.75, 1.0];
        let at_rest = ce_world_corners(strip, color, &IDENTITY_TRANSFORM, [0.0, 0.0, 1.0]);
        let places: Vec<[f32; 3]> = at_rest.iter().map(|c| c.place).collect();
        let corner = |k: usize| [strip[k][0], strip[k][1], strip[k][2]];
        assert_eq!(places, vec![corner(0), corner(1), corner(2), corner(2), corner(1), corner(3)]);
        assert_eq!((at_rest[5].sprite, at_rest[5].billboard), ([1.0, 0.0], [1.0, 1.0]));
        assert_eq!((at_rest[1].sprite, at_rest[1].billboard), ([1.0, 1.0], [0.0, 1.0]));
        assert!(at_rest.iter().all(|c| c.color == color && c.next_sprite == c.sprite));
        let moved = ce_world_corners(strip, color, &translation([10.0, -2.0, 0.5]), [0.0, 0.0, 1.0]);
        for (a, b) in at_rest.iter().zip(&moved) {
            assert_eq!(b.place, [a.place[0] + 10.0, a.place[1] - 2.0, a.place[2] + 0.5]);
            assert_ne!(a.place, b.place, "a placement moves every corner");
        }
    }

    /// A sphere twice as far covers half as many pixels; behind the eye it
    /// counts as drawn ([`BEHIND_EYE`]); a bigger sphere covers more.
    #[test]
    fn screen_diameter_follows_distance() {
        let view = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 }.view([640, 480]);
        let frame = view_frame_of(&view);
        let ahead = |d: f32| std::array::from_fn::<f32, 3, _>(|k| frame.forward[k] * d);
        let near = screen_diameter(&view, ahead(10.0), frame.right, 1.0, 320.0);
        let far = screen_diameter(&view, ahead(20.0), frame.right, 1.0, 320.0);
        assert!(near > 0.0 && (near / far - 2.0).abs() < 1e-3, "{near} {far}");
        assert!(screen_diameter(&view, ahead(10.0), frame.right, 2.0, 320.0) > near * 1.9);
        assert_eq!(screen_diameter(&view, ahead(-10.0), frame.right, 1.0, 320.0), BEHIND_EYE);
    }

    /// `scenario` of `game`'s kit, loaded by the engine alone (no compose),
    /// and the kit as a tag source; `None` (skipped) without the kit.
    fn kit_level(game: GameId, scenario: &str) -> Option<(Level, TagSource)> {
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, game, &definitions);
        let Ok(level) = level_load(&mut provider, scenario, None, &CreationOptions::default()) else { panic!("the level loads") };
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, game);
        Some((level, source))
    }

    /// A camera six units behind `origin` along x, a little up, looking at it.
    fn behind(origin: [f32; 3]) -> FreeCamera {
        FreeCamera { position: RealPoint3d { x: origin[0] - 6.0, y: origin[1], z: origin[2] + 1.0 }, yaw: 0.0, pitch: -0.15, fov_y: 1.2, speed: 1.0 }
    }

    /// A gen3 or Halo 2 level's sets load as the object preview loads each
    /// object; a still holds one moment (the same time twice from fresh
    /// loads gives the same corners, another time others); some set stands
    /// in a cluster. The counts print.
    fn sets_run_to_one_moment(game: GameId, scenario: &str) {
        let Some((level, source)) = kit_level(game, scenario) else { return };
        let quads = |time: f32| {
            let mut loader = EffectSceneryLoader::new(&source, game);
            let mut sets = loader.sets(&level, time, None);
            let systems: usize = sets.iter().map(ParticleSet::len).sum();
            let clustered = sets.iter().filter(|set| object_cluster(&level, set.object).is_some()).count();
            let corners: Vec<Vec<[f32; 3]>> = sets
                .iter_mut()
                .flat_map(|set| {
                    let frame = view_frame_of(&behind(set.origin()).view([640, 360]));
                    set.quads(&frame)
                })
                .map(|q| q.corners.iter().map(|c| c.place).collect())
                .collect();
            (sets.len(), systems, clustered, corners, loader.notes)
        };
        let (count, systems, clustered, first, notes) = quads(STILL_TIME);
        let total: usize = first.iter().map(Vec::len).sum();
        println!("{scenario}: {count} sets ({clustered} in a cluster), {systems} systems, {total} corners at {STILL_TIME} s; notes {notes:?}");
        assert!(count > 0, "{scenario} places objects whose attached effects have particle systems");
        assert!(total > 0, "something is in flight at the still's moment");
        assert!(clustered > 0, "the collision puts some set's object in a cluster");
        let (_, _, _, again, _) = quads(STILL_TIME);
        assert_eq!(first, again, "the same moment twice is the same particles");
        let (_, _, _, later, _) = quads(STILL_TIME + 0.5);
        assert_ne!(first, later, "another moment is other particles");
    }

    /// The names of the sets `objects` reads in `level`, and which are
    /// vehicles' (`Level::objects` index in the name).
    fn set_names(level: &Level, source: &TagSource, game: GameId, objects: SceneryObjects) -> (Vec<String>, usize) {
        let mut loader = EffectSceneryLoader::new(source, game).with_objects(objects);
        let names: Vec<String> = loader.sets(level, STILL_TIME, None).into_iter().map(|set| set.name).collect();
        let vehicles = level
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| level.scenario.placements.get(o.placement as usize).is_some_and(|p| p.kind == ObjectType::Vehicle))
            .filter(|(i, _)| names.iter().any(|n| n.ends_with(&format!("(object {i})"))))
            .count();
        (names, vehicles)
    }

    /// Halo 4: `attachments_new` runs for every created object (X360
    /// 0x84A4DC88), so ca_blood_crash's grav-lift crate starts its unscaled
    /// grav-lift effect (the map has no effect scenery: FX's old rule
    /// started nothing, the control); no parked vehicle starts one (the
    /// ghosts' antigrav lifts wait on `driver_seat_power`, the banshee's
    /// trails on its engine). The outside cannons make no set: their
    /// unscaled `ff_grav_lift` effect is a light volume alone, and sits on
    /// `fx_gravlift`, a marker their render model lacks (Halo 4's lookup
    /// then gives no marker, `internal_object_get_markers_by_string_id`).
    #[test]
    fn halo4_every_objects_attachments_start_by_their_scale() {
        let Some((level, source)) = kit_level(GameId::Halo4, "levels\\multi\\ca_blood_crash\\ca_blood_crash") else { return };
        assert_eq!(SceneryObjects::of_game(GameId::Halo4), SceneryObjects::Attached);
        let (names, vehicles) = set_names(&level, &source, GameId::Halo4, SceneryObjects::of_game(GameId::Halo4));
        println!("ca_blood_crash: {} sets {names:?}, {vehicles} vehicle sets", names.len());
        assert!(!names.iter().any(|n| n.contains("outsidecannon")), "the outside cannons attach no particles at a marker they have");
        assert!(names.iter().any(|n| n.contains("ca_crash_gravlift")), "the grav-lift crate's effect starts");
        assert_eq!(vehicles, 0, "a parked vehicle's effects all wait on a scale that is off");
        let (fx, _) = set_names(&level, &source, GameId::Halo4, SceneryObjects::EffectScenery);
        assert!(fx.is_empty(), "control: the effect-scenery rule starts nothing here: {fx:?}");
    }

    /// Reach 35_island: the Covenant heat vents' unscaled grav-lift effect
    /// starts on every vent crate (the control), but no parked vehicle's:
    /// every effect with particles they attach waits on a scale off at rest
    /// (the ghosts' antigrav lifts on `driver_seat_power`, the banshees'
    /// trails and boosts, the Falcons' thrusters). The mounted plasma
    /// turrets start their unscaled tripod effect, a light volume alone;
    /// their model's `transition effect` particles wait on the event.
    #[test]
    fn reach_parked_vehicles_start_no_effects() {
        let Some((level, source)) = kit_level(GameId::HaloReach, "levels\\multi\\35_island\\35_island") else { return };
        let (names, vehicles) = set_names(&level, &source, GameId::HaloReach, SceneryObjects::of_game(GameId::HaloReach));
        let vents = names.iter().filter(|n| n.contains("covy_heat_vent")).count();
        println!("35_island: {} sets, {vents} heat vent sets, {vehicles} vehicle sets", names.len());
        assert!(vents > 1, "the heat vents' unscaled effects start: {names:?}");
        assert_eq!(vehicles, 0, "no parked vehicle starts an effect: {names:?}");
    }

    /// Reach: forge_halo's effect scenery and attaching scenery.
    #[test]
    fn reach_effect_scenery_runs_to_one_moment() {
        sets_run_to_one_moment(GameId::HaloReach, "levels\\multi\\forge_halo\\forge_halo");
    }

    /// Halo 2: elongation's fire, steam and spark scenery
    /// (`effects\scenery\...` scenery, each attaching its effect).
    #[test]
    fn halo2_effect_scenery_runs_to_one_moment() {
        sets_run_to_one_moment(GameId::Halo2, "scenarios\\multi\\elongation\\elongation");
    }

    /// The first of Halo CE's a10 and b40 whose objects bring effects or
    /// particle systems (steam jets, flames, sparks), loaded: its sets and
    /// level. `None` without the kit.
    fn ce_level_with_sets(time: f32) -> Option<(Level, TagSource, Vec<CeScenerySet>, Vec<String>)> {
        let mut last = None;
        for scenario in ["levels\\a10\\a10", "levels\\b40\\b40"] {
            let (level, source) = kit_level(GameId::HaloCe, scenario)?;
            let mut loader = EffectSceneryLoader::new(&source, GameId::HaloCe);
            let sets = loader.ce_sets(&level, time);
            println!("{scenario}: {} Halo CE effect scenery sets; notes {:?}", sets.len(), loader.notes);
            let found = !sets.is_empty();
            let notes = loader.notes;
            last = Some((level, source, sets, notes));
            if found {
                break;
            }
        }
        last
    }

    /// Halo CE: a level's objects' effects and particle systems run to one
    /// moment (two fresh loads give the same sprites from the same views);
    /// a load run on half a second before it draws gives others. A fresh load starts
    /// its pre-roll `PRE_ROLL` short of the time from fixed seeds
    /// (`CeParticleField::advance`), so its picture does not depend on the
    /// time it is loaded at: time is seen by running on, as a frame does.
    /// Gen3 sets are none there.
    #[test]
    fn ce_effect_scenery_runs_to_one_moment() {
        let places = |sets: &mut [CeScenerySet]| -> Vec<Vec<[f32; 3]>> {
            sets.iter_mut().map(|set| set.quads(&behind(set.origin()).view([640, 360])).iter().flat_map(|q| q.corners.iter().map(|c| c.place)).collect()).collect()
        };
        let Some((level, source, mut sets, _)) = ce_level_with_sets(STILL_TIME) else { return };
        let gen3 = EffectSceneryLoader::new(&source, GameId::HaloCe).sets(&level, STILL_TIME, None).len();
        let first = places(&mut sets);
        let count = sets.len();
        let total: usize = first.iter().map(Vec::len).sum();
        println!("Halo CE: {count} sets, {total} corners at {STILL_TIME} s");
        assert!(count > 0, "a10 or b40 places objects that attach effects or particle systems");
        assert!(total > 0, "something is in flight at the still's moment");
        assert_eq!(gen3, 0, "Halo CE's systems are its own, not gen3 sets");
        let (_, _, mut fresh, _) = ce_level_with_sets(STILL_TIME).expect("the kit is there");
        assert_eq!(first, places(&mut fresh), "the same moment twice is the same sprites");
        // A third load, run on before it draws: its sprites draw from the
        // same draw-random state as the first's (`quads` advances it, a run
        // does not), so only the simulation's time can tell them apart.
        let (_, _, mut run_on, _) = ce_level_with_sets(STILL_TIME).expect("the kit is there");
        for set in &mut run_on {
            set.advance_to(STILL_TIME + 0.5);
        }
        let later = places(&mut run_on);
        println!("Halo CE: {} corners at {} s", later.iter().map(Vec::len).sum::<usize>(), STILL_TIME + 0.5);
        assert_ne!(first, later, "another moment is other sprites");
    }

    /// Halo CE's layer drawn by FX's particle stage over a grey clear
    /// changes the picture from a camera behind one of its sets; control:
    /// the same frame with the stage selecting objects draws the bare
    /// clear. Prints the counts.
    #[test]
    fn ce_effect_scenery_draws_through_the_particle_stage() {
        use crate::app::model_preview::next::effects::layer::particle_stage;
        use crate::app::model_preview::next::gpu::DEPTH_CLEAR;
        use crate::app::model_preview::next::harness::{device, shot::shoot};
        use crate::app::model_preview::next::scene::DrawableTags;
        use crate::app::model_preview::next::stages::{ClearValues, FrameDesc, StageDesc, StageKind, TargetRef, TargetSet};
        const SIZE: [u32; 2] = [640, 360];
        let Some((_, _, sets, _)) = ce_level_with_sets(STILL_TIME) else { return };
        assert!(!sets.is_empty(), "a10 or b40 brings Halo CE effect scenery");
        let Some(_gpu) = device::gpu_for("ce_effect_scenery_draws_through_the_particle_stage") else { return };
        let origins: Vec<[f32; 3]> = sets.iter().map(CeScenerySet::origin).collect();
        let mut scene = Scene::default();
        let load_view = behind(origins[0]).view([1280, 720]);
        let layer = CeSceneryLayer::attach(sets, &mut scene, &load_view);
        println!("Halo CE layer: {:?}; notes {:?}", layer.counts, layer.notes);
        assert!(layer.counts.parts > 0, "some part drew from the load or probe views");
        let clear = StageDesc {
            name: "clear",
            kind: StageKind::Clear,
            targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            clear: Some(ClearValues { color: Some([0.5, 0.5, 0.5, 1.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
            ..StageDesc::default()
        };
        let frame = |tags: DrawableTags| {
            let mut stage = particle_stage(TargetRef::Ldr, TargetRef::Depth);
            stage.select.tags = tags;
            FrameDesc { targets: Vec::new(), stages: vec![clear.clone(), stage], shaders: Vec::new() }
        };
        let differing = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x != y).count();
        let mut best = 0;
        for (set, origin) in origins.iter().enumerate().take(6) {
            if layer.instances_of(set).is_empty() {
                continue;
            }
            let view = behind(*origin).view(SIZE);
            let with = shoot(&scene, &frame(super::super::layer::PARTICLES), &view, SIZE);
            let control = shoot(&scene, &frame(DrawableTags::OBJECT), &view, SIZE);
            let bare = control.ldr.as_chunks::<4>().0.first().copied().unwrap_or_default();
            let off_clear = control.ldr.as_chunks::<4>().0.iter().filter(|px| **px != bare).count();
            let changed = differing(&with.ldr, &control.ldr);
            println!("  set {set} at {origin:?}: the particles change {changed} px; the control leaves {off_clear} px off the clear");
            assert_eq!(off_clear, 0, "a stage selecting another tag draws nothing");
            best = best.max(changed);
        }
        assert!(best >= 50, "no camera saw the Halo CE particles change the picture (best {best} px)");
    }
}
