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
//!   placeholder part per sprite image, look (framebuffer blend, nonlinear
//!   tint, second map) and sort bias, each fed its sprite records per view
//!   through the object view's `effect` program (`CeFedSprites`), with the
//!   level's vertex fog.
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
//! structure's collision (Halo 3's colliders and Halo CE's point physics
//! meet the level: [`LevelSurface`]). Halo CE: each part sorts from its
//! sprites' centroid in the view (`CeFedSprites::view_sort`, as the game
//! sorts each submitted group, `build_sprites_end`), where a part is a set's
//! sprites of one image, look and sort bias (the game's groups are per
//! definition, which can join two images or split one); the simulations'
//! `draw_random` advances per quads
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
use super::material::CornerFeed;
use super::systems::{ParticleSet, SetFlight, affine_inverse, view_frame_of};
use crate::app::model_preview::ce::blend::FramebufferBlend;
use crate::app::model_preview::ce::effects::{CeAdvanceTo, CeEffectDef, CeEventPlays, CeObjectInputs, CeParticleField, CeParticleLight, def_key, reachable_defs};
use blam_sim::render::render_objects_static_lighting_halo1::light_particle;
use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1BspAssembly, Halo1LevelAssembly};
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use crate::app::model_preview::ce::particle_systems::CeParticleSystemField;
use crate::app::model_preview::common::attached::attachment_refs;
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::common::view::{PlacementTurn, ViewFrame};
use crate::app::model_preview::gen3::effects::strips::Gen3StripAt;
use blam_sim::effects::effects::projectiles::ProjectilePartAt;
use crate::app::model_preview::data::RenderModelPreview;
use crate::app::model_preview::next::camera::{FreeCamera, View};
use crate::app::model_preview::next::games::halo3::objects::placement_transform;
use crate::app::model_preview::next::level::scene_build::{InstanceOrigin, LevelScene, MeshOrigin};
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM, max_axis_scale, normalize, transform_point, transform_vector};
use crate::app::model_preview::next::scene::material::{MaterialEntry, StorageData};
use crate::app::model_preview::next::scene::{MaterialId, Scene};
use crate::app::model_preview::particles::{ParticleCorner, ParticleSystem};
use crate::app::model_preview::ce::sprite_sheet::CeSecondaryDraw;
use crate::app::model_preview::next::games::halo_ce::level_view::CeLevelView;
use crate::app::model_preview::next::games::halo_ce::object_sprites::{CeFedSprites, CeObjectSprite, RunLook, effect_sprite, sprite_records};
use super::shader::PARTICLE_ENTRY;
use blam_sim::render::render_fog_halo1::{FogVertexConstants, vertex_fog_survival};
use crate::app::model_preview::common::grid::particle_ground;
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
/// (Sapien `0x5C3F60`, the same rotation as `euler_basis`, with Halo 2's
/// scale-or-one), else Halo 3's (`euler_basis`, which Reach and Halo CE's
/// composes place by too).
pub fn placement_transform_of(game: GameId, placement: &Placement) -> [f32; 12] {
    if game == GameId::Halo2 {
        let p = placement.position;
        crate::app::model_preview::next::level::halo2_compose::placement_transform([p.x, p.y, p.z], placement.rotation, placement.scale_or_one())
    } else {
        placement_transform(placement)
    }
}

/// `parts` on an object placed with `turn`: each that kept the world's axes
/// when its effect was made taken back through the turn by `place` (the
/// part's `placed_by`, [`PartFollow::placed_by`](crate::app::model_preview::common::view::PartFollow::placed_by)), so `to_world` lands it
/// where the game makes it; the rest shared as they are.
fn placed_by<T>(parts: &[Arc<T>], turn: &PlacementTurn, place: impl Fn(&T, &PlacementTurn) -> Option<T>) -> Vec<Arc<T>> {
    parts.iter().map(|part| place(part, turn).map_or_else(|| Arc::clone(part), Arc::new)).collect()
}

/// The space an object's particle `systems` run in, and the systems in it,
/// for a placement `to_world`. Halo 3 drops a placement's scale from its
/// particles: a location's matrix carries the object's scale only in its
/// position (`node × marker`, Ares `render_models.cpp:237`), and MCC Sapien's
/// `c_particle_emitter::calc_matrix` (0x1407A0410) copies it unscaled into
/// the emitter, whose spawn turns offsets and velocities by its 3×3 alone
/// (Ares `particle_emitter.cpp:652`) and whose draw uploads only its
/// forward, left, up and position (0x1408313B5: `+4`, `+0x10`, `+0x1C`,
/// `+0x28`, never the scale at `+0`). So a scale-2 altar's trails travel and
/// size as a scale-1 one's, from twice as far off its origin. Reach's MCC
/// Sapien does the same (`calc_matrix` 0x1409661E0, upload 0x140B8B4CE);
/// ODST is taken as Halo 3's (its engine, not read). Halo 4's GPU draw
/// uploads the same four rows (0x140C66372), but another of its draws reads
/// the matrix whole (0x140C63391), so Halo 4, and Halo 2 and Halo CE, keep
/// the scaled space.
fn particle_space(game: GameId, to_world: [f32; 12], systems: Vec<Arc<ParticleSystem>>) -> ([f32; 12], Vec<Arc<ParticleSystem>>) {
    let scale = max_axis_scale(&to_world);
    if !matches!(game, GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach) || scale <= 0.0 || (scale - 1.0).abs() < 1e-6 {
        return (to_world, systems);
    }
    let mut space = to_world;
    for k in 0..3 {
        let axis = normalize([to_world[3 * k], to_world[3 * k + 1], to_world[3 * k + 2]]);
        space[3 * k..3 * k + 3].copy_from_slice(&axis);
    }
    let systems = systems
        .into_iter()
        .map(|system| {
            let mut placed = (*system).clone();
            placed.position = system.position.map(|v| v * scale);
            Arc::new(placed)
        })
        .collect();
    (space, systems)
}

/// Whether a created object's attachments run in the level at rest. Halo
/// CE: not for a placement flagged `not placed / automatically`. The game
/// does not create it at load (`object_new_from_scenario` MCC `0x804AE0`
/// returns none for an initial placement with that bit, 2-ce §1.4, §1.6).
/// A script creates it later (`object_create`, `object_new_by_name` MCC
/// `0x804A60`), and its attachments start then: a10's cryotube steam
/// (`cryotube_1_steam_1`.., `help_a10.hsc`) plays only while a pod opens.
/// Sapien's sync still creates it (S `0x4DC800`), so its model draws; its
/// effects, and its dynamic lights and their flares (`level_objects`), are
/// the game's at rest, as every other effect here is: a10's alert lights
/// (`cryo_explosion_light_2`..) stay dark.
///
/// Halo 3, ODST, Reach and Halo 4 the same (RH-FX): their creation at load
/// skips a placement with `not automatically` (placement flags bit 0) in
/// both passes, editor or not (the test is not under `game_in_editor`):
/// Halo 3 `object_placement_create_active_zone_set_objects` (halo3.dll
/// 0x18037915C, `!(flags & 1)`) and `object_placement_create_global_objects`
/// (0x180378DC0); ODST atlas_tag_test 0x140AF9620 and 0x140AF9C90; Reach
/// reach_tag_test 0x140D31560 and `scenario_object_is_placed_globally`
/// 0x140D34D90; Halo 4 halo4_tag_test 0x140E290E0 (0x140E2951F–37) and
/// 0x140E2C980. `Level::objects` leaves such placements out unless the
/// creation options ask for them (Sapien's option); when they are made,
/// their models draw and their effects wait on the script that would
/// create them. Halo 2 the same (H2-FX-AUDIT): its creation at load
/// (MCC halo2_mcc_tool 0xA69800) asks `sub_A6B4B0(type, placement, 0)`
/// (`object_placement.cpp` l.1185), which refuses `flags & 1` unless its
/// third argument says otherwise; only the script's `object_create`
/// (0xA6AB60) passes 1.
pub(in crate::app::model_preview) fn runs_at_rest(_game: GameId, placement: &Placement) -> bool {
    !placement.flags.not_automatically
}

/// Whether `object` attaches something it starts at rest: an `effect`
/// (Halo CE: or a `particle_system`) whose `primary scale` is unset (a
/// string id from Halo 2 on; Halo CE's `none` of `A out`..`D out`).
fn starts_effects_at_rest(object: &blam_tags::TagFile, game: GameId) -> bool {
    let effect = u32::from_be_bytes(*b"effe");
    let system = u32::from_be_bytes(*b"pctl");
    let contrail = u32::from_be_bytes(*b"cont");
    attachment_refs(object).any(|(group, _, attachment)| {
        let wanted = group == effect || (game == GameId::HaloCe && (group == system || group == contrail));
        let scale = attachment.read_string_id("primary scale").or_else(|| attachment.read_enum_option("primary scale"));
        wanted && scale.is_none_or(|name| name.is_empty() || name == "one" || name.eq_ignore_ascii_case("none"))
    })
}

/// A definition as the object preview loads it: its gen3/Halo 2 systems,
/// its Halo CE effects (when it has any), and where its particles land.
#[derive(Default)]
struct LoadedScenery {
    systems: Vec<Arc<ParticleSystem>>,
    /// Its started attachments' light volumes (`event_generate_part`'s
    /// `ltvl` parts), the same attachments as `systems`.
    volumes: Vec<crate::app::model_preview::gen3::effects::light_volumes::Gen3LightVolumeAt>,
    /// Its started attachments' beams (`beam` parts); a contrail on a still
    /// object draws nothing.
    beams: Vec<Arc<crate::app::model_preview::gen3::effects::strips::Gen3StripAt>>,
    /// Halo 4: its started attachments' point-to-point tracers (`trac`
    /// parts, RH-FX); a trailing one on a still object draws nothing.
    tracers: Vec<crate::app::model_preview::h4::tracers::H4TracerAt>,
    ce: Option<Arc<RenderModelPreview>>,
    ground: f32,
    /// The gen3 games: what decides, per placement, which of its effect
    /// attachments start ([`SceneryFunctions`]).
    functions: Option<SceneryFunctions>,
    /// Halo 3, ODST: its started attachments' water ripple parts (`rwrd`,
    /// H3-RIPPLE), the same attachments as `systems`.
    ripples: Vec<crate::app::model_preview::gen3::effects::ripples::Gen3RippleAt>,
    /// Halo 3, ODST: its started attachments' area screen effects (`sefc`
    /// parts, H3-SCREENFX), the same attachments as `systems`.
    screens: Vec<crate::app::model_preview::gen3::effects::screen::Gen3ScreenEffectAt>,
    /// Halo 3, ODST: its started attachments' parts that fire projectiles
    /// (`event_generate_part`'s object case, PROJ), the same attachments as
    /// `systems`.
    projectiles: Vec<Arc<blam_sim::effects::effects::projectiles::ProjectilePartAt>>,
}

/// What a projectile's own attachments draw as it flies (PROJ): their
/// effects' particle systems, light volumes and contrails, at its origin. A projectile has no
/// model (riverworld's `tower_pulse.projectile`), so it is not loaded as an
/// object preview: its attachments are read alone, and every location lands
/// on its origin (`part_markers`: no marker answers, the effect's own point).
/// Only the attachments `attachments_new` starts at rest: an unset primary
/// scale (one read from a function of the projectile is not traced).
#[derive(Default)]
struct ProjectileFeatures {
    systems: Vec<Arc<ParticleSystem>>,
    volumes: Vec<crate::app::model_preview::gen3::effects::light_volumes::Gen3LightVolumeAt>,
    contrails: Vec<Arc<crate::app::model_preview::gen3::effects::strips::Gen3StripAt>>,
    /// Its lens flare parts: the flare, its effect's events and the part's.
    flares: Vec<(String, Arc<blam_sim::effects::effects::EffectTimes>, usize)>,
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

    /// Halo 2's: the object's functions with its type's exports
    /// (`read_object_functions`, which takes `h2::function_exports`).
    fn read_halo2(object: &blam_tags::TagFile, model: Option<&blam_tags::TagFile>) -> Self {
        use crate::app::model_preview::common::fields::elements;
        let effect = u32::from_be_bytes(*b"effe");
        Self {
            functions: crate::app::model_preview::functions::read_object_functions(object, model).map(Arc::new),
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
    /// The projectiles effect parts fire, read once each (PROJ).
    projectiles: HashMap<String, Rc<ProjectileFeatures>>,
    /// The level's collision, once read ([`Self::level_collision`]).
    collision: Option<Arc<blam_sim::physics::collisions::LevelCollision>>,
    /// Halo CE: the decal definitions the last [`Self::ce_sets`]' effects
    /// can make, read once (the live decals' batch keys).
    pub(in crate::app::model_preview) decal_inputs: Option<Arc<blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalInputs>>,
    /// Halo CE: the decal vertex cache and `decals` array those makers share.
    pub(in crate::app::model_preview) decal_cache: Option<Arc<crate::app::model_preview::next::games::halo_ce::live_decals::CeDecalCache>>,
    /// Read objects whatever they start at rest (a test's).
    pub(in crate::app::model_preview) every_object: bool,
    /// Halo 3 and ODST: the level's water, which colliders that `collide
    /// with media` meet ([`LevelSurface::with_water`]).
    water: Option<Arc<crate::app::model_preview::next::games::halo3::water::WaterVolumes>>,
    /// Halo 2: the level's media planes ([`H2Media`]).
    h2_media: Option<Arc<H2Media>>,
    /// Halo 2: the level's winds ([`H2LevelWind`]).
    h2_wind: Option<Arc<H2LevelWind>>,
    /// The level's placed objects' collision (`object_collision`), for
    /// colliders that meet objects.
    object_colliders: Option<Arc<dyn super::object_collision::ObjectColliders>>,
    /// Reach and Halo 4: the level view's collision heap
    /// ([`Self::with_collision_heap`]).
    heap: Option<Arc<crate::app::model_preview::particles::collision_heap::CollisionHeap>>,
    /// The kit's root folder as the kit names it ([`Self::with_kit_root`]).
    kit_root: Option<std::path::PathBuf>,
    /// What did not load, and why.
    pub notes: Vec<String>,
}

impl<'a> EffectSceneryLoader<'a> {
    /// A loader reading `source` (a loose kit) of `game`, its objects
    /// [`SceneryObjects::of_game`].
    pub(in crate::app::model_preview) fn new(source: &'a TagSource, game: GameId) -> Self {
        Self { source, game, objects: SceneryObjects::of_game(game), names: None, loaded: HashMap::new(), projectiles: HashMap::new(), collision: None, decal_inputs: None, decal_cache: None, every_object: false, water: None, h2_media: None, h2_wind: None, object_colliders: None, heap: None, kit_root: None, notes: Vec::new() }
    }

    /// The level surface a set placed by `to_world` meets (as the loader's
    /// own sets'), scoring into the loader's heap as `key` where it has one;
    /// none where the game's colliders meet no level (REACH-FX-AUDIT: Halo
    /// 4's flag effects).
    pub(in crate::app::model_preview) fn surface_for(&mut self, level: &Level, to_world: [f32; 12], key: u64) -> Option<Arc<dyn crate::app::model_preview::particles::ParticleSurface>> {
        let collision = self.level_collision(level)?;
        let mut surface = LevelSurface::new(collision, level.active, to_world);
        if let Some(objects) = &self.object_colliders {
            surface = surface.with_object_collision(Arc::clone(objects));
        }
        if let Some(heap) = &self.heap {
            surface = surface.with_budget(Arc::clone(heap), key);
        }
        Some(Arc::new(surface))
    }

    /// The same loader, its sets' colliders scoring into `heap` (Reach,
    /// Halo 4, REACH-FX-AUDIT): its sets come back unrun, for the caller to
    /// run together ([`advance_sets_lockstep`](super::systems::advance_sets_lockstep)).
    pub(in crate::app::model_preview) fn with_collision_heap(mut self, heap: Arc<crate::app::model_preview::particles::collision_heap::CollisionHeap>) -> Self {
        self.heap = Some(heap);
        self
    }

    /// The same loader for a kit whose root folder is `kit_root` (`None`: the
    /// tags folder's parent), where Halo CE's Game Shaders find the kit's
    /// shader source.
    pub(in crate::app::model_preview) fn with_kit_root(mut self, kit_root: Option<std::path::PathBuf>) -> Self {
        self.kit_root = kit_root;
        self
    }

    /// The same loader, its Halo 2 particles blown by `wind` (H2-FX-AUDIT).
    pub(in crate::app::model_preview) fn with_h2_wind(mut self, wind: Arc<H2LevelWind>) -> Self {
        self.h2_wind = Some(wind);
        self
    }

    /// The same loader, its colliders meeting `objects` (the level's placed
    /// objects, `object_collision`).
    pub(in crate::app::model_preview) fn with_object_collision(mut self, objects: Arc<dyn super::object_collision::ObjectColliders>) -> Self {
        self.object_colliders = Some(objects);
        self
    }

    /// The same loader, its Halo 2 colliders meeting `media` (H2-FX-AUDIT).
    pub(in crate::app::model_preview) fn with_h2_media(mut self, media: Arc<H2Media>) -> Self {
        self.h2_media = Some(media);
        self
    }

    /// The same loader, its colliders meeting `water` (Halo 3, ODST).
    pub(in crate::app::model_preview) fn with_water(mut self, water: Arc<crate::app::model_preview::next::games::halo3::water::WaterVolumes>) -> Self {
        self.water = Some(water);
        self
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
        // Halo 2 the same way (H2-FX-AUDIT): `sub_7D2530` (MCC
        // halo2_mcc_tool) runs an attached effect while
        // `object_get_function_value` (0xA75D90) answers its A scale active,
        // through the type's exports (`sub_A68160`: device `power` 1 at
        // rest, `body_vitality` 1 with a body; `h2::function_exports`) and
        // the object's functions.
        let halo2 = self.game == GameId::Halo2;
        let functions = if self.objects == SceneryObjects::Attached && (rest_game.is_some() || halo2) {
            let model = crate::app::editor::object_reference(&tag, "model")
                .filter(|path| !path.is_empty())
                .and_then(|path| crate::app::export::load_referenced_tag_from_source(self.source, &path, "model", *b"hlmt").ok());
            let functions = match rest_game {
                Some(rest_game) => SceneryFunctions::read(rest_game, &tag, model.as_ref()),
                None => SceneryFunctions::read_halo2(&tag, model.as_ref()),
            };
            if !functions.may_start() {
                return Ok(LoadedScenery::default());
            }
            Some(functions)
        } else {
            if self.objects == SceneryObjects::Attached && !self.every_object && !starts_effects_at_rest(&tag, self.game) {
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
        let settings = crate::app::model_preview::load::PreviewLoadSettings { game_shaders: true, kit_root: self.kit_root.clone(), ..Default::default() };
        let data = crate::app::model_preview::load::load_model_preview(&tag, &entry, &names, Some(self.source), &settings)?;
        let features = &data.preview.ce;
        let ce = (!features.effects.is_empty() || !features.particle_systems.is_empty() || !features.contrails.is_empty()).then(|| Arc::clone(&data.preview));
        let mut systems = data.preview.particles.clone();
        let mut volumes = data.preview.gen3.light_volumes.clone();
        let mut beams: Vec<_> = data.preview.gen3.strips.iter().filter(|strip| strip.is_beam()).cloned().collect();
        let mut tracers: Vec<_> = data.preview.h4.tracers.iter().filter(|tracer| !tracer.trails()).cloned().collect();
        if let Some(functions) = &functions {
            tracers.retain(|tracer| functions.scales.iter().any(|scale| scale == tracer.scale_name()));
            // A volume or beam of an attachment that starts, as a system's.
            volumes.retain(|volume| functions.scales.iter().any(|scale| scale == volume.scale_name()));
            beams.retain(|beam| functions.scales.iter().any(|scale| scale == beam.scale_name()));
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
        // H3-RIPPLE: a ripple part of an attachment that starts, as a system's.
        let mut ripples = data.preview.gen3.ripples.clone();
        if let Some(functions) = &functions {
            ripples.retain(|ripple| functions.scales.iter().any(|scale| scale == ripple.scale_name()));
        }
        // H3-SCREENFX: a screen effect of an attachment that starts, as a system's.
        let mut screens = data.preview.gen3.screen_effects.clone();
        if let Some(functions) = &functions {
            screens.retain(|screen| functions.scales.iter().any(|scale| scale == screen.scale_name()));
        }
        // PROJ: the parts that fire projectiles, at the object's own markers.
        let mut projectiles = Vec::new();
        if matches!(self.game, GameId::Halo3 | GameId::Halo3Odst) {
            let reader = crate::app::model_preview::load::TagReader::new(self.source);
            // On the object's own markers with their nodes' binds, as its
            // other parts (`read_h3_object_features`).
            let nodes = &data.preview.nodes;
            let own = |marker: &crate::app::model_preview::data::RenderModelPreviewMarker| {
                crate::app::model_preview::common::marker::own_marker_frame_on(marker, nodes)
            };
            projectiles = blam_sim::effects::effects::projectiles::read_projectile_parts(&reader, &tag, 0, &data.preview.markers, own);
            if let Some(functions) = &functions {
                projectiles.retain(|part| functions.scales.iter().any(|scale| *scale == part.scale_by));
            }
        }
        let projectiles = projectiles.into_iter().map(Arc::new).collect();
        Ok(LoadedScenery { systems, volumes, beams, tracers, ce, ground: particle_ground(&data.preview), functions, ripples, screens, projectiles })
    }

    /// A projectile's [`ProjectileFeatures`], read once.
    fn projectile(&mut self, path: &str) -> Rc<ProjectileFeatures> {
        let key = path.to_ascii_lowercase();
        if let Some(known) = self.projectiles.get(&key) {
            return Rc::clone(known);
        }
        let read = match crate::app::export::load_referenced_tag_from_source(self.source, path, "projectile", *b"proj") {
            Ok(tag) => {
                let reader = crate::app::model_preview::load::TagReader::with_game_shaders(self.source, true);
                let own = crate::app::model_preview::common::marker::own_marker_frame;
                let unscaled = |name: &str| name.is_empty();
                let mut volumes = crate::app::model_preview::gen3::effects::light_volumes::read_h3_light_volumes(&reader, &tag, 0, &[], own);
                volumes.retain(|volume| unscaled(volume.scale_name()));
                let strips = crate::app::model_preview::gen3::effects::strips::read_h3_strips(&reader, &tag, 0, &[], own);
                let contrails = strips.into_iter().filter(|strip| !strip.is_beam() && unscaled(strip.scale_name())).map(Arc::new).collect();
                // A child system goes with the system before it that starts it.
                let mut kept = true;
                let mut systems = crate::app::model_preview::particles::read_particles(&reader, &tag, 0, &[], own);
                systems.retain(|system| {
                    if !system.is_child() {
                        kept = unscaled(system.scale_name());
                    }
                    kept
                });
                let systems = systems.into_iter().map(Arc::new).collect();
                let mut flares = Vec::new();
                let flare_group = u32::from_be_bytes(*b"lens");
                blam_sim::effects::effects::for_each_attached_part(&reader, &tag, |part| {
                    if part.group == flare_group && unscaled(&part.effect.scale_by) {
                        flares.push((part.path.clone(), Arc::clone(&part.times), part.event));
                    }
                });
                ProjectileFeatures { systems, volumes, contrails, flares }
            }
            Err(error) => {
                self.notes.push(format!("projectile {path}: {error}"));
                ProjectileFeatures::default()
            }
        };
        let read = Rc::new(read);
        self.projectiles.insert(key, Rc::clone(&read));
        read
    }

    /// Every created object of `level` this loader reads, with its
    /// placement, definition path and loaded definition.
    /// With `only`, just the created objects it names (`Level::objects` indices).
    fn placed<'l>(&mut self, level: &'l Level, time: f32, only: Option<&[u32]>) -> Vec<Placed<'l>> {
        let mut out = Vec::new();
        for (index, object) in level.objects.iter().enumerate() {
            if only.is_some_and(|only| !only.contains(&(index as u32))) {
                continue;
            }
            let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
            if !self.objects.takes(placement.kind) || !runs_at_rest(self.game, placement) {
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

    /// The level's structure for Halo 3's, ODST's and Halo 2's colliders
    /// (FX-AUDIT, H2-FX-AUDIT: `update_particles_collider`, Halo 2's
    /// `sub_53DF20`, cast against it), shared by every set
    /// and read once a load.
    fn level_collision(&mut self, level: &Level) -> Option<Arc<blam_sim::physics::collisions::LevelCollision>> {
        // Reach's colliders meet the level as its view's heap picks them
        // (REACH-FX-AUDIT, `with_budget`).
        if !matches!(self.game, GameId::Halo3 | GameId::Halo3Odst | GameId::Halo2 | GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp) {
            return None;
        }
        Some(Arc::clone(self.collision.get_or_insert_with(|| Arc::new(level.collision.clone()))))
    }

    /// A set for every read object of `level` whose definition has gen3 or
    /// Halo 2 particle systems, each run to `time` as seen from `eye` (the
    /// eye picks each system's level of detail; `None` sees each from
    /// [`STILL_EYE_OFFSET`](super::systems::STILL_EYE_OFFSET) off its place,
    /// whole for unset LODs). None for Halo CE ([`Self::ce_sets`]).
    pub fn sets(&mut self, level: &Level, time: f32, eye: Option<[f32; 3]>) -> Vec<ParticleSet> {
        self.sets_where(level, time, eye, None)
    }

    fn sets_where(&mut self, level: &Level, time: f32, eye: Option<[f32; 3]>, only: Option<&[u32]>) -> Vec<ParticleSet> {
        let game = self.game;
        let mut sets = Vec::new();
        for Placed { index, placement, path, loaded, values } in self.placed(level, time, only) {
            let to_world = placement_transform_of(game, placement);
            let turn = PlacementTurn::of(&to_world);
            // PROJ: each projectile part's own effect's systems, a set per
            // slot of its flights ([`SetFlight`]), on the object's space.
            let mut made = Vec::new();
            for part in &placed_by(&loaded.projectiles, &turn, ProjectilePartAt::placed_by) {
                let projectile = self.projectile(&part.path);
                if projectile.systems.is_empty() {
                    continue;
                }
                let slots = SetFlight::slots_for(part);
                for slot in 0..slots {
                    let name = format!("{path} (object {index}) projectile {} slot {slot}", part.path);
                    let set = ParticleSet::new(name, projectile.systems.clone(), to_world).with_flight(SetFlight::new(Arc::clone(part), slot, slots));
                    made.push((set, None));
                }
            }
            if !loaded.systems.is_empty() {
                let systems = placed_by(&loaded.systems, &turn, ParticleSystem::placed_by);
                let (space, systems) = particle_space(game, to_world, systems);
                let mut set = ParticleSet::new(format!("{path} (object {index})"), systems, space);
                set.ground = loaded.ground;
                made.insert(0, (set, values));
            }
            for (number, (mut set, values)) in made.into_iter().enumerate() {
                set.object = Some(index as u32);
                set.surface = self.set_surface(level, set.transform, index);
                set.load = index as u64 ^ ((number as u64) << 32);
                if let Some(values) = values {
                    // The object's own systems are owner 0.
                    set.values.insert(0, values);
                }
                match (eye, &self.heap) {
                    // Run together by the caller.
                    (_, Some(_)) => {}
                    (Some(eye), None) => set.advance_to(time, eye),
                    (None, None) => set.advance_still(time),
                }
                sets.push(set);
            }
        }
        sets
    }

    /// The level surface a set of object `index` placed by `to_world` meets
    /// (FX-AUDIT): the structure, Halo 2's media and winds, the placed
    /// objects, Halo 3's water and Reach's and Halo 4's heap, as each game's
    /// colliders meet them; none where the game's meet no level.
    fn set_surface(&mut self, level: &Level, to_world: [f32; 12], index: usize) -> Option<Arc<dyn crate::app::model_preview::particles::ParticleSurface>> {
        let collision = self.level_collision(level)?;
        let mut surface = if self.game == GameId::Halo2 {
            let mut surface = LevelSurface::halo2(collision, level.active, to_world);
            if let Some(media) = &self.h2_media {
                surface = surface.with_h2_media(Arc::clone(media));
            }
            if let Some(wind) = &self.h2_wind {
                surface = surface.with_h2_wind(Arc::clone(wind));
            }
            if let Some(objects) = &self.object_colliders {
                surface = surface.with_object_collision(Arc::clone(objects));
            }
            surface
        } else {
            let mut surface = LevelSurface::new(collision, level.active, to_world);
            // Reach's and Halo 4's colliders meet placed objects too
            // (REACH-FX-AUDIT).
            if let Some(objects) = &self.object_colliders {
                surface = surface.with_object_collision(Arc::clone(objects));
            }
            surface
        };
        if let Some(water) = &self.water {
            surface = surface.with_water(Arc::clone(water));
        }
        if let Some(heap) = &self.heap {
            surface = surface.with_budget(Arc::clone(heap), index as u64);
        }
        Some(Arc::new(surface))
    }

    /// The light volumes and beams of every read object of `level` that
    /// starts any (Halo 3, ODST: `next::games::halo3::level_volumes`), at
    /// `time`, each with its `Level::objects` index: function values for the
    /// object's own (owner 0).
    pub fn effect_parts(&mut self, level: &Level, time: f32) -> Vec<(usize, crate::app::model_preview::next::games::halo3::level_volumes::LevelPart)> {
        use crate::app::model_preview::next::games::halo3::level_volumes::{LevelBeam, LevelContrail, LevelFlights, LevelPart, LevelVolume};
        let game = self.game;
        let mut out = Vec::new();
        for Placed { index, placement, loaded, values, .. } in self.placed(level, time, None) {
            let to_world = placement_transform_of(game, placement);
            let values = values.map(Arc::new);
            let own = |object: u8| values.clone().filter(|_| object == 0);
            let turn = PlacementTurn::of(&to_world);
            for at in &loaded.volumes {
                let at = at.placed_by(&turn).unwrap_or_else(|| at.clone());
                let values = own(at.object);
                out.push((index, LevelPart::Volume(LevelVolume { at, to_world, values, time, flights: None })));
            }
            for strip in &placed_by(&loaded.beams, &turn, Gen3StripAt::placed_by) {
                out.push((index, LevelPart::Beam(LevelBeam { strip: Arc::clone(strip), to_world, values: own(strip.object), time, lighting: [[0.0; 4]; 10] })));
            }
            // PROJ: each projectile part's own effect's volumes and
            // contrails, drawn on its flights.
            for part in &placed_by(&loaded.projectiles, &turn, ProjectilePartAt::placed_by) {
                let projectile = self.projectile(&part.path);
                let flights = Arc::new(LevelFlights { part: Arc::clone(part), to_world });
                for at in &projectile.volumes {
                    out.push((index, LevelPart::Volume(LevelVolume { at: at.clone(), to_world, values: None, time, flights: Some(Arc::clone(&flights)) })));
                }
                for strip in &projectile.contrails {
                    let flights = Arc::clone(&flights);
                    out.push((index, LevelPart::Contrail(LevelContrail { strip: Arc::clone(strip), flights, lighting: [[0.0; 4]; 10], time })));
                }
            }
        }
        out
    }

    /// The lens flares of every read object's projectiles' own effects
    /// (PROJ): each projectile part's flare parts, riding its flights.
    pub fn projectile_flares(&mut self, level: &Level, time: f32) -> Vec<crate::app::model_preview::next::games::halo3::flares::ProjectileFlare> {
        use crate::app::model_preview::next::games::halo3::flares::ProjectileFlare;
        use crate::app::model_preview::next::games::halo3::level_volumes::LevelFlights;
        let game = self.game;
        let mut out = Vec::new();
        for Placed { index, placement, loaded, .. } in self.placed(level, time, None) {
            let to_world = placement_transform_of(game, placement);
            let parts = placed_by(&loaded.projectiles, &PlacementTurn::of(&to_world), ProjectilePartAt::placed_by);
            for (number, part) in parts.iter().enumerate() {
                let projectile = self.projectile(&part.path);
                let flights = Arc::new(LevelFlights { part: Arc::clone(part), to_world });
                for (flare, times, event) in &projectile.flares {
                    out.push(ProjectileFlare { object: index as u32, part: number as u32, flare: flare.clone(), flights: Arc::clone(&flights), times: Arc::clone(times), event: *event });
                }
            }
        }
        out
    }

    /// Halo 4: the point-to-point tracers of every read object of `level`
    /// that starts any (RH-FX, `next::games::halo4::level_strips`), at
    /// `time`, each with its `Level::objects` index, its placement and the
    /// object's own function values.
    #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
    pub fn effect_tracers(&mut self, level: &Level, time: f32) -> Vec<(usize, crate::app::model_preview::h4::tracers::H4TracerAt, [f32; 12], Option<Arc<crate::app::model_preview::functions::FunctionValues>>)> {
        let game = self.game;
        let mut out = Vec::new();
        for Placed { index, placement, loaded, values, .. } in self.placed(level, time, None) {
            let to_world = placement_transform_of(game, placement);
            let values = values.map(Arc::new);
            let turn = PlacementTurn::of(&to_world);
            for tracer in &loaded.tracers {
                let placed = tracer.placed_by(&turn).unwrap_or_else(|| tracer.clone());
                out.push((index, placed, to_world, values.clone().filter(|_| tracer.object == 0)));
            }
        }
        out
    }

    /// The water ripple parts (`rwrd`) of every read object of `level` that
    /// starts any (Halo 3, ODST: `next::games::halo3::ripples`), at `time`,
    /// each with its `Level::objects` index and its origin in the world.
    pub fn ripple_parts(&mut self, level: &Level, time: f32) -> Vec<(usize, crate::app::model_preview::gen3::effects::ripples::Gen3RippleAt, [f32; 3])> {
        let game = self.game;
        let mut out = Vec::new();
        for Placed { index, placement, loaded, .. } in self.placed(level, time, None) {
            let to_world = placement_transform_of(game, placement);
            let turn = PlacementTurn::of(&to_world);
            for ripple in &loaded.ripples {
                let ripple = ripple.placed_by(&turn).unwrap_or_else(|| ripple.clone());
                let origin = transform_point(&to_world, ripple.origin());
                out.push((index, ripple, origin));
            }
        }
        out
    }

    /// The area screen effects of every read object of `level` that starts
    /// any (Halo 3, ODST: `next::games::halo3::level_screen`, H3-SCREENFX),
    /// at `time`, each placement's in the world with its function values
    /// (owner 0).
    pub fn screen_effects(&mut self, level: &Level, time: f32) -> Vec<crate::app::model_preview::next::games::halo3::level_screen::LevelScreenPlacement> {
        use crate::app::model_preview::next::games::halo3::level_screen::LevelScreenPlacement;
        let game = self.game;
        let mut out = Vec::new();
        for Placed { placement, loaded, values, .. } in self.placed(level, time, None) {
            if loaded.screens.is_empty() {
                continue;
            }
            out.push(LevelScreenPlacement::new(&loaded.screens, &placement_transform_of(game, placement), values.map(Arc::new)));
        }
        out
    }

    /// Halo CE: a set for every read object of `level` whose definition
    /// brings effects or particle systems, each run to `time`. With
    /// `assembly` (the level's), the particles and systems its effects make
    /// are lit by the structure under them ([`ce_particle_light`]); without,
    /// grey, as in an object preview.
    pub fn ce_sets(&mut self, level: &Level, time: f32, assembly: Option<&Arc<Halo1LevelAssembly>>) -> Vec<CeScenerySet> {
        let game = self.game;
        let collision = assembly.map(|_| Arc::clone(self.collision.get_or_insert_with(|| Arc::new(level.collision.clone()))));
        let mut sets = Vec::new();
        let mut landed = Vec::new();
        for Placed { index, placement, path, loaded, .. } in self.placed(level, time, None) {
            let Some(preview) = &loaded.ce else { continue };
            let transform = placement_transform_of(game, placement);
            let mut set = CeScenerySet::new(format!("{path} (object {index})"), Arc::clone(preview), transform, loaded.ground, index as u64);
            set.object = Some(index as u32);
            if let (Some(assembly), Some(collision), Some(created)) = (assembly, &collision, level.objects.get(index)) {
                set.light = Some(ce_particle_light(Arc::clone(assembly), Arc::clone(collision), created.bsps, transform));
                set.surface = Some(Arc::new(LevelSurface::halo1(Arc::clone(collision), level.active, transform)));
                set.water = Some(ce_water(Arc::clone(assembly), Arc::clone(collision), level.active, transform));
                landed.push(sets.len());
            }
            sets.push(set);
        }
        // Every decal definition the landed sets' effects can make, read
        // once, so each set's effects make their decals inline as they run.
        if let Some(collision) = &collision
            && !landed.is_empty()
        {
            let inputs = Arc::new(self.ce_decal_inputs(landed.iter().map(|&at| &sets[at])));
            let permanent = assembly.map_or(&[][..], |assembly| assembly.decals.meshes.as_slice());
            let cache = Arc::new(crate::app::model_preview::next::games::halo_ce::live_decals::CeDecalCache::game(permanent));
            for &at in &landed {
                let set = &mut sets[at];
                let water = set.water.clone().expect("a landed set has its water");
                set.decal_maker = Some(ce_decal_maker(Arc::clone(collision), level.active, Arc::clone(&inputs), water, set.transform, Arc::clone(&cache)));
            }
            self.decal_inputs = Some(inputs);
            self.decal_cache = Some(cache);
        }
        for &at in &landed {
            sets[at].lit_and_landed();
        }
        for set in &mut sets {
            set.advance_to(time);
        }
        sets
    }

    /// The decal definitions `sets`' effects' `decal` parts name, and the
    /// chains they lead (`halo1_decal_inputs_add`).
    fn ce_decal_inputs<'s>(&self, sets: impl Iterator<Item = &'s CeScenerySet>) -> blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalInputs {
        use blam_sim::structures::structure_runtime_decals_halo1::{Halo1DecalInputs, halo1_decal_inputs_add};
        let mut paths: Vec<String> = Vec::new();
        for set in sets {
            for def in set.defs.values() {
                for path in def.decal_definitions() {
                    if !path.is_empty() && !paths.iter().any(|p| p.eq_ignore_ascii_case(path)) {
                        paths.push(path.to_owned());
                    }
                }
            }
        }
        let mut inputs = Halo1DecalInputs::default();
        if let crate::core::source::TagSource::LooseFolder { root, definitions_root, .. } = self.source {
            let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(root, self.game, definitions_root);
            halo1_decal_inputs_add(&mut provider, &mut inputs, paths.into_iter().map(|path| blam_sim::tag_files::TagRef { group: "decal".to_owned(), path }));
        }
        inputs
    }
}

/// What makes a set's effects' decals on `collision` (CE-FX-AUDIT;
/// `decal_new` with `a5` 0, MCC tag_test `0x5209D0`): the request carried
/// to the world by `transform`, cast along its vector over the structure of
/// the BSP its start is in; `collision_test_vector` with `0x100061` also
/// tests media, so a cast from out of the water that meets the water before
/// the structure (the point just short of the hit under water, by `water`)
/// makes nothing, drawing nothing; else `decal_new_from_collision`
/// (blam-sim `halo1_decal_new_from_effect`) from the effects' random seed.
pub(in crate::app::model_preview) fn ce_decal_maker(
    collision: Arc<blam_sim::physics::collisions::LevelCollision>,
    active: blam_sim::scenario::scenario_constants::BspMask,
    inputs: Arc<blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalInputs>,
    water: crate::app::model_preview::ce::effects::CeWater,
    transform: [f32; 12],
    cache: Arc<crate::app::model_preview::next::games::halo_ce::live_decals::CeDecalCache>,
) -> crate::app::model_preview::ce::effects::CeDecalMaker {
    use blam_sim::physics::collision_bsp::CollisionTestFlags;
    use blam_sim::structures::structure_runtime_decals_halo1::halo1_decal_new_from_effect;
    crate::app::model_preview::ce::effects::CeDecalMaker(Arc::new(move |request, seed| {
        let start = transform_point(&transform, request.start);
        let vector = transform_vector(&transform, request.vector);
        let at = RealPoint3d { x: start[0], y: start[1], z: start[2] };
        let Some(bsp) = collision.leaf_at(active, at).and_then(|(bsp, _)| collision.bsp(bsp)) else { return Vec::new() };
        let along = blam_tags::math::RealVector3d { i: vector[0], j: vector[1], k: vector[2] };
        if let Some(hit) = bsp.structure.test_vector(at, along, 1.0, CollisionTestFlags::front_facing()) {
            let short = (hit.t - 1.0e-3).max(0.0);
            let before: [f32; 3] = std::array::from_fn(|k| request.start[k] + request.vector[k] * short);
            if !(water.underwater)(request.start) && (water.underwater)(before) {
                return Vec::new();
            }
        }
        let reference = blam_sim::tag_files::TagRef { group: "decal".to_owned(), path: request.definition.clone() };
        let mut cache: &crate::app::model_preview::next::games::halo_ce::live_decals::CeDecalCache = &cache;
        halo1_decal_new_from_effect(bsp, &inputs, &reference, start, vector, request.radius_modifier, seed, &mut cache).unwrap_or_default()
    }))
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

/// The most corners one Halo CE part can draw: six a sprite for every
/// particle the game's two arrays hold (`particles`, 1024, and `particle
/// system particles`, 512, shared by the whole level), whatever moment the
/// layer was sized at.
const CE_PART_CORNERS: u32 = ((crate::app::model_preview::ce::effects::MOST_PARTICLES + crate::app::model_preview::ce::particle_systems::MOST_SYSTEM_PARTICLES) * 6) as u32;

/// The later moments (seconds past the still) a layer probes its sets at,
/// beside the still itself, to find every part they draw and its reach.
const PROBE_MOMENTS: [f32; 3] = [1.0, 3.0, 6.0];

/// What a sphere behind the eye covers on screen, for
/// `render_frustum_sphere_diameter_in_pixels`: drawn, at its own size.
const BEHIND_EYE: f32 = 1.0e6;

/// A build_sprite strip's corners (left bottom, right bottom, right top,
/// left top: `sprite_vertices`' 00, 01, 11, 10) as two triangles, each
/// wound as the strip winds it.
const STRIP_TRIANGLES: [usize; 6] = [0, 1, 2, 2, 1, 3];

/// Each strip corner's unit square place (the zsprite stream).
const STRIP_UNITS: [[f32; 2]; 4] = [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]];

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
pub(in crate::app::model_preview) fn local_frame(to_world: &[f32; 12], world: &ViewFrame) -> ViewFrame {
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

/// A level's structure and instanced geometry as a set's colliders meet it
/// (FX-AUDIT): `update_particles_collider` (halo3.dll 0x180270AF8) casts
/// each particle's step with `collision_test_vector` under the flags it
/// builds from `collide with structure` (`0x4809`: structure, instanced
/// geometry, front-facing surfaces, ignoring invisible ones), in the world;
/// the set's systems run in its placement's space, so the step is carried
/// out and the hit back.
#[derive(Debug)]
pub(in crate::app::model_preview) struct LevelSurface {
    collision: Arc<blam_sim::physics::collisions::LevelCollision>,
    active: blam_sim::scenario::scenario_constants::BspMask,
    to_world: [f32; 12],
    from_world: [f32; 12],
    /// The cast's surface flags: [`Self::flags`] for Halo 3, front faces
    /// only for Halo CE ([`Self::halo1`]).
    flags: blam_sim::physics::collision_bsp::CollisionTestFlags,
    /// Halo 3's water, for colliders that `collide with media`.
    water: Option<Arc<crate::app::model_preview::next::games::halo3::water::WaterVolumes>>,
    /// Halo 2's media planes, for colliders that `collide with media`.
    h2_media: Option<Arc<H2Media>>,
    /// Halo 2's winds and each cluster's weather palette entry.
    h2_wind: Option<Arc<H2LevelWind>>,
    /// The level's placed objects (`object_collision`), for colliders that
    /// meet objects.
    objects: Option<Arc<dyn super::object_collision::ObjectColliders>>,
    /// Reach's and Halo 4's collision heap of the level view, and this
    /// set's key in it (REACH-FX-AUDIT, `particles::collision_heap`).
    budget: Option<(Arc<crate::app::model_preview::particles::collision_heap::CollisionHeap>, u64)>,
    /// Halo 4: the Havok ray layer of a particle step
    /// ([`blam_sim::physics::havok_environment_halo4::LAYER_PARTICLE`]),
    /// so the cast meets the instances' Havok shapes through the level's
    /// group filter; the other games' levels have no filter and are cast
    /// as before.
    havok_layer: Option<u8>,
}

impl LevelSurface {
    /// The same surface scoring its budgeted colliders into `heap`, as set
    /// `field` (Reach, Halo 4).
    pub(in crate::app::model_preview) fn with_budget(self, heap: Arc<crate::app::model_preview::particles::collision_heap::CollisionHeap>, field: u64) -> Self {
        Self { budget: Some((heap, field)), ..self }
    }

    pub(in crate::app::model_preview) fn new(collision: Arc<blam_sim::physics::collisions::LevelCollision>, active: blam_sim::scenario::scenario_constants::BspMask, to_world: [f32; 12]) -> Self {
        let havok_layer = collision.havok_filter.is_some().then_some(blam_sim::physics::havok_environment_halo4::LAYER_PARTICLE);
        Self { collision, active, to_world, from_world: super::systems::affine_inverse(&to_world), flags: Self::flags(), water: None, h2_media: None, h2_wind: None, objects: None, budget: None, havok_layer }
    }

    /// The same surface with the level's water (Halo 3, ODST), which
    /// `first_hit_with` tests for media.
    pub(in crate::app::model_preview) fn with_water(self, water: Arc<crate::app::model_preview::next::games::halo3::water::WaterVolumes>) -> Self {
        Self { water: Some(water), ..self }
    }

    /// Halo CE's `point_physics_update` (MCC tag_test `0x826150`): with
    /// `structure collisions`, `collision_test_vector` takes `0x21`, front
    /// facing surfaces (bit 0) and structure (bit 5) in the HCEX
    /// `_collision_test_*` bits; invisible surfaces are not skipped (bit 3
    /// clear). Water (`water collisions`, media bit 6) is not tested here.
    pub(in crate::app::model_preview) fn halo1(collision: Arc<blam_sim::physics::collisions::LevelCollision>, active: blam_sim::scenario::scenario_constants::BspMask, to_world: [f32; 12]) -> Self {
        use blam_sim::physics::collision_bsp::CollisionTestFlags;
        Self { flags: CollisionTestFlags::new(CollisionTestFlags::FRONT_FACING), ..Self::new(collision, active, to_world) }
    }

    /// The same surface with Halo 2's winds, which `wind` reads.
    pub(in crate::app::model_preview) fn with_h2_wind(self, wind: Arc<H2LevelWind>) -> Self {
        Self { h2_wind: Some(wind), ..self }
    }

    /// The same surface with the level's placed objects, which
    /// `first_hit_meeting` tests for the kinds a collider asks for.
    pub(in crate::app::model_preview) fn with_object_collision(self, objects: Arc<dyn super::object_collision::ObjectColliders>) -> Self {
        Self { objects: Some(objects), ..self }
    }

    /// The same surface with Halo 2's media planes, which `first_hit_with`
    /// tests for media.
    pub(in crate::app::model_preview) fn with_h2_media(self, media: Arc<H2Media>) -> Self {
        Self { h2_media: Some(media), ..self }
    }

    /// Halo 2's particle collider (`sub_53DF20`, halo2_tag_test; H2-FX-AUDIT):
    /// `collision_test_vector` (0x503440) with `0x800000` and the structure
    /// bits, whose surface part `sub_4FEF60` turns into the BSP walk's front
    /// faces alone (bit 23 → 1; back faces, ignore two-sided and ignore
    /// invisible are bits 24 to 26, unset): invisible surfaces are met.
    pub(in crate::app::model_preview) fn halo2(collision: Arc<blam_sim::physics::collisions::LevelCollision>, active: blam_sim::scenario::scenario_constants::BspMask, to_world: [f32; 12]) -> Self {
        Self::halo1(collision, active, to_world)
    }

    /// `0x4809` (`collision_test_flags_build`'s first word) in the BSP
    /// walk's terms: front faces, invisible surfaces skipped. Structure and
    /// instanced geometry are what `LevelCollision::test_vector` tests.
    pub(in crate::app::model_preview) fn flags() -> blam_sim::physics::collision_bsp::CollisionTestFlags {
        use blam_sim::physics::collision_bsp::CollisionTestFlags;
        CollisionTestFlags::new(CollisionTestFlags::FRONT_FACING | CollisionTestFlags::IGNORE_INVISIBLE)
    }
}

impl crate::app::model_preview::particles::ParticleSurface for LevelSurface {
    /// The heap's camera carried into the field (REACH-FX-AUDIT).
    fn collision_budget(&self) -> Option<crate::app::model_preview::particles::CollisionBudget<'_>> {
        let (heap, field) = self.budget.as_ref()?;
        let world = heap.camera()?;
        let camera = crate::app::model_preview::particles::collision_heap::HeapCamera {
            position: transform_point(&self.from_world, world.position),
            forward: normalize(transform_vector(&self.from_world, world.forward)),
            ..world
        };
        Some(crate::app::model_preview::particles::CollisionBudget { heap, camera, field: *field })
    }

    /// The structure and media hit ([`Self::first_hit_with`]) and the
    /// nearest placed object of `objects`, whichever comes first along the
    /// step (`collision_test_vector` keeps the smallest fraction).
    fn first_hit_meeting(&self, from: [f32; 3], step: [f32; 3], structure: bool, media: bool, objects: u32) -> Option<(crate::app::model_preview::particles::SurfaceHit, bool)> {
        let level = if structure || media { self.first_hit_with(from, step, structure, media) } else { None };
        let kinds = super::object_collision::ObjectKinds(objects);
        let Some(placed) = self.objects.as_ref().filter(|_| !kinds.is_empty()) else { return level };
        let start = transform_point(&self.to_world, from);
        let along = transform_vector(&self.to_world, step);
        let Some(hit) = placed.test_vector(start, along, kinds) else { return level };
        let object = crate::app::model_preview::particles::SurfaceHit {
            point: transform_point(&self.from_world, hit.point),
            normal: normalize(transform_vector(&self.from_world, hit.normal)),
            world_up: hit.normal[2],
        };
        let fraction = |point: [f32; 3]| {
            let d: [f32; 3] = std::array::from_fn(|k| point[k] - from[k]);
            crate::app::model_preview::common::math::dot(d, d)
        };
        match level {
            Some((l, water)) if fraction(l.point) <= fraction(object.point) => Some((l, water)),
            _ => Some((object, false)),
        }
    }

    /// Halo 2: the wind of the point's cluster's weather palette entry
    /// (`wind_get_velocity` through cluster `+130`), carried into the field.
    fn wind(&self, at: [f32; 3], time: f32) -> [f32; 3] {
        let Some(wind) = &self.h2_wind else { return [0.0; 3] };
        let world = transform_point(&self.to_world, at);
        let Some(c) = self.collision.cluster_at(self.active, RealPoint3d { x: world[0], y: world[1], z: world[2] }) else { return [0.0; 3] };
        let Some(&palette) = wind.clusters.get(&(c.bsp, c.cluster)) else { return [0.0; 3] };
        transform_vector(&self.from_world, wind.wind.at(palette, world, time))
    }

    /// The structure first, then (where it meets none, and the collider
    /// collides with media) the water (`water_physics_test_vector`), all in
    /// the world: the hit and normal carried back.
    fn first_hit_with(&self, from: [f32; 3], step: [f32; 3], structure: bool, media: bool) -> Option<(crate::app::model_preview::particles::SurfaceHit, bool)> {
        // Halo 2: the structure and the media planes are one cast, the
        // nearest hit kept (`collision_test_vector` 0x503440 replaces the
        // result when a plane's fraction is smaller).
        if let Some(h2) = self.h2_media.as_ref().filter(|_| media) {
            let start = transform_point(&self.to_world, from);
            let along = transform_vector(&self.to_world, step);
            let solid = if structure { self.first_hit(from, step) } else { None };
            let water = h2.test_vector(&self.collision, self.active, start, along);
            let fraction = |point: [f32; 3]| {
                let d: [f32; 3] = std::array::from_fn(|k| point[k] - from[k]);
                crate::app::model_preview::common::math::dot(d, d)
            };
            let water = water.map(|(point, normal)| crate::app::model_preview::particles::SurfaceHit {
                point: transform_point(&self.from_world, point),
                normal: normalize(transform_vector(&self.from_world, normal)),
                world_up: normal[2],
            });
            return match (solid, water) {
                (Some(s), Some(w)) => Some(if fraction(w.point) < fraction(s.point) { (w, true) } else { (s, false) }),
                (Some(s), None) => Some((s, false)),
                (None, Some(w)) => Some((w, true)),
                (None, None) => None,
            };
        }
        if structure && let Some(hit) = self.first_hit(from, step) {
            return Some((hit, false));
        }
        let water = self.water.as_ref().filter(|_| media)?;
        let hit = water.test_vector(transform_point(&self.to_world, from), transform_vector(&self.to_world, step))?;
        Some((
            crate::app::model_preview::particles::SurfaceHit {
                point: transform_point(&self.from_world, hit.point),
                normal: normalize(transform_vector(&self.from_world, hit.normal)),
                world_up: hit.normal[2],
            },
            true,
        ))
    }

    fn first_hit(&self, from: [f32; 3], step: [f32; 3]) -> Option<crate::app::model_preview::particles::SurfaceHit> {
        self.first_hit_layer(from, step, self.havok_layer)
    }

    /// H4-FX-2: a ray of its own layer (Halo 4's swarm avoidance, 27).
    fn first_hit_on_layer(&self, from: [f32; 3], step: [f32; 3], layer: u8) -> Option<crate::app::model_preview::particles::SurfaceHit> {
        self.first_hit_layer(from, step, Some(layer))
    }
}

impl LevelSurface {
    /// The cast of [`crate::app::model_preview::particles::ParticleSurface::first_hit`]
    /// on Havok layer `layer` (none: the structure and instances).
    fn first_hit_layer(&self, from: [f32; 3], step: [f32; 3], layer: Option<u8>) -> Option<crate::app::model_preview::particles::SurfaceHit> {
        use blam_tags::math::RealVector3d;
        let start = transform_point(&self.to_world, from);
        let along = transform_vector(&self.to_world, step);
        let hit = self.collision.test_vector_layer(
            self.active,
            RealPoint3d { x: start[0], y: start[1], z: start[2] },
            RealVector3d { i: along[0], j: along[1], k: along[2] },
            self.flags,
            layer,
        )?;
        let normal = [hit.normal.i, hit.normal.j, hit.normal.k];
        Some(crate::app::model_preview::particles::SurfaceHit {
            point: transform_point(&self.from_world, [hit.point.x, hit.point.y, hit.point.z]),
            normal: normalize(transform_vector(&self.from_world, normal)),
            world_up: normal[2],
        })
    }
}

/// The fog region `point` is in, from its cluster `cluster`
/// (`scenario_fog_region_index_from_location`, MCC tag_test `0x870B20`):
/// the cluster's region, or for a cluster cut by a fog plane the plane's
/// region where the point is behind the plane (`n·p − d`, plus the
/// region's fog's `distance to water plane` when that fog is water, below
/// 0), else none.
pub(in crate::app::model_preview) fn ce_fog_region(assembly: &Halo1LevelAssembly, cluster: ClusterReference, point: [f32; 3]) -> Option<(&Halo1BspAssembly, u16)> {
    use blam_sim::scenario::scenario_level_assembly_halo1::Halo1ClusterFog;
    let bsp = assembly.bsp(cluster.bsp)?;
    match bsp.clusters.get(usize::from(cluster.cluster))?.fog {
        Halo1ClusterFog::None => None,
        Halo1ClusterFog::Region(region) => Some((bsp, region)),
        Halo1ClusterFog::Plane(index) => {
            let plane = bsp.fog_planes.get(usize::from(index))?;
            let region = plane.front_region?;
            let offset = ce_region_fog(assembly, bsp, region).filter(|fog| fog.is_water).map_or(0.0, |fog| fog.distance_to_water_plane);
            let [a, b, c, d] = plane.plane;
            (a * point[0] + b * point[1] + c * point[2] - d + offset < 0.0).then_some((bsp, region))
        }
    }
}

/// A BSP's fog region's fog, through its fog palette entry.
fn ce_region_fog<'a>(assembly: &'a Halo1LevelAssembly, bsp: &Halo1BspAssembly, region: u16) -> Option<&'a blam_sim::render::render_fog_halo1::FogDefinition> {
    let palette = bsp.fog_regions.get(usize::from(region))?.fog_palette?;
    assembly.fogs.get(bsp.fog_palette.get(usize::from(palette)).copied().flatten()?)
}

/// `scenario_location_underwater` (MCC tag_test `0x8719D0`): the point's
/// fog region's fog is water.
pub(in crate::app::model_preview) fn ce_underwater(assembly: &Halo1LevelAssembly, cluster: ClusterReference, point: [f32; 3]) -> bool {
    ce_fog_region(assembly, cluster, point).and_then(|(bsp, region)| ce_region_fog(assembly, bsp, region)).is_some_and(|fog| fog.is_water)
}

/// `scenario_get_current`'s water answer (MCC tag_test `0x873A70`), which
/// `point_physics_update` reports as being in water: the point's fog
/// region names a fog palette entry and a weather palette entry, and its
/// fog is water.
pub(in crate::app::model_preview) fn ce_in_current(assembly: &Halo1LevelAssembly, cluster: ClusterReference, point: [f32; 3]) -> bool {
    let Some((bsp, region)) = ce_fog_region(assembly, cluster, point) else { return false };
    let has_weather = bsp.fog_regions.get(usize::from(region)).is_some_and(|r| r.weather_palette.is_some());
    has_weather && ce_region_fog(assembly, bsp, region).is_some_and(|fog| fog.is_water)
}

/// A set's water: points of its space carried by `to_world`. `underwater`
/// takes the point's cluster (an effect a particle spawned is located where
/// it was made); `located` the cluster of the set's object (the location an
/// effect the object holds asks with, `scenario_location_underwater`'s
/// first argument); `current` the point's cluster, else, for a point in no
/// cluster (in the solid, where the particle's tracked location keeps the
/// last cluster it was in, `scenario_location_from_point_tracked`), the
/// object's, the cluster it started from.
pub(in crate::app::model_preview) fn ce_water(
    assembly: Arc<Halo1LevelAssembly>,
    collision: Arc<blam_sim::physics::collisions::LevelCollision>,
    active: blam_sim::scenario::scenario_constants::BspMask,
    to_world: [f32; 12],
) -> crate::app::model_preview::ce::effects::CeWater {
    let origin = RealPoint3d { x: to_world[9], y: to_world[10], z: to_world[11] };
    let object = collision.cluster_at(active, origin);
    let at = move |point: [f32; 3], test: fn(&Halo1LevelAssembly, ClusterReference, [f32; 3]) -> bool, assembly: &Halo1LevelAssembly, collision: &blam_sim::physics::collisions::LevelCollision, fallback: Option<ClusterReference>| {
        let world = transform_point(&to_world, point);
        collision.cluster_at(active, RealPoint3d { x: world[0], y: world[1], z: world[2] }).or(fallback).is_some_and(|cluster| test(assembly, cluster, world))
    };
    let (a, c) = (Arc::clone(&assembly), Arc::clone(&collision));
    let underwater = Arc::new(move |point| at(point, ce_underwater, &a, &c, None));
    let a = Arc::clone(&assembly);
    let located = Arc::new(move |point: [f32; 3]| object.is_some_and(|cluster| ce_underwater(&a, cluster, transform_point(&to_world, point))));
    let current = Arc::new(move |point| at(point, ce_in_current, &assembly, &collision, object));
    crate::app::model_preview::ce::effects::CeWater { underwater, located, current }
}

/// The lights `sets`' effects can make (`light` parts, CE-FX-AUDIT;
/// `light_new_unattached` from `sub_7F9B00`), on the level clock: one level
/// dynamic light at each place a light part can make one
/// ([`CeParticleField::light_places`]: the effect's location instances, which
/// stand still on an object at rest), its `light` tag read as an attached
/// one is (blam-sim `halo1_light_definition_read`) and made `dynamic` (an
/// effect's light always is: the GL preview's `read_effect_light`). Each is
/// live ([`CeLiveLight`]): [`CeSceneryFeed::advance_to`] gives it the value
/// the light at its place has (`CeEffectLightDef::at`: its age's), or none
/// while none is there. The level's light receivers are gathered once at
/// load, which is why every place is: lights the effects their particles
/// spawn make, where the particles land, are not among them.
pub(in crate::app::model_preview) fn ce_effect_lights(
    sets: &[CeScenerySet],
    reader: &crate::app::model_preview::load::TagReader,
    looks: &mut crate::app::model_preview::next::games::halo_ce::dynamic_lights::CeLightLooks,
) -> CeEffectLights {
    use blam_sim::scenario::scenario_level_assembly_halo1::halo1_light_definition_read;
    use crate::app::model_preview::ce::effects::CeParticleField;
    use crate::app::model_preview::common::view::posed_on;
    use crate::app::model_preview::next::games::halo_ce::dynamic_lights::{CeDynamicLight, CeLiveLight};
    let mut definitions: HashMap<String, Option<blam_sim::scenario::scenario_level_assembly_halo1::Halo1LightDefinition>> = HashMap::new();
    let mut out = CeEffectLights::default();
    for (at, set) in sets.iter().enumerate() {
        let places = CeParticleField::light_places(&set.preview.ce.effects);
        if places.is_empty() {
            continue;
        }
        // How many lights each place holds at once: a copy run on, step by
        // step (an effect that loops makes its next light before the last
        // has gone).
        let mut most = vec![1usize; places.len()];
        let mut copy = set.fresh();
        let mut time = set.time();
        for _ in 0..(LIGHT_PROBE_SECONDS / LIGHT_PROBE_STEP) as usize {
            time += LIGHT_PROBE_STEP;
            copy.advance_to(time);
            for (k, place) in places.iter().enumerate() {
                most[k] = most[k].max(copy.effects.light_values_at(&copy.preview.ce.effects, place).len());
            }
        }
        for (place, most) in places.into_iter().zip(most) {
            for rank in 0..most {
            let Some(path) = set.defs.get(&place.effect).and_then(|def| def.lights.get(place.light)).map(|light| light.path.clone()) else { continue };
            let definition = definitions
                .entry(path.to_ascii_lowercase())
                .or_insert_with(|| {
                    let tag = reader.load(&path, "light", *b"ligh").ok()?;
                    let reference = blam_sim::tag_files::TagRef { group: "light".to_owned(), path: path.clone() };
                    let mut definition = halo1_light_definition_read(reference, &tag.root());
                    definition.dynamic = true;
                    Some(definition)
                })
                .clone();
            let Some(definition) = definition else { continue };
            let (position, forward) = posed_on(place.node, place.position, place.forward, None);
            let forward = normalize(transform_vector(&set.transform, forward));
            let up = normalize(transform_vector(&set.transform, crate::app::model_preview::common::math::perpendicular(forward)));
            let live = Arc::new(CeLiveLight::default());
            live.set(set.effects.light_values_at(&set.preview.ce.effects, &place).get(rank).copied());
            out.lights.push(CeDynamicLight {
                object: set.object.map_or(usize::MAX, |object| object as usize),
                definition,
                look: looks.get(reader, &path),
                position: transform_point(&set.transform, position),
                forward,
                up,
                primary: None,
                change_color: None,
                change_colors: [[1.0; 3]; 4],
                functions: None,
                fixed: None,
                live: Some(Arc::clone(&live)),
            });
            out.slots.push(CeLightSlot { set: at, place, rank, live });
            }
        }
    }
    out
}

/// How long and by what steps [`ce_effect_lights`] runs a copy of a set to
/// find how many lights a place holds at once.
const LIGHT_PROBE_SECONDS: f32 = 10.0;
const LIGHT_PROBE_STEP: f32 = 0.25;

pub(in crate::app::model_preview) use crate::app::model_preview::next::games::halo_ce::live_decals::CeLiveDecals;

/// How far past their time [`ce_probe_decal_cells`] runs copies of the sets.
const DECAL_PROBE_SECONDS: f32 = 10.0;

/// The (key, cluster) cells `sets`' decals stand in now and over the next
/// [`DECAL_PROBE_SECONDS`] (copies run on), so the live decals have a
/// batch for each cluster they land in.
pub(in crate::app::model_preview) fn ce_probe_decal_cells(
    sets: &[CeScenerySet],
) -> Vec<(crate::app::model_preview::next::games::halo_ce::live_decals::LiveDecalKey, (u8, u16))> {
    let copies: Vec<CeScenerySet> = sets
        .iter()
        .filter(|set| set.decal_maker.is_some())
        .map(|set| {
            let mut copy = set.fresh();
            copy.advance_to(set.time() + DECAL_PROBE_SECONDS);
            copy
        })
        .collect();
    let mut cells = CeLiveDecals::cells_of(sets);
    for cell in CeLiveDecals::cells_of(&copies) {
        if !cells.contains(&cell) {
            cells.push(cell);
        }
    }
    cells
}

/// What [`ce_effect_lights`] gives: the lights, and the places the feed
/// keeps them up to date from ([`CeSceneryFeed::set_light_slots`]).
#[derive(Default)]
pub(in crate::app::model_preview) struct CeEffectLights {
    pub lights: Vec<crate::app::model_preview::next::games::halo_ce::dynamic_lights::CeDynamicLight>,
    pub slots: Vec<CeLightSlot>,
}

/// One live effect light's place: its set, where in the set's effects, and
/// the value it shows.
pub(in crate::app::model_preview) struct CeLightSlot {
    pub set: usize,
    pub place: crate::app::model_preview::ce::effects::CeLightPlace,
    /// Which of the place's lights, newest first.
    pub rank: usize,
    pub live: Arc<crate::app::model_preview::next::games::halo_ce::dynamic_lights::CeLiveLight>,
}

/// Each slot's light as its set has it now.
pub(in crate::app::model_preview) fn ce_update_effect_lights(sets: &[CeScenerySet], slots: &[CeLightSlot]) {
    for slot in slots {
        let Some(set) = sets.get(slot.set) else { continue };
        slot.live.set(set.effects.light_values_at(&set.preview.ce.effects, &slot.place).get(slot.rank).copied());
    }
}


/// `light_particle` for a set's effects (CE-FX-AUDIT): a point of the
/// set's space carried by `to_world` and sampled on the first BSP of `bsps`
/// (the object's) the assembly and collision both have, as
/// `halo1_object_light_at` picks its BSP; grey where none has it.
pub(in crate::app::model_preview) fn ce_particle_light(
    assembly: Arc<Halo1LevelAssembly>,
    collision: Arc<blam_sim::physics::collisions::LevelCollision>,
    bsps: blam_sim::scenario::scenario_constants::BspMask,
    to_world: [f32; 12],
) -> CeParticleLight {
    CeParticleLight(Arc::new(move |point| {
        let world = transform_point(&to_world, point);
        let found = assembly.bsps.iter().filter(|bsp| bsps.contains(bsp.index)).find_map(|bsp| collision.bsp(bsp.index).map(|c| (bsp, c)));
        match found {
            Some((bsp, c)) => light_particle(&bsp.lighting, c, world),
            None => CeParticleLight::at(None, world),
        }
    }))
}

/// What a Halo CE part draws: its sprite image, look (blend, nonlinear
/// tint, second map's mode), second map and sort bias.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CePartKey {
    /// The image's address (one decoded image per sheet entry).
    pub image: usize,
    /// The framebuffer blend's list number.
    pub blend: i32,
    pub sort_bias: bool,
    pub nonlinear: bool,
    /// The second map's mode (`Anchor::shader_mode`, 0 for none).
    pub mode: i32,
    /// The second map's image's address (0 for none).
    pub second: usize,
    /// The group it is drawn in: an effect's particles of one definition
    /// (`render_particles`), one contrail (`render_contrail`), one particle
    /// system (`particle_system_render`, whose draws are each a batch of
    /// their own: [`CeQuad::batch`]). `build_sprites_end` sorts a group by
    /// its centroid.
    pub group: (u8, usize, usize, usize),
}

/// [`CePartKey::group`]'s first field: which of `ce_groups`' sources.
const GROUP_EFFECT_SYSTEM: u8 = 0;
const GROUP_SYSTEM: u8 = 1;
const GROUP_CONTRAIL: u8 = 2;
const GROUP_PARTICLE: u8 = 3;

/// One Halo CE sprite in the world, and what it draws with.
pub(in crate::app::model_preview) struct CeQuad {
    pub(in crate::app::model_preview) key: CePartKey,
    pub(in crate::app::model_preview) image: Arc<Image>,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub(in crate::app::model_preview) blend: FramebufferBlend,
    pub(in crate::app::model_preview) corners: [ParticleCorner; 6],
    /// Whether it has a second map.
    #[allow(dead_code)]
    pub(in crate::app::model_preview) secondary: bool,
    /// The sprite as the `effect` program draws it, its strip in the world.
    pub(in crate::app::model_preview) sprite: CeObjectSprite,
    /// The batch it is sent in (`particle_system_render` sends each draw of
    /// a particle state as its own, sorted from its own centroid); 0 where
    /// the group is the batch.
    pub(in crate::app::model_preview) batch: usize,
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
    pub(in crate::app::model_preview) effects: CeParticleField,
    systems: CeParticleSystemField,
    /// Its contrails (`contrail_new` on its markers, `contrails_update`).
    contrails: crate::app::model_preview::ce::contrails::CeContrailField,
    /// What lights what its effects make (a level's structure).
    light: Option<CeParticleLight>,
    /// What its particles land on (a level's structure).
    surface: Option<Arc<dyn crate::app::model_preview::particles::ParticleSurface>>,
    /// The level's water.
    water: Option<crate::app::model_preview::ce::effects::CeWater>,
    /// What makes its effects' decals on the level's structure.
    decal_maker: Option<crate::app::model_preview::ce::effects::CeDecalMaker>,
    ground: f32,
    load: u64,
    time: f32,
}

impl CeScenerySet {
    fn new(name: String, preview: Arc<RenderModelPreview>, transform: [f32; 12], ground: f32, load: u64) -> Self {
        let defs = reachable_defs(&preview.ce.effects).into_iter().map(|def| (def_key(&def), def)).collect();
        Self { name, object: None, transform, preview, defs, effects: CeParticleField::default(), systems: CeParticleSystemField::default(), contrails: Default::default(), light: None, surface: None, water: None, decal_maker: None, ground, load, time: 0.0 }
    }

    /// A fresh copy of it (not yet run), for probing what it will draw.
    fn fresh(&self) -> Self {
        let mut copy = Self::new(self.name.clone(), Arc::clone(&self.preview), self.transform, self.ground, self.load);
        copy.object = self.object;
        copy.light.clone_from(&self.light);
        copy.surface.clone_from(&self.surface);
        copy.water.clone_from(&self.water);
        copy.decal_maker.clone_from(&self.decal_maker);
        copy.lit_and_landed();
        copy
    }

    /// Its simulations take its light and surface.
    fn lit_and_landed(&mut self) {
        self.effects.set_light(self.light.clone());
        self.effects.set_surface(self.surface.clone());
        self.systems.set_surface(self.surface.clone());
        self.effects.set_water(self.water.clone());
        self.systems.set_water(self.water.clone());
        self.effects.set_decal_maker(self.decal_maker.clone());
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
        // At rest: a contrail with a primary scale is off, one without lets
        // its points go (`contrails_update` each frame).
        self.contrails.advance(&self.preview.ce.contrails, |_object: u8| ([0.0; 4], [false; 4]), None, self.ground, time, self.load);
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
        let mut push = |group: (u8, usize, usize, usize), batch: usize, image: Option<Arc<Image>>, blend: FramebufferBlend, nonlinear: bool, sort_bias: bool, second: Option<CeSecondaryDraw>, colors: [[f32; 4]; 4], corners: [[f32; 5]; 4]| {
            let color = colors[0];
            let Some(image) = image else { return };
            // The strip in the world; a zsprite's radius is in world units.
            let strip = corners.map(|[x, y, z, u, v]| {
                let [x, y, z] = transform_point(&to_world, [x, y, z]);
                [x, y, z, u, v]
            });
            let second = second.map(|mut draw| {
                draw.radius *= scale;
                draw
            });
            let sprite = effect_sprite(Arc::clone(&image), blend, nonlinear, second, colors, strip);
            let RunLook::Effect { mode, .. } = sprite.look else { return };
            let second_image = sprite.secondary.as_ref().map_or(0, |draw| Arc::as_ptr(&draw.map.image) as usize);
            let key = CePartKey { image: Arc::as_ptr(&image) as usize, blend: blend.shader_number(), sort_bias, nonlinear, mode, second: second_image, group };
            out.push(CeQuad { key, image, blend, corners: ce_world_corners(corners, color, &to_world, normal), secondary: sprite.secondary.is_some(), sprite, batch });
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
            push((GROUP_EFFECT_SYSTEM, effect, system, 0), quad.group + 1, image, quad.blend, quad.nonlinear_tint, quad.sort_bias, quad.secondary, [quad.color; 4], quad.corners);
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
            push((GROUP_SYSTEM, quad.system, 0, 0), quad.group + 1, image, quad.blend, quad.nonlinear_tint, quad.sort_bias, quad.secondary, [quad.color; 4], quad.corners);
        }
        // `render_contrail`: a ribbon quad between each two points.
        for quad in self.contrails.quads(&preview.ce.contrails, |_object: u8| [[1.0; 3]; 4], &local) {
            let Some(contrail) = preview.ce.contrails.get(quad.contrail) else { continue };
            let image = contrail.def.images.get(quad.image).cloned().flatten();
            push((GROUP_CONTRAIL, quad.contrail, 0, 0), 0, image, contrail.def.blend, contrail.def.nonlinear_tint, contrail.def.sort_bias, None, quad.colors, quad.corners);
        }
        for quad in self.effects.quads(&preview.ce.effects, None, &local, pixels) {
            let image = self.defs.get(&quad.effect).and_then(|def| def.particles.get(quad.def)).and_then(|particle| particle.images.get(quad.image)).cloned().flatten();
            push((GROUP_PARTICLE, quad.effect, quad.def, 0), 0, image, quad.blend, quad.nonlinear_tint, quad.sort_bias, quad.secondary, [quad.color; 4], quad.corners);
        }
        out
    }
}

/// The sets' corners for the views they are drawn from, by part.
pub struct CeSceneryFeed {
    state: Mutex<CeFeedState>,
}

#[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
struct CeFeedState {
    sets: Vec<CeScenerySet>,
    /// (set, key) → part index.
    parts: HashMap<(usize, CePartKey), usize>,
    view: Option<View>,
    data: Vec<StorageData>,
    /// Per (set, group), the mean of its sprites' strip corners in `view`
    /// (`build_sprites_end`'s centroid), for every part of the group.
    centroids: HashMap<(usize, (u8, usize, usize, usize)), [f32; 3]>,
    /// The level's view fog, where the layer stands in a level.
    fog: Option<Arc<CeLevelView>>,
    /// The sets' effect lights on the level clock ([`ce_effect_lights`]).
    lights: Vec<CeLightSlot>,
    /// The sets' effect decals on the level clock ([`CeLiveDecals`]).
    decals: Option<Arc<CeLiveDecals>>,
}

impl CeSceneryFeed {
    /// Run every set to `time` and drop the corners kept for the last view,
    /// so the next view builds them again (the live level clock,
    /// `debug_frame::advance_level`, as `SetFeed::advance_to` does for the
    /// other games). Each set steps as the GL preview's CE simulations do a
    /// frame (`effects_update` per tick, then `particle_systems_update`);
    /// a time before its last starts it afresh. A time every set is already
    /// at changes nothing, so a paused clock holds the picture.
    pub(in crate::app::model_preview) fn advance_to(&self, time: f32) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut moved = false;
        // A time before a set's starts it afresh: so do the decals' cache.
        if let Some(decals) = &state.decals
            && state.sets.iter().any(|set| set.time() > time)
        {
            decals.cache().reset();
        }
        for set in &mut state.sets {
            if set.time() != time {
                set.advance_to(time);
                moved = true;
            }
        }
        if moved {
            state.view = None;
            ce_update_effect_lights(&state.sets, &state.lights);
            if let Some(decals) = &state.decals {
                decals.advance(&state.sets);
            }
        }
    }

    /// The effect lights it keeps on the clock.
    pub(in crate::app::model_preview) fn set_light_slots(&self, slots: Vec<CeLightSlot>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        ce_update_effect_lights(&state.sets, &slots);
        state.lights = slots;
    }

    /// The effect decals it keeps on the clock.
    pub(in crate::app::model_preview) fn set_decals(&self, decals: Arc<CeLiveDecals>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        decals.advance(&state.sets);
        state.decals = Some(decals);
    }

    /// How many parts it feeds (`CornerFeed::corners`' `part` runs below it).
    #[cfg(test)]
    pub fn part_count(&self) -> usize {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).parts.len()
    }

    /// Every part's sprite records for `view` (`sprite_records`, the
    /// `effect` program's), kept for the next ask from the same view. In a
    /// level each corner's alpha takes the view's vertex fog, as every
    /// `effect*.vsh` folds `(1 − Af)(1 − Pf)` into `D0.w` from the window's
    /// fog constants (c6–c9, `_rasterizer_window_set_fog` MCC `0x83F900`;
    /// the effect draw in `rasterizer_transparent_geometry_group_draw`
    /// `0x85F3B0` sets c13, c18 and c26 only).
    fn refresh(state: &mut CeFeedState, view: &View) {
        if state.view.as_ref() == Some(view) {
            return;
        }
        let fog = state.fog.as_ref().map(|level| level.fog(view).vertex_constants());
        let mut records: Vec<Vec<f32>> = (0..state.parts.len()).map(|_| Vec::new()).collect();
        #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
        let mut sums: HashMap<(usize, (u8, usize, usize, usize)), ([f64; 3], usize)> = HashMap::new();
        for (set, scenery) in state.sets.iter_mut().enumerate() {
            let mut quads = scenery.quads(view);
            ce_order_batches(&mut quads, view);
            for mut quad in quads {
                let sum = sums.entry((set, quad.key.group)).or_insert(([0.0; 3], 0));
                for corner in &quad.sprite.corners {
                    for k in 0..3 {
                        sum.0[k] += f64::from(corner[k]);
                    }
                }
                sum.1 += 4;
                let Some(part) = state.parts.get(&(set, quad.key)).and_then(|&part| records.get_mut(part)) else { continue };
                if let Some(fog) = &fog {
                    fog_sprite(&mut quad.sprite, fog);
                }
                sprite_records(&quad.sprite, part);
            }
        }
        state.data = records.iter().map(|part| StorageData::new(Arc::from(part.iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<u8>>()))).collect();
        state.centroids = sums.into_iter().map(|(group, (sum, count))| (group, sum.map(|v| (v / count.max(1) as f64) as f32))).collect();
        state.view = Some(*view);
    }
}

/// Within each group, its batches far to near by the distance of their
/// centroids along `view`'s forward (`particle_system_render`'s draws each
/// sort from their own centroid, so a group's farther particles draw
/// first); a group with one batch keeps its order. Stable, so quads of one
/// batch keep theirs.
pub(in crate::app::model_preview) fn ce_order_batches(quads: &mut [CeQuad], view: &View) {
    #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
    let mut centroids: HashMap<((u8, usize, usize, usize), usize), ([f32; 3], usize)> = HashMap::new();
    for quad in quads.iter().filter(|quad| quad.batch != 0) {
        let entry = centroids.entry((quad.key.group, quad.batch)).or_insert(([0.0; 3], 0));
        for corner in &quad.sprite.corners {
            (0..3).for_each(|k| entry.0[k] += corner[k]);
        }
        entry.1 += 4;
    }
    if centroids.is_empty() {
        return;
    }
    let depth = |quad: &CeQuad| -> f32 {
        let Some((sum, count)) = centroids.get(&(quad.key.group, quad.batch)) else { return f32::INFINITY };
        (0..3).map(|k| (sum[k] / *count as f32 - view.position[k]) * view.forward[k]).sum()
    };
    // Groups keep the order they first come in; only a group's own batches move.
    let mut first: HashMap<(u8, usize, usize, usize), usize> = HashMap::new();
    for quad in quads.iter() {
        let next = first.len();
        first.entry(quad.key.group).or_insert(next);
    }
    quads.sort_by(|a, b| first[&a.key.group].cmp(&first[&b.key.group]).then_with(|| depth(b).total_cmp(&depth(a))));
}

/// `sprite`'s corners' alpha times the vertex fog left at each corner
/// (`vertex_fog_survival`, the `effect*.vsh` fog block).
pub(in crate::app::model_preview) fn fog_sprite(sprite: &mut CeObjectSprite, fog: &FogVertexConstants) {
    for (color, corner) in sprite.colors.iter_mut().zip(&sprite.corners) {
        color[3] *= vertex_fog_survival(fog, [corner[0], corner[1], corner[2]]);
    }
}

impl CornerFeed for CeSceneryFeed {
    /// The part's group's centroid in `view` (the game sorts the group, not
    /// the part: `build_sprites_end`).
    fn sort_point(&self, part: usize, view: &View) -> Option<[f32; 3]> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Self::refresh(&mut state, view);
        let (set, key) = state.parts.iter().find(|(_, index)| **index == part).map(|(key, _)| *key)?;
        state.centroids.get(&(set, key.group)).copied()
    }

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
    look: RunLook,
    second: Option<Arc<Image>>,
    most: usize,
    reach: Aabb,
}

impl CeSceneryLayer {
    /// `sets` into `scene`: per set, a material, placeholder mesh and
    /// instance (tagged [`PARTICLES`](super::layer::PARTICLES), in no
    /// cluster) for each part it showed from `view` (the load's camera) or
    /// from six units off it along each way, sized for twice its most
    /// sprites there and bounded by every corner it drew. A part no such
    /// view showed has no instance. Each part draws through the object
    /// view's `effect` program ([`CeFedSprites`]): its depth tested, not
    /// written, a zsprite's moved toward the eye. With `fog` (a level's
    /// view), each sprite takes the view's vertex fog
    /// ([`CeSceneryFeed::refresh`]).
    pub fn attach(mut sets: Vec<CeScenerySet>, scene: &mut Scene, view: &View, fog: Option<Arc<CeLevelView>>) -> Self {
        let mut layer = Self { feed: None, instances: Vec::new(), set_instances: Vec::new(), notes: Vec::new(), counts: CeSceneryCounts::default() };
        let mut seen: Vec<Vec<PartSeen>> = Vec::with_capacity(sets.len());
        let origins: Vec<[f32; 3]> = sets.iter().map(CeScenerySet::origin).collect();
        for (set, origin) in sets.iter_mut().zip(&origins) {
            let mut parts: Vec<PartSeen> = Vec::new();
            // The still, then fresh copies run on to later moments: a part
            // its definitions make only later (a system that starts after
            // the still, a sprite of another image) still gets an instance,
            // and its reach covers where its particles go on the clock.
            let mut moments: Vec<CeScenerySet> = PROBE_MOMENTS
                .iter()
                .map(|&later| {
                    let mut copy = set.fresh();
                    copy.advance_to(set.time() + later);
                    copy
                })
                .collect();
            let views: Vec<View> = std::iter::once(*view).chain(probe_views(*origin)).collect();
            for which in 0..=moments.len() {
                for probe in &views {
                let quads = if which == 0 { set.quads(probe) } else { moments[which - 1].quads(probe) };
                let mut drawn: HashMap<CePartKey, usize> = HashMap::new();
                for quad in quads {
                    *drawn.entry(quad.key).or_default() += 1;
                    let at = match parts.iter().position(|part| part.key == quad.key) {
                        Some(at) => at,
                        None => {
                            let reach = Aabb { min: *origin, max: *origin };
                            let second = quad.sprite.secondary.as_ref().map(|draw| Arc::clone(&draw.map.image));
                            parts.push(PartSeen { key: quad.key, image: Arc::clone(&quad.image), look: quad.sprite.look, second, most: 0, reach });
                            parts.len() - 1
                        }
                    };
                    let part = &mut parts[at];
                    for corner in &quad.corners {
                        part.reach.min = std::array::from_fn(|k| part.reach.min[k].min(corner.place[k]));
                        part.reach.max = std::array::from_fn(|k| part.reach.max[k].max(corner.place[k]));
                    }
                }
                for part in &mut parts {
                    part.most = part.most.max(drawn.get(&part.key).copied().unwrap_or(0));
                }
                }
            }
            seen.push(parts);
        }
        layer.counts.sets = sets.len();
        let feed = Arc::new(CeSceneryFeed { state: Mutex::new(CeFeedState { sets, parts: HashMap::new(), view: None, data: Vec::new(), centroids: HashMap::new(), fog, lights: Vec::new(), decals: None }) });
        let mut keys: HashMap<(usize, CePartKey), usize> = HashMap::new();
        for (set, parts) in seen.into_iter().enumerate() {
            let mut own = Vec::new();
            for part in parts {
                // Room for the most it showed, and at least for what the
                // game's particle arrays can hold at once (`CE_PART_CORNERS`):
                // a part grows on the clock past what any probe saw.
                let capacity = if part.most == 0 { 0 } else { corner_capacity(part.most * STRIP_TRIANGLES.len()).max(CE_PART_CORNERS) };
                if capacity == 0 {
                    continue;
                }
                let index = keys.len();
                keys.insert((set, part.key), index);
                let sort_offset = if part.key.sort_bias { -CE_SORT_BIAS } else { 0.0 };
                let fed = Arc::clone(&feed) as Arc<dyn CornerFeed>;
                scene.materials.push(MaterialEntry { passes: Arc::new(CeFedSprites::new(PARTICLE_ENTRY, part.look, part.image, part.second, fed, index, sort_offset)) });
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
        layer.feed = Some(feed);
        layer
    }

    /// Set `set`'s scene instances (in the order the sets were given).
    #[cfg(test)]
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
        kit_level_in(game, scenario, None)
    }

    /// [`kit_level`] with BSP selection `selection`.
    fn kit_level_in(game: GameId, scenario: &str, selection: Option<blam_sim::scenario::scenario_zone_sets::BspSelection>) -> Option<(Level, TagSource)> {
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, game, &definitions);
        let Ok(level) = level_load(&mut provider, scenario, selection, &CreationOptions::default()) else { panic!("the level loads") };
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
            let mut unplaced = Vec::new();
            let corners: Vec<Vec<[f32; 3]>> = sets
                .iter_mut()
                .flat_map(|set| {
                    let frame = view_frame_of(&behind(set.origin()).view([640, 360]));
                    let name = set.name.clone();
                    set.quads(&frame).into_iter().map(move |q| (name.clone(), q))
                })
                .map(|(name, q)| {
                    let places: Vec<[f32; 3]> = q.corners.iter().map(|c| c.place).collect();
                    let bad = places.iter().filter(|p| p.iter().any(|v| !v.is_finite())).count();
                    if bad > 0 {
                        unplaced.push(format!("{name} system {}: {bad} of {} corners", q.system, places.len()));
                    }
                    places
                })
                .collect();
            (sets.len(), systems, clustered, corners, loader.notes, unplaced)
        };
        let (count, systems, clustered, first, notes, unplaced) = quads(STILL_TIME);
        let total: usize = first.iter().map(Vec::len).sum();
        println!("{scenario}: {count} sets ({clustered} in a cluster), {systems} systems, {total} corners at {STILL_TIME} s; notes {notes:?}");
        // A non-finite corner is no place (and no moment equals itself).
        assert!(unplaced.is_empty(), "non-finite corners: {unplaced:?}");
        assert!(count > 0, "{scenario} places objects whose attached effects have particle systems");
        assert!(total > 0, "something is in flight at the still's moment");
        assert!(clustered > 0, "the collision puts some set's object in a cluster");
        let (_, _, _, again, _, _) = quads(STILL_TIME);
        assert_eq!(first, again, "the same moment twice is the same particles");
        let (_, _, _, later, _, _) = quads(STILL_TIME + 0.5);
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
            let sets = loader.ce_sets(&level, time, None);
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

    /// CE-FX-AUDIT, with `BLAM_TEST_HCEEK`: a30's waterfall spray
    /// (`spray_emitter_medium`, `jetspray_medium.effect`, `waterspray.particle`:
    /// its second map `zmap_noisy_large` anchored `zsprite`), seen from the
    /// user's camera, draws every sprite as a zsprite with its second map
    /// and a radius of the particle's (3 to 3.5, the radius scale unset);
    /// the view's fog takes alpha off a sprite far off (control: none at
    /// the eye). `light_particle` on a30's structure lights a point just
    /// above the ground there (control: a point far above every BSP stays
    /// grey).
    #[test]
    fn ce_a30_spray_is_a_lit_fogged_zsprite() {
        use crate::app::model_preview::next::games::halo_ce::level_view::CeLevelView;
        use blam_sim::scenario::scenario_level_assembly_halo1::halo1_level_assembly;
        let Some((level, source)) = kit_level(GameId::HaloCe, "levels\\a30\\a30") else { return };
        let tags = crate::core::test_kits::kit_tags(GameId::HaloCe);
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::HaloCe, &definitions);
        let assembly = Arc::new(halo1_level_assembly(&level, &mut provider));
        let mut loader = EffectSceneryLoader::new(&source, GameId::HaloCe);
        let mut sets = loader.ce_sets(&level, STILL_TIME, Some(&assembly));
        let spray = sets.iter().position(|set| set.name.contains("spray_emitter_medium")).expect("a30 places the waterfall spray");
        let view = FreeCamera { position: RealPoint3d { x: 56.41, y: -58.18, z: 63.96 }, yaw: 1.75, pitch: -0.3, fov_y: 1.2, speed: 1.0 }.view([1280, 800]);
        let quads = sets[spray].quads(&view);
        println!("a30 spray: {} sprites", quads.len());
        assert!(!quads.is_empty(), "the spray is in flight at the still");
        for quad in &quads {
            assert_eq!(quad.key.mode, 3, "anchored zsprite");
            assert_ne!(quad.key.second, 0, "with its second map");
            let radius = quad.sprite.secondary.as_ref().map_or(0.0, |draw| draw.radius);
            assert!((2.9..=3.6).contains(&radius), "the zsprite radius is the particles' ({radius})");
        }
        // Fog.
        let level_view = CeLevelView::new(Arc::clone(&assembly));
        level_view.update(&level, &view);
        let fog = level_view.fog(&view).vertex_constants();
        let far: [f32; 3] = std::array::from_fn(|k| view.position[k] + view.forward[k] * 600.0);
        let at = |place: [f32; 3]| {
            let mut sprite = quads[0].sprite.clone();
            sprite.corners = [[place[0], place[1], place[2], 0.0, 0.0]; 4];
            sprite.colors = [[1.0; 4]; 4];
            fog_sprite(&mut sprite, &fog);
            sprite.colors[0][3]
        };
        let (near, away) = (at(view.position), at(far));
        println!("a30 fog: alpha {near} at the eye, {away} 600 units on");
        assert_eq!(near, 1.0, "control: no fog at the eye");
        assert!(away < 0.9, "fog takes alpha off a far sprite ({away})");
        // Light.
        let created = level.objects.get(sets[spray].object.expect("an object") as usize).expect("created");
        let light = ce_particle_light(Arc::clone(&assembly), Arc::new(level.collision.clone()), created.bsps, IDENTITY_TRANSFORM);
        let origin = sets[spray].origin();
        let (lit, diffuse) = (light.0)([origin[0], origin[1], origin[2] + 1.0]);
        let (high, high_diffuse) = (light.0)([origin[0], origin[1], origin[2] + 5000.0]);
        println!("a30 light_particle over the pool: light {lit:?} diffuse {diffuse:?}; far above {high:?} {high_diffuse:?}");
        assert_eq!((high, high_diffuse), ([0.5; 3], [0.5; 3]), "control: nothing under it is grey");
        assert_ne!(lit, [0.5; 3], "the structure lights a point over it");
        // The structure its point physics meets: front faces, from above.
        use crate::app::model_preview::particles::ParticleSurface as _;
        let surface = LevelSurface::halo1(Arc::new(level.collision.clone()), level.active, IDENTITY_TRANSFORM);
        let above = [origin[0], origin[1], origin[2] + 1.0];
        let down = surface.first_hit(above, [0.0, 0.0, -20.0]).expect("the pool's floor is under the spray");
        println!("a30 spray floor at {:?}, normal {:?}", down.point, down.normal);
        assert!(down.normal[2] > 0.5 && down.point[2] < above[2], "a floor facing up");
        let from_below = [down.point[0], down.point[1], down.point[2] - 0.5];
        assert!(surface.first_hit(from_below, [0.0, 0.0, 1.0]).is_none(), "control: the floor's back face is not met");
        sets.clear();
    }

    /// CE-FX-AUDIT, with `BLAM_TEST_HCEEK`: x10's space battle devices (no
    /// primary scale; their effect has `light` parts) are placed `not
    /// automatically`, so a level at rest has none: once its script makes
    /// one, its effect holds lights that join the level's dynamic lights,
    /// dynamic, at the effect's value for their age. Built here at one
    /// placement as the script would. Control: a30, whose effects have no
    /// light parts, gives none at rest.
    #[test]
    fn ce_x10_space_battle_lights_join_the_dynamic_lights() {
        use crate::app::model_preview::next::games::halo_ce::dynamic_lights::CeLightLooks;
        let Some((level, source)) = kit_level(GameId::HaloCe, "levels\\a10\\x10") else { return };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let mut loader = EffectSceneryLoader::new(&source, GameId::HaloCe);
        let placement = level
            .scenario
            .placements
            .iter()
            .find(|p| p.definition.as_ref().is_some_and(|d| d.path.ends_with("space_battle")))
            .expect("x10 places the space battle");
        assert!(!runs_at_rest(GameId::HaloCe, placement), "its script makes it");
        let definition = placement.definition.as_ref().expect("a definition");
        let loaded = loader.definition(&definition.path, &definition.group).expect("the device loads");
        let preview = loaded.ce.as_ref().expect("its effects are read");
        let mut set = CeScenerySet::new("space battle".to_owned(), Arc::clone(preview), placement_transform_of(GameId::HaloCe, placement), loaded.ground, 1);
        let mut found = Vec::new();
        for step in 0..40 {
            set.advance_to(STILL_TIME + step as f32 * 0.25);
            found = ce_effect_lights(std::slice::from_ref(&set), &reader, &mut CeLightLooks::default()).lights;
            if found.iter().any(|light| light.present()) {
                break;
            }
        }
        println!("x10 space battle: {} effect lights", found.len());
        assert!(!found.is_empty(), "the space battle's effect holds lights");
        assert!(found.iter().any(|light| light.present()), "a light is there at some step");
        // A place has a light per light it holds at once (newest first):
        // slot `rank` lights exactly while the place holds more than `rank`
        // lights. Control: a rank past what the place holds is dark.
        let made = ce_effect_lights(std::slice::from_ref(&set), &reader, &mut CeLightLooks::default());
        let mut ranks: HashMap<String, usize> = HashMap::new();
        for slot in &made.slots {
            let held = set.effects.light_values_at(&set.preview.ce.effects, &slot.place).len();
            assert_eq!(slot.live.get().is_some(), held > slot.rank, "rank {} of a place holding {held}", slot.rank);
            let entry = ranks.entry(format!("{:?}", slot.place.position)).or_default();
            *entry = (*entry).max(slot.rank + 1);
        }
        println!("x10 space battle: {} places, {} slots, most at one place {}", ranks.len(), made.slots.len(), ranks.values().max().copied().unwrap_or(0));
        for light in &found {
            assert!(light.definition.dynamic, "an effect's light is dynamic");
            let live = light.live.as_ref().expect("an effect's light is live");
            if let Some(value) = live.get() {
                assert!((0.0..=1.0).contains(&value), "{value}");
                assert_eq!(light.value(0.0), value);
            }
        }
        let Some((a30, a30_source)) = kit_level(GameId::HaloCe, "levels\\a30\\a30") else { return };
        let mut sets = EffectSceneryLoader::new(&a30_source, GameId::HaloCe).ce_sets(&a30, STILL_TIME, None);
        for set in &mut sets {
            set.advance_to(STILL_TIME + 1.0);
        }
        let a30_reader = crate::app::model_preview::load::TagReader::new(&a30_source);
        assert!(ce_effect_lights(&sets, &a30_reader, &mut CeLightLooks::default()).lights.is_empty(), "control: a30's effects make no lights");
    }

    /// F16 issue 15, with `BLAM_TEST_H3EK`: salvation's guardian hologram
    /// (`altar_holo`, placed at scale 2) runs its trails in an unscaled space
    /// ([`particle_space`]): unit axes, each location still at twice its
    /// marker's offset (the `fx` markers sit 0.195 above the origin, so 0.39
    /// above the placement's 5.058). Control: a scale-1 object's set keeps
    /// its placement's matrix and its systems' places as they were.
    #[test]
    fn kit_halo3_scaled_placement_keeps_its_particles_unscaled() {
        let Some((level, source)) = kit_level(GameId::Halo3, "levels\\multi\\salvation\\salvation") else { return };
        // The level's loader takes every attaching object (`HALO3_EFFECT_OBJECTS`), not only effect scenery.
        let sets = EffectSceneryLoader::new(&source, GameId::Halo3).with_objects(SceneryObjects::Attached).sets(&level, STILL_TIME, None);
        let axis_length = |set: &ParticleSet, k: usize| crate::app::model_preview::next::scene::bounds::length([set.transform[3 * k], set.transform[3 * k + 1], set.transform[3 * k + 2]]);
        let holo = sets.iter().find(|set| set.name.contains("altar_holo")).expect("salvation's guardian hologram has trails");
        for k in 0..3 {
            assert!((axis_length(holo, k) - 1.0).abs() < 1e-4, "the scale-2 altar's particles run unscaled (axis {k}: {})", axis_length(holo, k));
        }
        for system in holo.systems() {
            let at = transform_point(&holo.transform, system.position);
            assert!((at[2] - (5.058_373 + 2.0 * 0.195_3)).abs() < 2e-3, "the location keeps the object's scale in its place: {at:?}");
        }
        let plain = sets.iter().find(|set| !set.name.contains("altar_holo") && (axis_length(set, 0) - 1.0).abs() < 1e-4).expect("control: a scale-1 object has a set");
        let object = &level.objects[plain.object.expect("an object's set") as usize];
        let placement = &level.scenario.placements[object.placement as usize];
        assert_eq!(plain.transform, placement_transform_of(GameId::Halo3, placement), "control: a scale-1 placement's matrix is kept");
        let scaled = &level.scenario.placements[level.objects[holo.object.expect("an object's set") as usize].placement as usize];
        assert!((max_axis_scale(&placement_transform_of(GameId::Halo3, scaled)) - 2.0).abs() < 1e-4, "the altar is placed at scale 2");
    }

    /// FX-AUDIT `tint from diffuse texture`, with `BLAM_TEST_H3EK`: guardian's
    /// object lighting keeps its sample's diffuse as the game's does (Ares
    /// `object_lights.cpp`, `geometry_sampling.cpp`): 0 for every stored or
    /// air probe and the default sample, 1 for the default sky probe, and
    /// for a ray the hit's albedo, which some object has (not all 0).
    /// Control: the probe-lit objects, whose light is real, still read 0.
    #[test]
    fn kit_halo3_object_lighting_keeps_the_sample_diffuse() {
        use blam_sim::render::render_objects_static_lighting::LightingSource;
        let Some((level, _)) = kit_level(GameId::Halo3, "levels\\multi\\guardian\\guardian") else { return };
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let assembly = blam_sim::scenario::scenario_level_assembly::halo3_level_assembly(&level, &mut provider);
        let mut by_source: HashMap<String, (usize, usize)> = HashMap::new();
        for light in &assembly.object_lights {
            let entry = by_source.entry(format!("{:?}", light.source)).or_default();
            entry.0 += 1;
            entry.1 += usize::from(light.diffuse != [0.0; 3]);
            match light.source {
                LightingSource::AirProbes | LightingSource::NamedAirProbe | LightingSource::SceneryProbe | LightingSource::MachineProbe | LightingSource::Default => {
                    assert_eq!(light.diffuse, [0.0; 3], "a probe or the default sample has no diffuse ({:?})", light.source);
                }
                LightingSource::Sky => assert!(light.diffuse == [0.0; 3] || light.diffuse == [1.0; 3], "the sky's: 0 or 1"),
                LightingSource::Ray => assert!(light.diffuse.iter().all(|c| (0.0..=1.0).contains(c)), "an albedo"),
                LightingSource::Parent => {}
            }
        }
        println!("guardian object lighting, by source (objects, with a diffuse): {by_source:?}");
        let rays = by_source.get("Ray").copied().unwrap_or_default();
        assert!(rays.1 > 0, "some ray-lit object reads its hit's albedo");
        let probes: usize = ["SceneryProbe", "MachineProbe", "AirProbes", "NamedAirProbe"].iter().filter_map(|k| by_source.get(*k)).map(|v| v.0).sum();
        assert!(probes > 0, "control: guardian has probe-lit objects, all 0");
    }

    /// CE-FX-AUDIT, with `BLAM_TEST_HCEEK`: the glowing drip emitters (c10,
    /// c20, d20, d40) drop `glowingdrip bits`, whose collision effect's
    /// `decal` part asks for a decal straight down where a drip hits the
    /// structure; the sets make them as they run (their decal maker), and
    /// the live decals stand on the level clock: `glowingdrip.decal` (layer
    /// primary, add), more as the clock runs on. A request's radius is the
    /// definition's times its modifier (`decal_new_from_collision`'s `a4`):
    /// twice the modifier, twice the radius (control: modifier 1). And a
    /// decal draws from the effects' random: from the same seed, the same
    /// decal, leaving the seed where the game's would be (control: another
    /// seed, another decal).
    #[test]
    fn ce_glowing_drips_leave_decals() {
        use blam_sim::scenario::scenario_level_assembly_halo1::halo1_level_assembly;
        use blam_sim::structures::structure_runtime_decals_halo1::{Halo1DecalInputs, halo1_decal_inputs_add, halo1_decal_new_from_effect};
        let definitions = crate::core::bundled::locate_definitions_root();
        let tags = crate::core::test_kits::kit_tags(GameId::HaloCe);
        // The drips hang in interiors, which the initial BSP may not be:
        // each BSP alone, until one's drips meet its structure.
        let selections = (0..8u16).map(|bsp| Some(blam_sim::scenario::scenario_zone_sets::BspSelection::SingleBsp(bsp as _)));
        for (scenario, selection) in ["levels\\c10\\c10", "levels\\d20\\d20", "levels\\c20\\c20", "levels\\d40\\d40"].into_iter().flat_map(|scenario| selections.clone().map(move |selection| (scenario, selection))) {
            let tags_file = crate::core::test_kits::kit_tags(GameId::HaloCe).join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !tags_file.exists() {
                return;
            }
            let Some((level, source)) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kit_level_in(GameId::HaloCe, scenario, selection))).ok().flatten() else { continue };
            let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::HaloCe, &definitions);
            let assembly = Arc::new(halo1_level_assembly(&level, &mut provider));
            let mut loader = EffectSceneryLoader::new(&source, GameId::HaloCe);
            let mut sets = loader.ce_sets(&level, STILL_TIME, Some(&assembly));
            sets.retain(|set| set.name.contains("glowingdrip"));
            if sets.is_empty() {
                continue;
            }
            let keys = crate::app::model_preview::next::games::halo_ce::live_decals::live_decal_keys(loader.decal_inputs.as_deref().expect("the sets' decal definitions"));
            let cache = loader.decal_cache.clone().expect("the sets' decal cache");
            let live = crate::app::model_preview::next::games::halo_ce::live_decals::CeLiveDecals::new(keys.clone(), Vec::new(), Arc::clone(&cache));
            live.advance(&sets);
            let at_still = live.counts().0;
            for set in &mut sets {
                set.advance_to(STILL_TIME + 8.0);
            }
            live.advance(&sets);
            let requests: usize = sets.iter().map(|set| set.effects.decal_requests().len()).sum();
            if requests == 0 {
                println!("{scenario} {selection:?}: {} drip sets, no requests (no structure under them here)", sets.len());
                continue;
            }
            let (standing, gone, unkeyed) = live.counts();
            // Per cluster: with the cells the decals stand in, every decal
            // goes to its cluster's batch and none to a key's batch of no
            // cluster; control: with none known, all go to those.
            let clustered = crate::app::model_preview::next::games::halo_ce::live_decals::CeLiveDecals::new(keys, CeLiveDecals::cells_of(&sets), Arc::clone(&cache));
            clustered.advance(&sets);
            let bytes = |live: &CeLiveDecals, with_cell: bool| -> usize { live.keys().into_iter().filter(|((_, cell), _)| cell.is_some() == with_cell).map(|(_, at)| live.records(at).bytes.len()).sum() };
            assert!(bytes(&clustered, true) > 0 && bytes(&clustered, false) == 0, "each decal in its cluster's batch");
            assert!(bytes(&live, true) == 0 && bytes(&live, false) > 0, "control: no cells known, the keys' batches take them");
            println!("{scenario}: {} drip sets, {requests} decal requests; standing {at_still} at the still, {standing} 8 s on ({gone} gone, {unkeyed} unkeyed)", sets.len());
            assert!(standing > 0, "the drips' decals stand on the clock");
            assert!(standing > at_still, "more as the clock runs on");
            assert_eq!(unkeyed, 0, "every decal has its batch");
            let made: Vec<&blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalMesh> = sets.iter().flat_map(|set| set.effects.decal_requests().iter().filter_map(|r| r.made.as_deref())).flatten().collect();
            assert!(made.iter().all(|mesh| mesh.definition.path.ends_with("glowingdrip") && mesh.blend_function == 3 && !mesh.indices.is_empty()));
            // Control: a request whose own ray made a decal, pointed up.
            let mut inputs = Halo1DecalInputs::default();
            let reference = |path: &str| blam_sim::tag_files::TagRef { group: "decal".to_owned(), path: path.to_owned() };
            let all: Vec<_> = sets.iter().flat_map(|set| set.effects.decal_requests().iter().map(move |request| (set, request.clone()))).collect();
            halo1_decal_inputs_add(&mut provider, &mut inputs, all.iter().map(|(_, request)| reference(&request.definition)));
            let found = all.iter().find_map(|(set, request)| {
                let start = transform_point(&set.transform, request.start);
                let vector = transform_vector(&set.transform, request.vector);
                let collision = level.collision.leaf_at(level.active, RealPoint3d { x: start[0], y: start[1], z: start[2] }).and_then(|(bsp, _)| level.collision.bsp(bsp))?;
                let make = |modifier: f32, seed: u32| {
                    let mut seed = seed;
                    let meshes = halo1_decal_new_from_effect(collision, &inputs, &reference(&request.definition), start, vector, modifier, &mut seed, &mut blam_sim::structures::structure_runtime_decals_halo1::UnlimitedDecalCache).ok()?;
                    Some((meshes.first()?.clone(), seed))
                };
                let (one, left) = make(1.0, 12345)?;
                let (two, _) = make(2.0, 12345)?;
                let (again, left_again) = make(1.0, 12345)?;
                let (other, _) = make(1.0, 54321)?;
                Some((one, two, again, other, left, left_again))
            });
            let (one, two, again, other, left, left_again) = found.expect("some request's own ray meets the structure");
            println!("radius at modifier 1: {}, at 2: {}", one.radius, two.radius);
            assert!((two.radius - 2.0 * one.radius).abs() < 1e-6 && one.radius > 0.0, "the radius modifier scales the definition's radius");
            assert!(left != 12345 && left == left_again, "the decal draws from the seed it is given and leaves it where it ends");
            assert_eq!((one.color, one.lifetime, one.vertices.len()), (again.color, again.lifetime, again.vertices.len()), "the same seed, the same decal");
            assert!(one.color != other.color || one.lifetime != other.lifetime || one.vertices.iter().zip(&other.vertices).any(|(a, b)| a.position != b.position), "control: another seed, another decal");
            return;
        }
        panic!("no kit level places a glowing drip emitter at load");
    }

    /// CE-FX-AUDIT, with `BLAM_TEST_HCEEK`: contrails on a level's objects.
    /// The banshee's wingtip contrails, unscaled (as an object at rest with
    /// no primary scale runs them), let points go from its `wingtip`
    /// markers and the set draws their ribbons (`render_contrail`). Control:
    /// as the tag has them, scaled by `C out` (off at rest), none. And the
    /// game's rule for a missing marker: b40_cinema's holo halo ring names
    /// `bracket contrail` markers its model lacks, and
    /// `object_get_markers_by_string` (MCC tag_test 0x8035A0) finds none for
    /// a name it does not hold, so `contrail_add_points` (0x51E3E0) adds no
    /// point: no BSP of b40_cinema makes a set of the ring.
    #[test]
    fn ce_level_contrails_draw_where_their_markers_are() {
        let Some((_, source)) = kit_level(GameId::HaloCe, "levels\\a10\\a10") else { return };
        let mut loader = EffectSceneryLoader::new(&source, GameId::HaloCe);
        loader.every_object = true;
        let banshee = loader.definition("vehicles\\banshee\\banshee", "vehicle").expect("the banshee loads");
        let preview = banshee.ce.as_ref().expect("the banshee's contrails are read");
        assert!(!preview.ce.contrails.is_empty(), "wingtip contrails");
        let ribbons = |contrails: Vec<crate::app::model_preview::ce::contrails::CeContrailAt>| -> usize {
            let mut changed = (**preview).clone();
            changed.ce.contrails = contrails;
            let mut set = CeScenerySet::new("banshee".to_owned(), Arc::new(changed), IDENTITY_TRANSFORM, banshee.ground, 1);
            set.advance_to(STILL_TIME + 2.0);
            let view = view_frame_of(&behind(set.origin()).view([640, 360]));
            let drawn = set.quads(&behind(set.origin()).view([640, 360])).len();
            let local = local_frame(&set.transform, &view);
            let own = set.contrails.quads(&set.preview.ce.contrails, |_object: u8| [[1.0; 3]; 4], &local).len();
            assert!(drawn >= own, "the set draws its contrails");
            own
        };
        let on = ribbons(preview.ce.contrails.iter().cloned().map(|c| c.without_primary()).collect());
        let at_rest = ribbons(preview.ce.contrails.clone());
        println!("banshee wingtips: {on} ribbon quads unscaled, {at_rest} as tagged");
        assert!(on > 0, "unscaled, the wingtips trail");
        assert_eq!(at_rest, 0, "control: scaled by C out, off at rest");
        // The ring: no BSP of b40_cinema makes it a set.
        if crate::core::test_kits::kit_tags(GameId::HaloCe).join("levels/b40/b40_cinema.scenario").exists() {
            for bsp in 0..11u8 {
                let selection = Some(blam_sim::scenario::scenario_zone_sets::BspSelection::SingleBsp(bsp));
                let Some((level, source)) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kit_level_in(GameId::HaloCe, "levels\\b40\\b40_cinema", selection))).ok().flatten() else { continue };
                let sets = EffectSceneryLoader::new(&source, GameId::HaloCe).ce_sets(&level, STILL_TIME, None);
                assert!(!sets.iter().any(|set| set.name.contains("holo halo ring")), "BSP {bsp}: the ring's contrails find no markers");
            }
        }
    }

    /// CE-FX-AUDIT, with `BLAM_TEST_HCEEK`: a set's water takes the effect's
    /// own location. An object standing in b30's water: `located` (the
    /// object's cluster) says a point is under water where its plane says
    /// so, whatever cluster the point is in; `current` for a point in no
    /// cluster takes the object's cluster (the tracked location's last),
    /// as `ce_in_current` there says. Control: `underwater` (the point's own
    /// cluster) says a point in no cluster is dry.
    #[test]
    fn ce_water_asks_with_the_effects_own_location() {
        use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1ClusterFog, halo1_level_assembly};
        let Some((level, _)) = kit_level(GameId::HaloCe, "levels\\b30\\b30") else { return };
        let tags = crate::core::test_kits::kit_tags(GameId::HaloCe);
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::HaloCe, &definitions);
        let assembly = Arc::new(halo1_level_assembly(&level, &mut provider));
        let collision = Arc::new(level.collision.clone());
        let mut found = None;
        'search: for bsp in &assembly.bsps {
            for (index, cluster) in bsp.clusters.iter().enumerate() {
                let Halo1ClusterFog::Plane(plane) = cluster.fog else { continue };
                let Some(fog_plane) = bsp.fog_planes.get(usize::from(plane)) else { continue };
                let Some(region) = fog_plane.front_region else { continue };
                if !ce_region_fog(&assembly, bsp, region).is_some_and(|fog| fog.is_water) {
                    continue;
                }
                let reference = ClusterReference { bsp: bsp.index, cluster: index as u16 };
                let [a, b, c, d] = fog_plane.plane;
                for depth in [1.0f32, 2.0, 5.0, 10.0, 20.0] {
                    let point: [f32; 3] = std::array::from_fn(|k| [a, b, c][k] * (d - depth));
                    let here = level.collision.cluster_at(level.active, RealPoint3d { x: point[0], y: point[1], z: point[2] });
                    if here == Some(reference) && ce_underwater(&assembly, reference, point) {
                        found = Some((reference, point));
                        break 'search;
                    }
                }
            }
        }
        let Some((reference, point)) = found else {
            println!("b30: no water cluster holds its own plane's point; nothing to test");
            return;
        };
        let mut to_world = IDENTITY_TRANSFORM;
        to_world[9..12].copy_from_slice(&point);
        let water = ce_water(Arc::clone(&assembly), Arc::clone(&collision), level.active, to_world);
        assert!((water.located)([0.0; 3]), "the object stands under the water");
        let far = [0.0, 0.0, -1.0e5];
        assert!(level.collision.cluster_at(level.active, RealPoint3d { x: point[0], y: point[1], z: point[2] - 1.0e5 }).is_none(), "far below the level is in no cluster");
        let world_far = [point[0], point[1], point[2] - 1.0e5];
        assert_eq!((water.current)(far), ce_in_current(&assembly, reference, world_far), "a point in no cluster takes the object's");
        assert_eq!((water.located)(far), ce_underwater(&assembly, reference, world_far), "located asks with the object's cluster");
        assert!((water.located)(far), "below the plane, so under water");
        assert!(!(water.underwater)(far), "control: by its own cluster (none), a point in no cluster is dry");
    }

    /// CE-FX-AUDIT, with `BLAM_TEST_HCEEK`: b30's water. Some cluster cut by
    /// a fog plane whose region's fog is water holds a point under the
    /// water (`scenario_location_underwater`); the same point lifted 100
    /// units in the same cluster is above the plane (control). Prints what
    /// `scenario_get_current` says there (a region with a weather palette
    /// entry).
    #[test]
    fn ce_b30_water_is_below_its_fog_plane() {
        use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1ClusterFog, halo1_level_assembly};
        let Some((level, _)) = kit_level(GameId::HaloCe, "levels\\b30\\b30") else { return };
        let tags = crate::core::test_kits::kit_tags(GameId::HaloCe);
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::HaloCe, &definitions);
        let assembly = halo1_level_assembly(&level, &mut provider);
        let mut checked = 0;
        for bsp in &assembly.bsps {
            for (index, cluster) in bsp.clusters.iter().enumerate() {
                let Halo1ClusterFog::Plane(plane) = cluster.fog else { continue };
                let Some(fog_plane) = bsp.fog_planes.get(usize::from(plane)) else { continue };
                let Some(region) = fog_plane.front_region else { continue };
                if !ce_region_fog(&assembly, bsp, region).is_some_and(|fog| fog.is_water) {
                    continue;
                }
                let reference = ClusterReference { bsp: bsp.index, cluster: index as u16 };
                let [a, b, c, d] = fog_plane.plane;
                // A point on the plane's normal through the origin, 10 units behind it.
                let behind: [f32; 3] = std::array::from_fn(|k| [a, b, c][k] * (d - 10.0));
                let wet = ce_underwater(&assembly, reference, behind);
                let lifted: [f32; 3] = std::array::from_fn(|k| behind[k] + [a, b, c][k] * 100.0);
                let dry = ce_underwater(&assembly, reference, lifted);
                println!("b30 cluster {index}: under water {wet}, lifted {dry}, current {}", ce_in_current(&assembly, reference, behind));
                assert!(wet, "behind the water plane is under water");
                assert!(!dry, "control: in front of it is not");
                checked += 1;
            }
        }
        assert!(checked > 0, "b30 has clusters cut by a water plane");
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

    /// Halo 2 (H2-FX-AUDIT): 03a's `e2_hunter_smoke` (a
    /// `pelican_crash_smoke_medium` scenery flagged `not automatically`,
    /// which the game's load does not create: 0xA69800 →
    /// `sub_A6B4B0(.., 0)`) is in the level's objects but starts no smoke at
    /// rest. Control: the same definition placed at load (four more in 03a)
    /// still smokes. The level is made with Sapien's `not automatically`
    /// option (the only load that holds such objects).
    #[test]
    fn halo2_script_created_objects_start_no_effects_at_rest() {
        let Some((_, source)) = kit_level(GameId::Halo2, "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa") else { return };
        let level = {
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let options = CreationOptions { not_automatically: true, ..CreationOptions::default() };
            level_load(&mut provider, "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa", None, &options).expect("03a loads")
        };
        let sets = EffectSceneryLoader::new(&source, GameId::Halo2).sets(&level, STILL_TIME, None);
        let started: Vec<u32> = sets.iter().filter_map(|set| set.object).collect();
        let object_of = |placement: usize| level.objects.iter().position(|o| o.placement as usize == placement).map(|i| i as u32);
        let placement = level.scenario.object_names.iter().find(|n| n.name == "e2_hunter_smoke").and_then(|n| n.placement).expect("03a names it") as usize;
        assert!(level.scenario.placements[placement].flags.not_automatically, "e2_hunter_smoke waits for its script");
        let object = object_of(placement).expect("the level's objects hold it");
        assert!(!started.contains(&object), "e2_hunter_smoke starts no smoke at rest");
        let smoke = |p: &Placement| p.definition.as_ref().is_some_and(|d| d.path.eq_ignore_ascii_case("effects\\scenarios\\solo\\earthcity\\pelican_crash_smoke_medium"));
        let placed: Vec<u32> = level.scenario.placements.iter().enumerate().filter(|(_, p)| smoke(p) && !p.flags.not_automatically).filter_map(|(i, _)| object_of(i)).collect();
        println!("03a: {} sets; pelican smoke placed at load: {placed:?}, waiting: {object}", sets.len());
        assert!(!placed.is_empty(), "03a places the smoke at load");
        assert!(placed.iter().all(|object| started.contains(object)), "the smoke placed at load still smokes");
    }

    /// Halo 2 (H2-FX-AUDIT): an attached effect starts at rest when its
    /// named scale reads active (`sub_7D2530` → `object_get_function_value`):
    /// 06a's covenant watchtowers start their `antigravity_particles`
    /// (scale `power`, a device's 1 at rest). Control: plasma pistols placed
    /// at load start no `charging_bolt` (scale `primary_charged`, 0 at rest).
    #[test]
    fn halo2_attachments_start_by_their_scale_at_rest() {
        let scenario = "scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls";
        let Some((first, _)) = kit_level(GameId::Halo2, scenario) else { return };
        // The watchtowers stand in a later BSP than the initial one: the
        // first BSP whose objects hold one.
        let holds = |level: &Level| level.objects.iter().any(|o| level.scenario.placements.get(o.placement as usize).and_then(|p| p.definition.as_ref()).is_some_and(|d| d.path.ends_with("cov_watchtower_base")));
        let (level, source) = (0..first.scenario.bsps.len())
            .filter_map(|bsp| kit_level_in(GameId::Halo2, scenario, Some(blam_sim::scenario::scenario_zone_sets::BspSelection::SingleBsp(bsp as u8))))
            .find(|(level, _)| holds(level))
            .expect("some BSP of 06a holds the watchtowers");
        let sets = EffectSceneryLoader::new(&source, GameId::Halo2).sets(&level, STILL_TIME, None);
        let started: Vec<u32> = sets.iter().filter_map(|set| set.object).collect();
        let of = |level: &Level, needle: &str| -> Vec<u32> {
            level.objects.iter().enumerate()
                .filter(|(_, o)| level.scenario.placements.get(o.placement as usize).and_then(|p| p.definition.as_ref()).is_some_and(|d| d.path.ends_with(needle)))
                .map(|(i, _)| i as u32)
                .collect()
        };
        let towers = of(&level, "cov_watchtower_base");
        println!("06a: {} sets; towers {towers:?}", sets.len());
        assert!(!towers.is_empty() && towers.iter().all(|t| started.contains(t)), "every watchtower starts its antigravity particles");
        // Control, in the initial BSP: plasma pistols placed at load.
        let first_sets = EffectSceneryLoader::new(&source, GameId::Halo2).sets(&first, STILL_TIME, None);
        let first_started: Vec<u32> = first_sets.iter().filter_map(|set| set.object).collect();
        let pistols = of(&first, "plasma_pistol");
        println!("plasma pistols {pistols:?}");
        assert!(!pistols.is_empty(), "06a places plasma pistols at load");
        assert!(pistols.iter().all(|p| !first_started.contains(p)), "control: no pistol is charging at rest");
    }

    /// H2-FX-AUDIT: a Halo 2 media plane is met where the ray crosses it,
    /// at `−d / s`, its normal facing the start; a cluster's fog plane is
    /// media only when its planar fog names a global material. Controls: a
    /// ray that stays on one side, or ends short of the plane, meets nothing;
    /// a fog plane whose fog names no material is no media.
    #[test]
    fn halo2_media_planes_meet_rays_that_cross_them() {
        use blam_sim::scenario::scenario_fog_halo2::{ClusterFog, FogPlane, Halo2FogBsp, Halo2FogLevel, PlanarFog};
        let water = [0.0, 0.0, 1.0, 2.0];
        let (t, normal) = plane_crossing(water, [0.0, 0.0, 3.0], [0.0, 0.0, -2.0]).expect("crosses from above");
        assert!((t - 0.5).abs() < 1e-6 && normal == [0.0, 0.0, 1.0]);
        let (_, below) = plane_crossing(water, [0.0, 0.0, 1.0], [0.0, 0.0, 2.0]).expect("crosses from below");
        assert_eq!(below, [0.0, 0.0, -1.0], "the normal faces the start");
        assert!(plane_crossing(water, [0.0, 0.0, 3.0], [0.0, 0.0, -0.5]).is_none(), "control: ends short");
        assert!(plane_crossing(water, [0.0, 0.0, 3.0], [1.0, 0.0, 0.0]).is_none(), "control: stays above");
        let tag = |path: &str| PlanarFog { tag: blam_sim::tag_files::TagRef { group: "planar_fog".to_owned(), path: path.to_owned() }, ..PlanarFog::default() };
        let level = Halo2FogLevel {
            planar_palette: vec![Some(tag("fog\\pool")), Some(tag("fog\\mist"))],
            bsps: vec![Halo2FogBsp {
                index: 0,
                clusters: vec![
                    ClusterFog { planar_fog_designator: 0x80u8 as i8, ..ClusterFog::default() },
                    ClusterFog { planar_fog_designator: 0x81u8 as i8, ..ClusterFog::default() },
                    ClusterFog { planar_fog_designator: 0, ..ClusterFog::default() },
                ],
                fog_planes: vec![
                    FogPlane { planar_fog: 0, plane: blam_tags::math::RealPlane3d { i: 0.0, j: 0.0, k: 1.0, d: 2.0 } },
                    FogPlane { planar_fog: 1, plane: blam_tags::math::RealPlane3d { i: 0.0, j: 0.0, k: 1.0, d: 5.0 } },
                ],
                ..Halo2FogBsp::default()
            }],
            ..Halo2FogLevel::default()
        };
        let media = h2_media_planes(&level, |path| path == "fog\\pool");
        assert_eq!(media.planes.get(&(0, 0)), Some(&[0.0, 0.0, 1.0, 2.0]));
        assert!(!media.planes.contains_key(&(0, 1)), "control: a fog naming no material");
        assert!(!media.planes.contains_key(&(0, 2)), "control: a cluster's palette fog, not a plane");
    }

    /// Halo CE: a10's cryotube steam (`cryotube_1_steam_1`..`_2_steam_2`,
    /// `steam jets` scenery flagged `not placed / automatically`, created by
    /// `help_a10.hsc` while a pod opens) is in the level's objects (Sapien
    /// creates it) but starts no effect at rest: the game does not create
    /// it at load. Control: a `steam jets` placement the game places at
    /// load still runs its particle system.
    #[test]
    fn ce_script_created_objects_start_no_effects_at_rest() {
        let Some((level, source)) = kit_level(GameId::HaloCe, "levels\\a10\\a10") else { return };
        let sets = EffectSceneryLoader::new(&source, GameId::HaloCe).ce_sets(&level, STILL_TIME, None);
        let started: Vec<u32> = sets.iter().filter_map(|set| set.object).collect();
        let object_of = |placement: usize| level.objects.iter().position(|o| o.placement as usize == placement).map(|i| i as u32);
        let named = |name: &str| {
            let placement = level.scenario.object_names.iter().find(|n| n.name == name).and_then(|n| n.placement).expect("a10 names it") as usize;
            (placement, object_of(placement).expect("Sapien creates every placement"))
        };
        for name in ["cryotube_1_steam_1", "cryotube_1_steam_2", "cryotube_2_steam_1", "cryotube_2_steam_2"] {
            let (placement, object) = named(name);
            assert!(level.scenario.placements[placement].flags.not_automatically, "{name} waits for its script");
            assert!(!started.contains(&object), "{name} starts no steam at rest");
        }
        // Control: the same steam jets definition, placed at load.
        let steam = |p: &Placement| p.definition.as_ref().is_some_and(|d| d.path.eq_ignore_ascii_case("scenery\\emitters\\steam jets\\steam jets"));
        let placed: Vec<u32> = level.scenario.placements.iter().enumerate().filter(|(_, p)| steam(p) && !p.flags.not_automatically).filter_map(|(i, _)| object_of(i)).collect();
        println!("a10: {} sets; steam jets placed at load: {placed:?}", sets.len());
        assert!(!placed.is_empty(), "a10 places steam jets at load");
        assert!(placed.iter().all(|object| started.contains(object)), "steam jets placed at load still steam");
        // The rule alone: every game (Halo 2 traced by H2-FX-AUDIT).
        let mut waiting = level.scenario.placements[named("cryotube_1_steam_1").0].clone();
        for game in [GameId::HaloCe, GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4] {
            assert!(!runs_at_rest(game, &waiting), "{game:?}");
        }
        waiting.flags.not_automatically = false;
        assert!(runs_at_rest(GameId::HaloCe, &waiting) && runs_at_rest(GameId::HaloReach, &waiting), "control: placed at load");
    }

    /// Halo CE: a layer sized at the still holds its sets run on the clock.
    /// Every sprite a set draws seconds later, from the still's views and
    /// from a turned one, has a part, and no part is fed more corners than
    /// its instance draws. Control: the same check counts a sprite whose
    /// part is taken away as dropped.
    #[test]
    fn ce_effect_scenery_parts_hold_the_running_sets() {
        let Some((_, _, sets, _)) = ce_level_with_sets(STILL_TIME) else { return };
        let origins: Vec<[f32; 3]> = sets.iter().map(CeScenerySet::origin).collect();
        let mut scene = Scene::default();
        let load_view = behind(origins[0]).view([1280, 720]);
        let layer = CeSceneryLayer::attach(sets, &mut scene, &load_view, None);
        let feed = layer.feed.clone().expect("a feed");
        // Each part's instance capacity, by part index.
        let capacity_of = |part: usize| -> usize {
            let parts = feed.state.lock().unwrap().parts.clone();
            let Some(set) = parts.iter().find(|entry| *entry.1 == part).map(|entry| entry.0.0) else { return 0 };
            // A set's instances are its parts in part order.
            let ordinal = parts.iter().filter(|entry| entry.0.0 == set && *entry.1 < part).count();
            layer.instances_of(set).get(ordinal).map_or(0, |&i| scene.meshes[scene.instances[i as usize].mesh.0 as usize].desc.parts.first().map_or(0, |p| p.index_count as usize))
        };
        let check = |parts: &HashMap<(usize, CePartKey), usize>, state: &mut CeFeedState, view: &View| -> (usize, usize, Vec<usize>) {
            let (mut drawn, mut dropped) = (0usize, 0usize);
            // By part index (the control's map lacks one, so size by the largest).
            let mut fed = vec![0usize; parts.values().max().map_or(0, |&most| most + 1)];
            for (set, scenery) in state.sets.iter_mut().enumerate() {
                for quad in scenery.quads(view) {
                    drawn += 1;
                    match parts.get(&(set, quad.key)) {
                        Some(&part) => fed[part] += quad.corners.len(),
                        None => dropped += 1,
                    }
                }
            }
            (drawn, dropped, fed)
        };
        feed.advance_to(STILL_TIME + 5.0);
        let mut total = 0usize;
        for (k, origin) in origins.iter().enumerate().take(8) {
            for view in [behind(*origin).view([1280, 720]), FreeCamera { yaw: 2.0, ..behind(*origin) }.view([1280, 720])] {
                let mut state = feed.state.lock().unwrap();
                let parts = state.parts.clone();
                let (drawn, dropped, fed) = check(&parts, &mut state, &view);
                drop(state);
                total += drawn;
                assert_eq!(dropped, 0, "set {k}: {dropped} of {drawn} sprites have no part");
                for (part, &corners) in fed.iter().enumerate() {
                    let room = capacity_of(part);
                    assert!(corners <= room, "part {part}: fed {corners} corners, draws {room}");
                }
                // Control: without one of the parts it drew, its sprites are counted dropped.
                if let Some(key) = parts.iter().find(|entry| fed.get(*entry.1).is_some_and(|&c| c > 0)).map(|entry| *entry.0) {
                    let mut fewer = parts.clone();
                    fewer.remove(&key);
                    let mut state = feed.state.lock().unwrap();
                    let (_, dropped, _) = check(&fewer, &mut state, &view);
                    assert!(dropped > 0, "control: a missing part drops its sprites");
                }
            }
        }
        println!("Halo CE: {total} sprites five seconds on, every one in a part with room");
        assert!(total > 0, "the sets draw five seconds on");
    }

    /// CE-FX-AUDIT: a particle system's draws are each a batch of their own
    /// (`particle_system_render`), so within its group the farther draw's
    /// quads come first, whatever order the system made them in. Control: a
    /// group that is its own batch (an effect's particles of a definition,
    /// `render_particles`) keeps its order.
    #[test]
    fn a_systems_farther_draw_comes_first_in_its_group() {
        use crate::app::model_preview::materials::TextureImage;
        let image = Arc::new(Image::Flat(TextureImage { rgba: Arc::new(vec![255; 4].into()), width: 1, height: 1, repeat_x: true, repeat_y: true, scale: [1.0; 2] }));
        let view = behind([0.0, 0.0, 0.0]).view([640, 360]);
        // `behind` looks along +x: x is the distance.
        let quad = |group: (u8, usize, usize, usize), batch: usize, x: f32| {
            let corners = [[x, -1.0, -1.0, 0.0, 0.0], [x, 1.0, -1.0, 1.0, 0.0], [x, -1.0, 1.0, 0.0, 1.0], [x, 1.0, 1.0, 1.0, 1.0]];
            let sprite = effect_sprite(Arc::clone(&image), FramebufferBlend::Add, false, None, [[1.0; 4]; 4], corners);
            let key = CePartKey { image: 0, blend: 3, sort_bias: false, nonlinear: false, mode: 0, second: 0, group };
            CeQuad { key, image: Arc::clone(&image), blend: FramebufferBlend::Add, corners: [ParticleCorner::default(); 6], secondary: false, sprite, batch }
        };
        let forward = view.forward;
        let along = |x: f32| x * forward[0];
        let system = (GROUP_SYSTEM, 0, 0, 0);
        let particles = (GROUP_PARTICLE, 7, 0, 0);
        let mut quads = vec![quad(system, 1, 5.0), quad(particles, 0, 5.0), quad(system, 2, 20.0), quad(particles, 0, 20.0)];
        ce_order_batches(&mut quads, &view);
        let order: Vec<((u8, usize, usize, usize), f32)> = quads.iter().map(|q| (q.key.group, q.sprite.corners[0][0])).collect();
        println!("{order:?} (forward {forward:?})");
        let (near, far) = if along(20.0) > along(5.0) { (5.0, 20.0) } else { (20.0, 5.0) };
        assert_eq!(order[..2], [(system, far), (system, near)], "the system's farther draw first");
        assert_eq!(order[2..], [(particles, 5.0), (particles, 20.0)], "control: a group that is its batch keeps its order");
    }

    /// CE-FX-AUDIT: a Halo CE part sorts from its group's centroid (the
    /// game's `ce_groups` key, `build_sprites_end`), not its own: every part
    /// of one group answers the mean of all the group's strip corners in
    /// the view, worked out here from the set's sprites. Control: parts of
    /// different groups answer different points.
    #[test]
    fn ce_parts_sort_from_their_groups_centroid() {
        let Some((_, _, sets, _)) = ce_level_with_sets(STILL_TIME) else { return };
        let origins: Vec<[f32; 3]> = sets.iter().map(CeScenerySet::origin).collect();
        let mut scene = Scene::default();
        let view = behind(origins[0]).view([1280, 720]);
        let layer = CeSceneryLayer::attach(sets, &mut scene, &view, None);
        let feed = layer.feed.expect("a feed");
        let parts = feed.state.lock().unwrap().parts.clone();
        // The feed's own records for the view, summed per group (six records
        // a sprite: strip corners 0, 1, 2 then 2, 1, 3).
        let any = *parts.values().next().expect("a part");
        let _ = feed.sort_point(any, &view);
        #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
        let mut expected: HashMap<(usize, (u8, usize, usize, usize)), ([f64; 3], usize)> = HashMap::new();
        {
            let state = feed.state.lock().unwrap();
            let float = |bytes: &[u8], at: usize| f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
            for (&(set, key), &part) in &parts {
                let bytes = &state.data[part].bytes;
                let sprite_bytes = 6 * crate::app::model_preview::next::games::halo_ce::object_sprites::RECORD_FLOATS * 4;
                let sum = expected.entry((set, key.group)).or_insert(([0.0; 3], 0));
                for sprite in 0..bytes.len() / sprite_bytes {
                    for record in [0usize, 1, 2, 5] {
                        let at = sprite * sprite_bytes + record * crate::app::model_preview::next::games::halo_ce::object_sprites::RECORD_FLOATS * 4;
                        (0..3).for_each(|k| sum.0[k] += f64::from(float(bytes, at + 4 * k)));
                        sum.1 += 1;
                    }
                }
            }
        }
        #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
        let mut points: Vec<((usize, (u8, usize, usize, usize)), [f32; 3])> = Vec::new();
        for (&(set, key), &part) in &parts {
            let Some(point) = feed.sort_point(part, &view) else { continue };
            let (sum, count) = expected[&(set, key.group)];
            if count == 0 {
                continue;
            }
            let mean = sum.map(|v| (v / count as f64) as f32);
            assert!((0..3).all(|k| (point[k] - mean[k]).abs() < 1e-3), "part {part}: {point:?}, its group's mean {mean:?}");
            points.push(((set, key.group), point));
        }
        assert!(!points.is_empty(), "some part sorts from its group");
        let distinct: std::collections::HashSet<[u32; 3]> = points.iter().map(|(_, p)| p.map(f32::to_bits)).collect();
        let groups: std::collections::HashSet<(usize, (u8, usize, usize, usize))> = points.iter().map(|(g, _)| *g).collect();
        println!("{} parts in {} groups at {} points", points.len(), groups.len(), distinct.len());
        assert!(groups.len() < 2 || distinct.len() > 1, "control: different groups sort from different points");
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
        let layer = CeSceneryLayer::attach(sets, &mut scene, &load_view, None);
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

    /// With `BLAM_TEST_H3EK` (PROJ, issue 9): riverworld's tower pulses
    /// (`tower_pulse.scenery`, its looping effect's `firing` event makes
    /// `tower_pulse.projectile` at 30 world units a second up from the null
    /// model's `marker`) fire projectiles whose own effect's contrails and
    /// light volume fly with them: two seconds in, each is 60 up; past the
    /// 300 range (ten seconds) it is gone. Control: the same parts draw at
    /// two seconds and not at eleven, and the old compose made no contrail
    /// part at all.
    #[test]
    fn halo3_riverworld_tower_pulses_fire_to_the_sky() {
        use crate::app::model_preview::gen3::probe::H3_RENDER_EXPOSURE;
        use crate::app::model_preview::next::games::halo3::level_volumes::LevelPart;
        use crate::app::model_preview::next::level::halo3_compose::HALO3_EFFECT_OBJECTS;
        let Some((level, source)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3).with_objects(HALO3_EFFECT_OBJECTS);
        let parts = loader.effect_parts(&level, STILL_TIME);
        let contrails: Vec<_> = parts.iter().filter_map(|(_, part)| match part { LevelPart::Contrail(contrail) => Some(contrail), _ => None }).collect();
        let flying: Vec<_> = parts.iter().filter_map(|(_, part)| match part { LevelPart::Volume(volume) if volume.flights.is_some() => Some(volume), _ => None }).collect();
        println!("riverworld: {} contrails and {} volumes on projectiles", contrails.len(), flying.len());
        for note in loader.notes.iter().filter(|note| note.contains("projectile") || note.contains("tower_pulse")) {
            println!("  note: {note}");
        }
        assert!(contrails.len() >= 2 && flying.len() >= 2, "both towers' projectiles carry contrails and a volume");
        let exposure = [H3_RENDER_EXPOSURE; 2];
        for contrail in &contrails {
            let start = contrail.flights.origin();
            let alive = contrail.flights.alive_at(2.0);
            assert_eq!(alive.len(), 1, "one projectile in flight two seconds in");
            let place = [alive[0].1[9], alive[0].1[10], alive[0].1[11]];
            println!("  fired from {start:?}, at 2 s {place:?}");
            assert!((place[0] - start[0]).abs() < 1e-2 && (place[1] - start[1]).abs() < 1e-2, "straight up");
            assert!((place[2] - start[2] - 60.0).abs() < 1.0, "30 a second for two seconds");
            assert!(contrail.flights.alive_at(11.0).is_empty(), "detonated at its 300 range");
            let view = behind([start[0], start[1], start[2] + 55.0]).view([640, 360]);
            let drawn = contrail.corners(&view, None, exposure, 2.0);
            println!("  contrail corners at 2 s: {}, z {:?}", drawn.len(), drawn.iter().map(|c| c.place[2]).fold((f32::MAX, f32::MIN), |(lo, hi), z| (lo.min(z), hi.max(z))));
            assert!(!drawn.is_empty(), "the contrail draws two seconds in");
            // Its profiles live 1.25 s (1.5 s for the second) behind a
            // projectile 60 up: from some 20 up to the projectile.
            assert!(drawn.iter().all(|corner| (start[2] + 15.0..start[2] + 65.0).contains(&corner.place[2])), "it trails the projectile, high up");
            // Its last profiles outlive it by their lifespan (1.25 s, 1.5 s):
            // gone by 12 s.
            assert!(contrail.corners(&view, None, exposure, 12.0).is_empty(), "control: nothing once its profiles are gone");
        }
        // The smoke (`projectile.effect`'s world particle system, 60 a
        // second, living a quarter to a whole second) rides the flight: at
        // 4 s, the projectile 120 up, it trails within some 30 below it;
        // control: at 15 s, five seconds after it is gone, none is left.
        let mut sets: Vec<_> = loader.sets(&level, STILL_TIME, None).into_iter().filter(|set| set.name.contains("projectile")).collect();
        println!("  {} projectile particle sets", sets.len());
        assert!(sets.len() >= 2, "each tower's projectile part has its smoke");
        let mut smoked = 0;
        for set in &mut sets {
            let start = set.origin();
            let frame = view_frame_of(&behind([start[0], start[1], start[2] + 110.0]).view([640, 360]));
            set.advance_still(4.0);
            let corners: Vec<_> = set.quads(&frame).into_iter().flat_map(|quads| quads.corners).collect();
            let low = corners.iter().map(|corner| corner.place[2]).fold(f32::MAX, f32::min);
            println!("  {}: {} corners at 4 s, lowest {low}", set.name, corners.len());
            if !corners.is_empty() {
                smoked += 1;
                assert!(low > start[2] + 80.0, "the smoke rides the projectile, high up");
            }
            set.advance_still(15.0);
            assert!(set.quads(&frame).iter().all(|quads| quads.corners.is_empty()), "control: none after it is gone");
        }
        assert!(smoked >= 2, "both towers' projectiles smoke");
        // The flare (`projectile.lens_flare`) rides each projectile: at
        // moment 47.8 (the level clock is the still's 2 s plus the moment:
        // 49.8, 0.8 s after the second firing) its quad's motion puts it 24
        // up, scaled by its effect's falloff; past the range it is nowhere.
        // Control: the source's own place is the tower's, where the static
        // rig would have drawn it.
        let definitions = crate::core::bundled::locate_definitions_root();
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let parts = loader.projectile_flares(&level, STILL_TIME);
        let mut flares = crate::app::model_preview::next::games::halo3::flares::Halo3Flares::default();
        let moving = crate::app::model_preview::next::games::halo3::flares::add_projectile_flares(&mut flares, &parts, &mut provider);
        println!("  {} projectile flare parts, {} moving flares", parts.len(), moving.len());
        assert!(parts.len() >= 2 && !moving.is_empty(), "both towers' projectiles carry their flare");
        let mut placed = 0;
        for (source, motion) in &moving {
            let start = flares.sources[*source as usize].position;
            if let Some(at) = motion.transform_at(47.8) {
                placed += 1;
                println!("  flare {source} at moment 47.8: {:?}", [at[9], at[10], at[11]]);
                assert!((at[11] - start[2] - 24.0).abs() < 1.0, "24 up with its projectile");
            }
            assert!(motion.transform_at(58.5).is_none(), "nowhere once its projectile is gone");
        }
        assert!(placed >= 2, "each tower's second projectile shows its flare");
        // The volume's `length` reads `light volume lifespan`, a state
        // tool.exe's enum no longer has: the layout's enum fixup (MCC tool.exe
        // 0x140B1C2A0) maps it by name to 0, `profile position`, which
        // `c_light_volume_definition::postprocess` (0x140A80410) forbids for
        // `length` and sets invalid (0), where its curve is 0. So it draws no
        // profile; it is checked only to be where its projectile is.
        for volume in &flying {
            let start = volume.origin();
            let view = behind([start[0], start[1], start[2] + 60.0]).view([640, 360]);
            let corners = volume.corners(&view, None, exposure, 2.0);
            println!("  volume corners at 2 s: {}", corners.len());
            assert!(corners.iter().all(|corner| corner.place[2] > start[2] + 40.0), "the volume flies with it");
            assert!(volume.corners(&view, None, exposure, 11.0).is_empty(), "control: no volume once it is gone");
        }
    }

    /// With `BLAM_TEST_H3EK` (FX-AUDIT): guardian's started attachments carry
    /// light volumes (the man cannons', holy light's and minilift's `ltvl`
    /// parts, which `event_generate_part` makes and the compose once left
    /// out), and some draw from a camera behind them at the view's
    /// `V_ILLUM_EXPOSURE`. Control: at twice the exposure their colour
    /// doubles and their alpha holds, so the colour is the exposed one.
    #[test]
    fn halo3_guardian_attachments_carry_their_light_volumes() {
        use crate::app::model_preview::gen3::probe::H3_RENDER_EXPOSURE;
        use crate::app::model_preview::next::games::halo3::level_volumes::LevelPart;
        use crate::app::model_preview::next::level::halo3_compose::HALO3_EFFECT_OBJECTS;
        let Some((level, source)) = kit_level(GameId::Halo3, "levels\\multi\\guardian\\guardian") else { return };
        let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3).with_objects(HALO3_EFFECT_OBJECTS);
        let parts = loader.effect_parts(&level, STILL_TIME);
        let volumes: Vec<_> = parts.iter().filter_map(|(_, part)| match part { LevelPart::Volume(volume) => Some(volume), _ => None }).collect();
        println!("guardian: {} effect parts, {} light volumes", parts.len(), volumes.len());
        assert!(!volumes.is_empty(), "guardian's lifts and man cannons start light volumes");
        let mut drawn = 0;
        for volume in &volumes {
            let view = behind(volume.origin()).view([640, 360]);
            let once = volume.corners(&view, None, [H3_RENDER_EXPOSURE; 2], STILL_TIME);
            if once.is_empty() {
                continue;
            }
            drawn += 1;
            let twice = volume.corners(&view, None, [H3_RENDER_EXPOSURE, 2.0 * H3_RENDER_EXPOSURE], STILL_TIME);
            assert_eq!(once.len(), twice.len());
            for (a, b) in once.iter().zip(&twice) {
                assert_eq!(a.place, b.place);
                assert!((b.color[0] - 2.0 * a.color[0]).abs() <= 1e-4 * a.color[0].abs().max(1.0), "the colour doubles");
                assert_eq!(a.color[3], b.color[3], "the alpha holds");
            }
        }
        assert!(drawn > 0, "some volume draws from behind it");
    }

    /// Avalanche's man cannon effect scenery (`av_mancannon`, every one
    /// placed rolled about π and yawed along its cannon): its effect's one
    /// location is `up`, a world vector at the object's origin
    /// (`effect_new_looping`, halo3.dll 0x18014D0B8), whose frame
    /// `effect_marker_list_get_marker` (0x18014FE30) builds in the object's
    /// space: forward the world's up, up `perpendicular3d` of it there, which
    /// the roll and yaw make horizontal along the cannon. Each light volume
    /// (its part pitched 65°) starts at its placement and runs out of its
    /// cannon's mouth: 0.42 up, the rest away from the nearest man cannon
    /// machine (the barrel). Its systems face the world's up. Controls: the
    /// volumes as loaded, carried by their placements' turn, run elsewhere,
    /// and the systems as loaded face down.
    #[test]
    fn halo3_avalanche_man_cannon_effects_run_out_of_their_cannons() {
        use crate::app::model_preview::next::effects::systems::view_frame_of;
        use crate::app::model_preview::next::games::halo3::level_volumes::{LevelPart, LevelVolume};
        use crate::app::model_preview::next::level::halo3_compose::HALO3_EFFECT_OBJECTS;
        let Some((level, source)) = kit_level(GameId::Halo3, "levels\\multi\\s3d_avalanche\\s3d_avalanche") else { return };
        let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3).with_objects(HALO3_EFFECT_OBJECTS);
        let path = "levels\\multi\\s3d_avalanche\\fx\\mancannon\\av_mancannon";
        let pitch = 65f32.to_radians();
        let machines: Vec<[f32; 3]> = level.scenario.placements.iter()
            .filter(|placement| placement.definition.as_ref().is_some_and(|d| d.path.contains("avalanche_man_cannon_0")))
            .map(|placement| [placement.position.x, placement.position.y, placement.position.z])
            .collect();
        assert_eq!(machines.len(), 8, "the eight man cannon machines (the crates named for other levels' cannons are not)");
        let direction = |volume: &LevelVolume| {
            let view = behind(volume.origin()).view([640, 360]);
            let local = local_frame(&volume.to_world, &view_frame_of(&view));
            let layout = volume.at.layout(volume.values.as_deref(), None, &local, STILL_TIME, 0.0).expect("the volume draws");
            normalize(transform_vector(&volume.to_world, layout.direction))
        };
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let loaded = loader.definition(path, "effect_scenery").expect("av_mancannon loads");
        let parts = loader.effect_parts(&level, STILL_TIME);
        let mut cannons = 0;
        for (index, part) in &parts {
            let LevelPart::Volume(volume) = part else { continue };
            let placement = &level.scenario.placements[level.objects[*index].placement as usize];
            if !placement.definition.as_ref().is_some_and(|definition| definition.path.eq_ignore_ascii_case(path)) {
                continue;
            }
            cannons += 1;
            let p = placement.position;
            let origin = volume.origin();
            assert!((0..3).all(|k| (origin[k] - [p.x, p.y, p.z][k]).abs() < 1e-3), "at the object's origin: {origin:?}");
            let distance = |m: &[f32; 3]| (m[0] - p.x).powi(2) + (m[1] - p.y).powi(2);
            let barrel = machines.iter().min_by(|a, b| distance(a).total_cmp(&distance(b))).expect("a machine");
            let out = normalize([p.x - barrel[0], p.y - barrel[1], 0.0]);
            let expected = [out[0] * pitch.sin(), out[1] * pitch.sin(), pitch.cos()];
            let along = direction(volume);
            assert!(dot(along, expected) > 0.99, "object {index}: {along:?}, not out of the mouth {expected:?}");
            let at = loaded.volumes[0].clone();
            let turned = LevelVolume { at, to_world: volume.to_world, values: volume.values.clone(), time: STILL_TIME, flights: None };
            let as_loaded = direction(&turned);
            assert!(dot(as_loaded, expected) < 0.9, "the control: object {index} turned by its placement points {as_loaded:?}");
        }
        assert_eq!(cannons, 8, "the eight man cannon effects");
        // Its particle systems sit on the same location: forward is the
        // world's up. Control: as loaded, carried by the placement's roll,
        // it would face down.
        let sets = loader.sets(&level, STILL_TIME, None);
        let mut systems = 0;
        for set in sets.iter().filter(|set| set.name.starts_with(path) && !set.name.contains("projectile")) {
            for (system, as_loaded) in set.systems().iter().zip(&loaded.systems) {
                systems += 1;
                let forward = normalize(transform_vector(&set.transform, system.axes[0]));
                assert!(dot(forward, [0.0, 0.0, 1.0]) > 0.999, "{}: forward {forward:?}", set.name);
                let turned = normalize(transform_vector(&set.transform, as_loaded.axes[0]));
                assert!(dot(turned, [0.0, 0.0, 1.0]) < -0.99, "the control: {} as loaded faces {turned:?}", set.name);
            }
        }
        assert_eq!(systems, 8 * loaded.systems.len(), "every cannon's systems");
    }

    /// The one rule for a part that kept the world's axes when its effect was
    /// made (`PartFollow::placed_by`), checked where the placement then lands
    /// it, on a placement turned half a turn about (1, −1, 0), at (10, 20, 30)
    /// and scale 2: its x, y, z go to −y, −x, −z, exactly (a yaw of a
    /// quarter turn and a roll of half, but `euler_basis`'s float sines
    /// leave components of 1e-8 to 1e-15 that `perpendicular3d`, as in the
    /// game, would pick its branch by):
    /// - at the world vector `up`: `effect_marker_list_get_marker` turns it
    ///   into the object's space (−z) and builds up there, `perpendicular3d`
    ///   (0, −1, 0), which the placement takes to the world's +x; a point
    ///   laid out 0.906 along up and 0.423 along forward lands
    ///   (1.812, 0, 0.846) off the origin, scaled;
    /// - `use parent position but world orientation` with an anchor
    ///   (`effect_get_node_matrix`: the node's origin, no turn, scale 1): the
    ///   anchor goes with the placement, the offset from it stays as laid out;
    /// - one without an anchor keeps its place, its directions the world's.
    /// Controls: a part at a marker turns with its object (none); the vector
    /// frame built on the world's axes (up the world's +y) would land the
    /// point at (0, 1.812, 0.846) off; carried as loaded, elsewhere again.
    #[test]
    fn parts_that_keep_the_worlds_axes_land_where_the_game_makes_them() {
        use crate::app::model_preview::common::view::PartFollow;
        let axes = [[0.0, -1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]];
        let to_world = crate::app::model_preview::next::games::halo3::objects::frame(axes, [10.0, 20.0, 30.0], 2.0);
        let turn = PlacementTurn::of(&to_world);
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4);
        let laid_out = [0.0, 0.906, 0.423];
        let up = PartFollow::Vector { direction: [0.0, 0.0, 1.0], up_in_world: false }.placed_by(&turn).expect("a vector part is placed");
        let landed = transform_point(&to_world, up.point(laid_out));
        assert!(near(landed, [11.812, 20.0, 30.846]), "{landed:?}");
        assert!(near(normalize(transform_vector(&to_world, up.direction([0.0, 0.0, 1.0]))), [0.0, 0.0, 1.0]), "forward stays up");
        assert!(near(normalize(transform_vector(&to_world, up.direction([0.0, 1.0, 0.0]))), [1.0, 0.0, 0.0]), "up is the object's");
        assert!(!near(landed, [10.0, 21.812, 30.846]), "the control: a frame on the world's axes lands elsewhere");
        // Halo 4's vectors carry their up from the world (MCC sapien
        // 0x140645570): the frame stays the world's, up +y.
        let world = PartFollow::Vector { direction: [0.0, 0.0, 1.0], up_in_world: true }.placed_by(&turn).expect("placed");
        let landed_h4 = transform_point(&to_world, world.point(laid_out));
        assert!(near(landed_h4, [10.0, 21.812, 30.846]), "{landed_h4:?}");
        let as_loaded = transform_point(&to_world, laid_out);
        assert!(!near(as_loaded, landed), "the control: carried as loaded it lands at {as_loaded:?}");
        let anchor = [1.0, 0.0, 0.0];
        let anchored = PartFollow::World { anchor: Some(anchor) }.placed_by(&turn).expect("world-oriented");
        let origin = transform_point(&to_world, anchor);
        let landed = transform_point(&to_world, anchored.point([1.0, 3.0, 0.0]));
        let offset = [origin[0], origin[1] + 3.0, origin[2]];
        assert!(near(landed, offset), "the anchor's place plus the unturned, unscaled offset: {landed:?}");
        assert!(near(normalize(transform_vector(&to_world, anchored.direction([1.0, 0.0, 0.0]))), [1.0, 0.0, 0.0]), "world axes");
        let loose = PartFollow::World { anchor: None }.placed_by(&turn).expect("world-oriented");
        assert_eq!(loose.point([1.0, 3.0, 0.0]), [1.0, 3.0, 0.0]);
        assert_eq!(PartFollow::Turned.placed_by(&turn), None, "the control: a marker's part turns with its object");
    }

    /// With `BLAM_TEST_HREK` (RH-FX): 45_aftship's man cannons start light
    /// volumes, every one fogging (`fog` `on`), which Reach's level parts
    /// draw from behind at the view's `V_ILLUM_EXPOSURE`; Beaver Creek's
    /// skyward lasers start beams, which draw too. Control: one stop up a
    /// volume's colour grows by `V_ILLUM_EXPOSURE`'s ratio and its alpha
    /// holds, so the colour is the view's exposed one.
    #[test]
    fn reach_level_cannons_and_lasers_draw_their_volumes_and_beams() {
        use crate::app::model_preview::gen3::exposure::stops_alt_exposure;
        use crate::app::model_preview::next::games::halo3::level_volumes::LevelPart;
        use crate::app::model_preview::next::games::reach::level_effects::{ReachLevelParts, VOLUME_RECORD_FLOATS};
        use crate::app::model_preview::next::stages::desc::TargetRef;
        let floats = |data: StorageData| data.bytes.chunks(4).map(|word| f32::from_le_bytes(word.try_into().unwrap())).collect::<Vec<f32>>();
        let Some((level, source)) = kit_level(GameId::HaloReach, "levels\\multi\\45_aftship\\45_aftship") else { return };
        let mut loader = EffectSceneryLoader::new(&source, GameId::HaloReach);
        let parts = loader.effect_parts(&level, STILL_TIME);
        let volumes = parts.iter().filter(|(_, part)| matches!(part, LevelPart::Volume(_))).count();
        println!("45_aftship: {} effect parts, {volumes} light volumes", parts.len());
        assert!(volumes >= 5, "the five man cannons start light volumes");
        // The five cannons (effect scenery, census: seven volumes, every
        // `light_volumes` entry `_0_8_1_1`) fog.
        let mut cannon_volumes = 0;
        for (object, part) in &parts {
            let LevelPart::Volume(volume) = part else { continue };
            let placement = &level.scenario.placements[level.objects[*object].placement as usize];
            let path = placement.definition.as_ref().map_or("", |d| d.path.as_str());
            println!("  volume of {:?} {path}: fog {}", placement.kind, volume.at.definition.fog);
            // A loose weapon is not `turned_on` in Reach (functions'
            // `a_loose_reach_weapon_is_not_turned_on`): the energy sword's
            // `blade_effects` volumes do not start.
            assert_ne!(placement.kind, ObjectType::Weapon, "{path}: a loose weapon's blade is off");
            if placement.kind == ObjectType::EffectScenery && path.contains("cannon") {
                cannon_volumes += 1;
                assert!(volume.at.definition.fog, "{path}: the cannon's volume fogs");
            }
        }
        assert_eq!(cannon_volumes, 7, "the census's seven cannon volumes");
        let origins: Vec<[f32; 3]> = parts.iter().map(|(_, part)| match part { LevelPart::Volume(volume) => volume.origin(), LevelPart::Beam(beam) => beam.origin(), LevelPart::Contrail(contrail) => contrail.origin() }).collect();
        let attached = ReachLevelParts::attach(parts, &mut Scene::default(), 0.0, TargetRef::Frame(0)).expect("the volumes draw");
        assert_eq!(attached.volumes, volumes);
        let ratio = stops_alt_exposure(1.0)[1] / stops_alt_exposure(0.0)[1];
        let mut drawn = 0;
        for (part, origin) in origins.iter().enumerate() {
            let view = behind(*origin).view([640, 360]);
            attached.feed.set_view_terms(0.0, None);
            let once = floats(attached.feed.corners(part, &view));
            attached.feed.set_view_terms(1.0, None);
            let twice = floats(attached.feed.corners(part, &view));
            assert_eq!(once.len(), twice.len());
            for (a, b) in once.chunks(VOLUME_RECORD_FLOATS).zip(twice.chunks(VOLUME_RECORD_FLOATS)) {
                if a[8] <= 0.0 {
                    continue;
                }
                drawn += 1;
                assert_eq!(&a[..3], &b[..3], "the same place");
                assert!((b[8] - ratio * a[8]).abs() <= 1e-4 * a[8].max(1.0), "the colour takes the view's illumination exposure: {} {}", a[8], b[8]);
                assert_eq!(a[11], b[11], "the alpha holds");
            }
        }
        assert!(drawn > 0, "some volume draws from behind it");

        let Some((level, source)) = kit_level(GameId::HaloReach, "levels\\dlc\\cex_beaver_creek\\cex_beaver_creek") else { return };
        let mut loader = EffectSceneryLoader::new(&source, GameId::HaloReach);
        let parts = loader.effect_parts(&level, STILL_TIME);
        let beams: Vec<[f32; 3]> = parts.iter().filter_map(|(_, part)| match part { LevelPart::Beam(beam) => Some(beam.origin()), _ => None }).collect();
        println!("cex_beaver_creek: {} effect parts, {} beams", parts.len(), beams.len());
        assert!(!beams.is_empty(), "the skyward lasers start beams");
        let first_beam = parts.iter().position(|(_, part)| matches!(part, LevelPart::Beam(_))).unwrap();
        let attached = ReachLevelParts::attach(parts, &mut Scene::default(), 0.0, TargetRef::Frame(0)).expect("the beams draw");
        assert_eq!(attached.beams, beams.len());
        let view = behind(beams[0]).view([640, 360]);
        assert!(!attached.feed.corners(first_beam, &view).bytes.is_empty(), "a beam draws from behind it");
        assert!(attached.feed.drawn()[first_beam] > 0);
    }

    /// With `BLAM_TEST_HREK` (RH-FX): ff45_corvette's fires and sparks are all
    /// `not automatically` placed (reach_tag_test 0x140D31560 makes none of
    /// them at load). Loaded with Sapien's option, the objects are made (their
    /// models draw) but start no effect at rest. Control: the same load's
    /// objects placed at load still start theirs.
    #[test]
    fn reach_scripted_placements_start_no_effects_at_rest() {
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let scenario = "levels\\firefight\\ff45_corvette\\ff45_corvette";
        if !tags.join(format!("{}.scenario", scenario.replace('\\', "/"))).exists() {
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::HaloReach, &definitions);
        let options = CreationOptions { not_automatically: true, ..CreationOptions::default() };
        let Ok(level) = level_load(&mut provider, scenario, None, &options) else { panic!("the level loads") };
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::HaloReach);
        let scripted = |index: u32| level.scenario.placements[level.objects[index as usize].placement as usize].flags.not_automatically;
        let made_scripted = level.objects.iter().filter(|o| level.scenario.placements[o.placement as usize].flags.not_automatically).count();
        let mut loader = EffectSceneryLoader::new(&source, GameId::HaloReach);
        let sets = loader.sets(&level, STILL_TIME, None);
        let started: Vec<u32> = sets.iter().filter_map(|set| set.object).collect();
        println!("ff45_corvette with the option: {made_scripted} scripted objects made; {} sets", sets.len());
        assert!(made_scripted > 0, "the option makes the scripted placements (their models draw)");
        assert!(started.iter().all(|&object| !scripted(object)), "a scripted placement starts no effect at rest");
        assert!(!started.is_empty(), "control: objects placed at load still start theirs");
    }

    /// With `BLAM_TEST_HREK` (RH-FX): dlc_invasion's `dlc_invasion_cavefog`
    /// scenery (created at load: placement flags 0; ff20_courtyard's
    /// interpolator is `not automatically` created, and the game makes no
    /// screen effect of it) starts an area screen effect, which Reach's
    /// level samples by the view's distance:
    /// at the effect it moves the composite or the stops from what a view
    /// far outside it gets. Control: two far views agree.
    #[test]
    fn reach_invasion_area_screen_effect_changes_the_view() {
        use crate::app::model_preview::next::games::halo3::level_screen::Halo3LevelScreen;
        use crate::app::model_preview::next::games::reach::level_screen::ReachLevelScreen;
        use crate::app::model_preview::next::games::reach::object_frame::ReachCompositeSettings;
        let Some((level, source)) = kit_level(GameId::HaloReach, "levels\\multi\\dlc\\dlc_invasion\\dlc_invasion") else { return };
        let mut loader = EffectSceneryLoader::new(&source, GameId::HaloReach);
        let placements = loader.screen_effects(&level, STILL_TIME);
        let places: Vec<[f32; 3]> = placements.iter().flat_map(|placement| placement.effects.iter().map(|effect| effect.place())).collect();
        let reaches: Vec<f32> = placements.iter().flat_map(|placement| placement.effects.iter().map(|effect| effect.reach())).collect();
        for effect in placements.iter().flat_map(|placement| placement.effects.iter()) {
            for at in [0.0, 0.5, 1.0, 1.5, STILL_TIME] {
                println!("  timing at {at} s: {:?}", effect.timing_at(at));
            }
        }
        println!("dlc_invasion: {} area screen effects at {places:?}", places.len());
        assert!(!places.is_empty(), "the cave fog starts an area screen effect");
        let screen = ReachLevelScreen::new(Halo3LevelScreen::read(placements, &source, &level.scenario.path).expect("screen effects"), STILL_TIME);
        let seen = |at: [f32; 3]| {
            let settings = screen.settings(&behind(at).view([640, 360]));
            (ReachCompositeSettings::from_screen(&settings), settings.stops())
        };
        let far = seen([1.0e4, 1.0e4, 1.0e4]);
        assert_eq!(far, seen([-1.0e4, 1.0e4, 1.0e4]), "control: far views agree");
        // What each place shows from behind it and from its centre, and
        // the definitions' reach and timing, for a failure to say which
        // falloff (distance or lifetime) left the view as it was.
        for (&at, reach) in places.iter().zip(&reaches) {
            let inside = screen.settings(&FreeCamera { position: RealPoint3d { x: at[0], y: at[1], z: at[2] }, ..behind(at) }.view([640, 360]));
            println!("  effect at {at:?}: reach {reach}; behind {:?}; inside stops {} ({:?})", seen(at), inside.stops(), ReachCompositeSettings::from_screen(&inside));
        }
        println!("  far {far:?}");
        assert!(places.iter().any(|&at| seen(at) != far), "at the effect the view changes");
    }

    /// With `BLAM_TEST_H4EK` (RH-FX): ff87_chopperbowl's Covenant watchtowers
    /// start their grav lifts' light volumes, drawn through the volume's
    /// Halo 4 material (every one has one), each worked out in the world:
    /// a profile stands within its lift's reach of the watchtower. Control:
    /// the same draw in the object's own space stands by that space's
    /// origin, elsewhere.
    #[test]
    fn halo4_watchtower_lifts_start_material_light_volumes() {
        use crate::app::model_preview::next::games::halo3::level_volumes::LevelPart;
        use crate::app::model_preview::next::games::halo4::level_strips::{H4LevelStrip, H4PlacedStrip};
        let Some((level, source)) = kit_level(GameId::Halo4, "levels\\firefight\\ff87_chopperbowl\\ff87_chopperbowl") else { return };
        let mut loader = EffectSceneryLoader::new(&source, GameId::Halo4);
        let parts = loader.effect_parts(&level, STILL_TIME);
        let volumes: Vec<_> = parts
            .into_iter()
            .filter_map(|(_, part)| match part {
                LevelPart::Volume(volume) => Some(volume),
                _ => None,
            })
            .collect();
        println!("ff87_chopperbowl: {} light volumes", volumes.len());
        assert!(volumes.len() >= 4, "the watchtowers' lifts start light volumes");
        assert!(volumes.iter().all(|volume| volume.at.h4_material().is_some()), "each draws through its Halo 4 material");
        let mut drawn = 0;
        for volume in volumes {
            let origin = volume.origin();
            let frame = view_frame_of(&behind(origin).view([640, 360]));
            let placed = H4PlacedStrip { strip: H4LevelStrip::Volume(volume.at.clone()), to_world: volume.to_world, values: volume.values.clone(), time: STILL_TIME };
            let Some(draw) = placed.draw(&frame, STILL_TIME) else { continue };
            drawn += 1;
            let first = [0, 1, 2].map(|at| f32::from_bits(draw.states[0][at]));
            let near = |p: [f32; 3]| (0..3).map(|k| (p[k] - origin[k]).powi(2)).sum::<f32>().sqrt();
            assert!(near(first) < 30.0, "a profile stands by its lift: {first:?} from {origin:?}");
            let local = H4PlacedStrip { to_world: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM, ..placed };
            let at_origin = local.draw(&local_frame(&volume.to_world, &frame), STILL_TIME).expect("the same draw in its own space");
            let own = [0, 1, 2].map(|at| f32::from_bits(at_origin.states[0][at]));
            let from_origin = own.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!(from_origin < 30.0, "in its own space it stands by the object's origin: {own:?}");
            assert!((0..3).any(|k| (own[k] - first[k]).abs() > 1.0), "control: the world place is not the object's own: {own:?} {first:?}");
        }
        assert!(drawn > 0, "some lift's volume draws");
    }

    /// With `BLAM_TEST_H3EK` (FX-AUDIT): a Halo 3 collider's step meets the
    /// level as `update_particles_collider`'s `collision_test_vector` does.
    /// From a metre above each of s3d_turf's respawn points, a step three
    /// units down meets a floor it can stand on, in the set's own space
    /// (placed off the identity); control: the same step pointed up meets
    /// nothing within half a unit.
    #[test]
    fn halo3_colliders_meet_the_level() {
        use crate::app::model_preview::particles::ParticleSurface;
        let Some((level, _source)) = kit_level(GameId::Halo3, "levels\\multi\\s3d_turf\\s3d_turf") else { return };
        let collision = Arc::new(level.collision.clone());
        // A set two units east of the world: its space is the world's moved.
        let to_world = { let mut m = IDENTITY_TRANSFORM; m[9] = 2.0; m };
        let surface = LevelSurface::new(Arc::clone(&collision), level.active, to_world);
        let points: Vec<[f32; 3]> = level.scenario.placements.iter()
            .filter(|p| p.definition.as_ref().is_some_and(|d| d.path.ends_with("respawn_point")))
            .map(|p| [p.position.x - 2.0, p.position.y, p.position.z + 1.0])
            .take(8)
            .collect();
        assert!(!points.is_empty(), "s3d_turf has respawn points");
        let mut floors = 0;
        for from in &points {
            if let Some(hit) = surface.first_hit(*from, [0.0, 0.0, -3.0]) {
                assert!((hit.point[0] - from[0]).abs() < 1e-3, "the hit is in the set's space: {hit:?} from {from:?}");
                assert!(hit.point[2] < from[2] && hit.point[2] > from[2] - 3.0);
                if hit.world_up > 0.8 { floors += 1; }
            }
            assert!(surface.first_hit(*from, [0.0, 0.0, 0.5]).is_none(), "control: nothing above {from:?}");
        }
        assert!(floors * 2 >= points.len(), "most respawn points stand on a floor ({floors} of {})", points.len());
    }

}

/// Halo 2's media (H2-FX-AUDIT): `collision_test_vector` (halo2_tag_test
/// 0x503440, `collisions.cpp` l.865–874) with the media bit takes, for each
/// cluster the ray passes, the cluster's fog plane (its planar fog designator
/// with bit 7 set, `& 0x7F` into the BSP's `fog planes`) where the plane's
/// material is set (`sub_5054F0`: the planar fog's `global material name`
/// found among the globals' materials), and meets it where the ray crosses
/// it: `d = n·p − w` at the start, `s = n·v`, opposite signs and `|s| > |d|`
/// (and `|s| ≥ 1e-4`), at fraction `−d / s`, the normal turned to face the
/// start. The clusters are those of the ray's two ends (a particle's step).
#[derive(Debug, Default)]
pub struct H2Media {
    /// Each media plane, by cluster: `(n, w)` with `n·p = w`.
    pub planes: HashMap<(u8, u16), [f32; 4]>,
}

impl H2Media {
    /// The nearest crossing of the ray from `start` along `along` (the
    /// world), as its point and its normal facing the start.
    pub fn test_vector(&self, collision: &blam_sim::physics::collisions::LevelCollision, active: blam_sim::scenario::scenario_constants::BspMask, start: [f32; 3], along: [f32; 3]) -> Option<([f32; 3], [f32; 3])> {
        let point = |p: [f32; 3]| RealPoint3d { x: p[0], y: p[1], z: p[2] };
        let end: [f32; 3] = std::array::from_fn(|k| start[k] + along[k]);
        let mut best: Option<(f32, [f32; 3], [f32; 3])> = None;
        let mut seen = Vec::new();
        for p in [start, end] {
            let Some(c) = collision.cluster_at(active, point(p)) else { continue };
            if seen.contains(&(c.bsp, c.cluster)) {
                continue;
            }
            seen.push((c.bsp, c.cluster));
            let Some(&[a, b, c3, w]) = self.planes.get(&(c.bsp, c.cluster)) else { continue };
            if let Some((t, normal)) = plane_crossing([a, b, c3, w], start, along)
                && best.is_none_or(|(old, ..)| t < old)
            {
                best = Some((t, std::array::from_fn(|k| start[k] + along[k] * t), normal));
            }
        }
        best.map(|(_, point, normal)| (point, normal))
    }
}

/// `collision_test_vector`'s media plane test (module of [`H2Media`]): the
/// fraction along `along` where the ray from `start` crosses the plane
/// `n·p = w`, and the normal turned toward the start.
pub fn plane_crossing([a, b, c, w]: [f32; 4], start: [f32; 3], along: [f32; 3]) -> Option<(f32, [f32; 3])> {
    let d = a * start[0] + b * start[1] + c * start[2] - w;
    let s = a * along[0] + b * along[1] + c * along[2];
    if (d > 0.0) == (s > 0.0) || s.abs() <= d.abs() || s.abs() < 0.0001 {
        return None;
    }
    let normal = if d < 0.0 { [-a, -b, -c] } else { [a, b, c] };
    Some((-d / s, normal))
}

/// Halo 2's media planes of `fog` (the assembly's), those whose planar fog
/// names a global material in `materials` (`media_of(path)`: whether the
/// planar fog tag at `path` names one).
pub fn h2_media_planes(fog: &blam_sim::scenario::scenario_fog_halo2::Halo2FogLevel, mut media_of: impl FnMut(&str) -> bool) -> H2Media {
    let mut planes = HashMap::new();
    let mut known: HashMap<String, bool> = HashMap::new();
    for bsp in &fog.bsps {
        for (cluster, c) in bsp.clusters.iter().enumerate() {
            let designator = c.planar_fog_designator as u8;
            if designator == 0xFF || designator & 0x80 == 0 {
                continue;
            }
            let Some(plane) = bsp.fog_planes.get(usize::from(designator & 0x7F)) else { continue };
            let Some(planar) = usize::try_from(plane.planar_fog).ok().and_then(|i| fog.planar_palette.get(i)).and_then(Option::as_ref) else { continue };
            let path = planar.tag.path.to_ascii_lowercase();
            let is_media = *known.entry(path.clone()).or_insert_with(|| media_of(&path));
            if is_media {
                let p = &plane.plane;
                planes.insert((bsp.index, cluster as u16), [p.i, p.j, p.k, p.d]);
            }
        }
    }
    H2Media { planes }
}

/// A Halo 2 level's winds (H2-FX-AUDIT, `h2::wind`): each weather palette
/// entry's, and the entry each cluster names (`halo2_cluster_weather`).
#[derive(Debug)]
pub struct H2LevelWind {
    pub wind: crate::app::model_preview::h2::wind::H2Wind,
    pub clusters: HashMap<(u8, u16), usize>,
}
