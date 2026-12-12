//! Particle systems: their parts, the strips they carry, and reading them off an effect.

use crate::app::model_preview::{data::RenderModelPreviewMarker, load::TagReader};
use super::emitter::{Emitter, ParticleTrigger, read_emitter};
use super::look::{ParticleLook, read_look};
use super::rules::{ParticleRules, baked_lod, later_baked_lod, near_fade_range};
use super::sim::{Synchronized, SystemSeeding, location, system_seed_from, system_stream};
use crate::app::model_preview::common::random::Random;
use crate::app::model_preview::common::view::PartFollow;
use super::{
    EffectTimes, Gen3StripAt, MarkerFrame, OpenEffect, ViewFrame, attached, dot, elements,
    for_each_attached_effect, has_flag, has_flag_labelled, part_runs_by, read_carried_strips,
};
use blam_tags::{TagFile, TagStruct};
use std::sync::Arc;

/// A system in an event of an attached effect, at a marker.
#[derive(Debug)]
pub(crate) struct ParticleSystem {
    pub(super) node: usize,
    pub(super) position: [f32; 3],
    pub(super) axes: [[f32; 3]; 3],
    only_under: Option<(String, String)>,
    pub(crate) object: u8,
    pub(super) scale_by: String,
    pub(super) secondary_by: String,
    pub(super) sort_bias: f32,
    /// `coordinate system`: particles left where they were made.
    pub(super) world: bool,
    pub(super) location_seed: f32,
    pub(super) near_range: f32,
    pub(super) near_cutoff: f32,
    /// `far fade range` and `far fade cutoff` as the postprocess leaves
    /// them ([`far_fade`]).
    pub(crate) far_fade: [f32; 2],
    pub(super) times: Arc<EffectTimes>,
    pub(super) event: usize,
    pub(crate) look: Arc<ParticleLook>,
    pub(super) emitters: Vec<Arc<Emitter>>,
    /// What its particles start: how far along the list each system lies.
    pub(super) attached: Vec<(ParticleTrigger, usize)>,
    /// Started by a particle, at the particle: nothing of its own runs it.
    pub(super) child: bool,
    /// How it follows its node: `use parent position but world orientation`
    /// keeps its axes still ([`PartFollow`]).
    pub(super) follow: PartFollow,
    /// Contrails its particles start, each following the particle.
    pub(super) carried: Vec<Arc<Gen3StripAt>>,
    pub(super) hidden: bool,
    pub(super) die_with_effect: bool,
    pub(super) lod: Option<[f32; 4]>,
    /// How its random seeds are drawn.
    pub(super) seeding: SystemSeeding,
    /// Started by `effect_new_weather` ([`Self::weather`]).
    pub(super) weather: bool,
    /// A weather system's tile (`c_particle_emitter_gpu::frame_advance`:
    /// a camera-attached system's particles wrap into the box
    /// `effect_setup_tiling_constants` lays from its `LOD in distance` to
    /// its `LOD out distance`), the two distances as baked.
    pub(super) tile: Option<[f32; 2]>,
    /// `gpu occlusion (weather only)`: a weather system's particles hide
    /// under the geometry seen from above (`c_particle_emitter_gpu::
    /// frame_advance`'s `collision`).
    pub(super) gpu_occlusion: bool,
}

/// A system's `far fade range` and `far fade cutoff` as Halo 4's
/// `c_particle_system_definition::postprocess_block_proc` (X 0x83825B20)
/// leaves them for `SetMaterialRenderState`'s
/// `vsRenderState.fade.farRange_farCutoff`: the range at least 1e-4, a
/// cutoff under 1e-4 taken as 10000 (no fade).
pub(crate) fn far_fade(range: f32, cutoff: f32) -> [f32; 2] {
    const EPSILON: f32 = 0.000_099_999_997;
    [range.max(EPSILON), if cutoff < EPSILON { 10_000.0 } else { cutoff }]
}

/// What a tag's `particle system` holds, wherever it ends up.
#[derive(Clone)]
pub(super) struct ParticleSystemParts {
    /// `don't render system`: it still runs, for what its particles start.
    hidden: bool,
    /// `particles die when effect ends`.
    die_with_effect: bool,
    lod: Option<[f32; 4]>,
    /// Reach's `use synchronized random seed` ([`Synchronized`]).
    synchronized: bool,
    sort_bias: f32,
    world: bool,
    near_range: f32,
    near_cutoff: f32,
    far_fade: [f32; 2],
    /// `gpu occlusion (weather only)` (`_particle_system_gpu_occlusion`, bit 13).
    gpu_occlusion: bool,
    look: Arc<ParticleLook>,
    pub(super) emitters: Vec<Arc<Emitter>>,
}

/// A system's `lod always 1.0`, and what older layouts label it.
const LOD_ALWAYS_ONE: [&str; 3] = [
    "lod always 1.0",
    "ignore lod (render always)",
    "lod always 1",
];

/// A system's `particles freeze when offscreen` (bit 0).
pub(super) const FREEZE_WHEN_OFFSCREEN: &str = "particles freeze when offscreen";

/// A system's `particles die when effect ends`, and its older label.
const DIE_WITH_EFFECT: [&str; 2] = ["particles die when effect ends", "die when orphaned"];

pub(super) fn read_system_parts(
    reader: &TagReader,
    system: TagStruct<'_>,
) -> Option<ParticleSystemParts> {
    let flagged = |wanted: &str| has_flag(system, "flags", wanted);
    if !part_runs_by(system, "environment", "disposition") {
        return None;
    }
    let path = system
        .read_tag_ref_path("particle")
        .filter(|path| !path.is_empty())?;
    let own = ParticleRules::of(reader.source.game()).own_system;
    let (look, emitters): (Arc<ParticleLook>, Vec<_>) = if let Some(own) = own {
        (own.read)(reader, system, &path)?
    } else {
        let look = read_look(reader, &path).map(Arc::new)?;
        let size_scale = system.read_real("size scale").unwrap_or(1.0);
        let read = |emitter: &TagStruct<'_>| {
            read_emitter(reader, *emitter, flagged, &look, size_scale).map(Arc::new)
        };
        let emitters = elements(system, "emitters")
            .iter()
            .filter_map(read)
            .collect();
        (look, emitters)
    };
    if emitters.is_empty() {
        return None;
    }
    let real = |field: &str| system.read_real(field).unwrap_or(0.0);
    let cutoff = if flagged("override near fade (use with caution)") {
        real("near fade override")
    } else {
        real("near fade cutoff")
    };
    Some(ParticleSystemParts {
        hidden: flagged("don't render system"),
        die_with_effect: has_flag_labelled(system, "flags", &DIE_WITH_EFFECT)
            || (reader.rules().particles.orphan_flags
                && flagged(FREEZE_WHEN_OFFSCREEN)),
        lod: {
            let raw = [
                real("LOD in distance"),
                real("LOD out distance"),
                real("LOD feather in delta"),
                real("LOD feather out delta"),
            ];
            let any_camera = system
                .field("camera mode")
                .is_some_and(|field| field.enum_is("independent of camera mode"));
            let mut rates = emitters.iter().map(|emitter| emitter.rate.most());
            if let Some(own) = own {
                Some((own.baked_lod)(raw, any_camera, &mut rates))
            } else if !has_flag_labelled(system, "flags", &LOD_ALWAYS_ONE) {
                Some(if look.later_look {
                    later_baked_lod(raw)
                } else {
                    baked_lod(raw, any_camera, rates)
                })
            } else {
                None
            }
        },
        synchronized: flagged("use synchronized random seed"),
        sort_bias: system.read_int_any("sort bias").unwrap_or(0) as f32,
        world: system.read_enum_option("coordinate system").as_deref() == Some("world"),
        near_range: near_fade_range(look.later_look, real("near fade range")),
        near_cutoff: cutoff,
        far_fade: far_fade(real("far fade range"), real("far fade cutoff")),
        gpu_occlusion: flagged("gpu occlusion (weather only)"),
        look,
        emitters,
    })
}

impl ParticleSystemParts {
    /// With its event's `particles die when effect ends` (event flag bit 1,
    /// `_effect_event_definition_particles_die_when_orphaned_bit`):
    /// `event_create_particle_systems` (Ares `effects.cpp:4619`) passes it to
    /// every system the event makes, which `event_create_particle_system`
    /// sets as the system's die-when-orphaned (`effects.cpp:4720`).
    /// Only where the game's rules say so ([`ParticleRules::orphan_flags`]).
    pub(super) fn dying_with(mut self, reader: &TagReader, event: TagStruct<'_>) -> Self {
        if reader.rules().particles.orphan_flags {
            self.die_with_effect |= has_flag_labelled(event, "flags", &EVENT_DIE_WITH_EFFECT);
        }
        self
    }
}

/// An event's `particles die when effect ends`, and its other label.
const EVENT_DIE_WITH_EFFECT: [&str; 2] = ["particles die when effect ends", "particles die when event ends"];

/// The systems of the effects a look's particles start, and their events.
fn read_attached_parts(
    reader: &TagReader,
    look: &ParticleLook,
) -> Vec<(
    ParticleTrigger,
    ParticleSystemParts,
    Arc<EffectTimes>,
    usize,
)> {
    let mut parts = Vec::new();
    for (trigger, path) in &look.attachments {
        let Ok(effect) = reader.load(path, "effect", *b"effe") else {
            continue;
        };
        let baked = reader.rules().particles.bakes_event_durations;
        let times = Arc::new(EffectTimes::read(effect.root(), baked));
        for (at, event) in elements(effect.root(), "events").into_iter().enumerate() {
            for system in elements(event, "particle systems") {
                if let Some(read) = read_system_parts(reader, system) {
                    parts.push((*trigger, read.dying_with(reader, event), Arc::clone(&times), at));
                }
            }
        }
    }
    let carried = look.carried_systems.as_ref();
    if let Some(tag) = carried.and_then(|path| reader.load(path, "particle", *b"prt3").ok()) {
        let lasting = Arc::new(EffectTimes::lasting());
        for system in elements(tag.root(), "attached particle systems") {
            if let Some(read) = read_system_parts(reader, system) {
                parts.push((ParticleTrigger::Carried, read, Arc::clone(&lasting), 0));
            }
        }
    }
    parts
}

/// The contrails these systems' particles start, each once: a system at many
/// markers shares its own.
pub(in crate::app::model_preview) fn carried_strips(
    systems: &[Arc<ParticleSystem>],
) -> Vec<Arc<Gen3StripAt>> {
    let mut strips: Vec<Arc<Gen3StripAt>> = Vec::new();
    for strip in systems.iter().flat_map(|system| &system.carried) {
        if !strips.iter().any(|known| Arc::ptr_eq(known, strip)) {
            strips.push(Arc::clone(strip));
        }
    }
    strips
}

impl ParticleSystem {
    /// A weather effect's system (`effect_new_weather` sets
    /// `_system_is_weather_bit`): its level of detail is its cluster's
    /// atmosphere effect weight, not its distance (`c_particle_location::
    /// calc_lod_amount`, Ares `effects/particle_location.cpp:302`). `None`
    /// is a level of detail of 1: the level draws a weather set only while
    /// the camera's cluster names its setting.
    #[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
    ///
    /// Its tile is its baked LOD's in and out distances
    /// (`c_particle_emitter_gpu::frame_advance` passes
    /// `m_lod_in_distance` and `m_lod_out_distance` to
    /// `effect_setup_tiling_constants`; Ares `gpu_particle/particle_block.cpp:851`).
    /// Only a `world` system's particles are wrapped here: a `local` one's
    /// live in its location's frame, which this port does not tile.
    pub(in crate::app::model_preview) fn weather(mut self) -> Self {
        self.weather = true;
        self.tile = self.lod.filter(|_| self.world).map(|[near, far, _, _]| [near, far]);
        self.lod = None;
        self
    }

    /// `coordinate system` world: its particles stay where they were made.
    pub(in crate::app::model_preview) fn is_world(&self) -> bool {
        self.world
    }

    /// Whether, started as weather, its particles hide under the geometry
    /// seen from above (`gpu occlusion (weather only)`; the game tests only
    /// a weather system's: `get_is_weather() && get_gpu_occlusion()`).
    pub(in crate::app::model_preview) fn weather_occluded(&self) -> bool {
        self.weather && self.gpu_occlusion
    }

    /// Its weather tile's near and far distances ([`Self::weather`]), for a
    /// world system started as weather.
    pub(in crate::app::model_preview) fn weather_tile(&self) -> Option<[f32; 2]> {
        self.tile
    }

    /// Its baked level of detail (in, out, feather in, feather out:
    /// `calc_lod_amount`'s four, `lod_amount`), or `None` for a level of
    /// detail of 1 wherever the camera is.
    pub(in crate::app::model_preview) fn lod_band(&self) -> Option<[f32; 4]> {
        self.lod
    }

    /// The system with level of detail `lod`, for a test.
    #[cfg(test)]
    pub(in crate::app::model_preview) fn with_lod(mut self, lod: Option<[f32; 4]>) -> Self {
        self.lod = lod;
        self
    }

    /// `parts` placed at a marker (its frame, node and the marker itself),
    /// on `owner`, run by `times`' event, as a child system is: no scale or
    /// children of its own, not world oriented, carrying nothing. A parent
    /// system overrides those.
    fn placed(
        parts: ParticleSystemParts,
        (place, node, marker): (&MarkerFrame, usize, &RenderModelPreviewMarker),
        owner: u8,
        (times, event): (Arc<EffectTimes>, usize),
        location_seed: f32,
    ) -> Self {
        Self {
            node,
            position: place.position,
            axes: place.axes,
            only_under: marker.only_under.clone(),
            object: owner,
            scale_by: String::new(),
            secondary_by: String::new(),
            sort_bias: parts.sort_bias,
            world: parts.world,
            location_seed,
            near_range: parts.near_range,
            near_cutoff: parts.near_cutoff,
            far_fade: parts.far_fade,
            times,
            event,
            look: parts.look,
            emitters: parts.emitters,
            attached: Vec::new(),
            child: true,
            follow: PartFollow::Turned,
            carried: Vec::new(),
            hidden: parts.hidden,
            die_with_effect: parts.die_with_effect,
            lod: parts.lod,
            seeding: SystemSeeding::Indexed,
            weather: false,
            tile: None,
            gpu_occlusion: parts.gpu_occlusion,
        }
    }

    pub(crate) fn scale_name(&self) -> &str {
        &self.scale_by
    }

    pub(crate) fn scale_names(&self) -> [&str; 2] {
        [&self.scale_by, &self.secondary_by]
    }

    /// When its event next begins a pass after `from`, by `to` (seconds
    /// since its onset), half a tick in ([`EffectTimes::begins_within`]).
    pub(in crate::app::model_preview) fn next_pass(&self, from: f32, to: f32) -> Option<f32> {
        self.times.begins_within(self.event, from, to)
    }

    /// Seconds since its event's current pass began, at `time`, while it runs.
    pub(in crate::app::model_preview) fn into_pass(&self, time: f32) -> Option<f32> {
        self.times.elapsed(self.event, time)
    }

    /// Started by a particle of the system before it (a list keeps a
    /// system's children right after it).
    pub(crate) fn is_child(&self) -> bool {
        self.child
    }
}

/// Where a system of an effect that is, or is not, `use parent position but
/// world orientation` stands at `place`, and how it follows the node. On a
/// marker that carries its node's bind (a Reach object's own), laid out as
/// `effect_get_part_to_world` (Reach 0x82ea9258) lays it, about the node's
/// origin with no turn ([`MarkerFrame::unturned`]); without one (an attached
/// object's, mapped rigidly onto the parent's node) at the marker, its axes
/// the marker's, kept still.
fn world_oriented_place(place: MarkerFrame, world_oriented: bool) -> (MarkerFrame, PartFollow) {
    if !world_oriented {
        return (place, PartFollow::Turned);
    }
    match place.unturned() {
        Some((unturned, anchor)) => (
            unturned,
            PartFollow::World {
                anchor: Some(anchor),
            },
        ),
        None => (place, PartFollow::World { anchor: None }),
    }
}

/// The systems of an object's attached effects, one at each marker of a location.
pub(in crate::app::model_preview) fn read_particles(
    reader: &TagReader,
    object: &TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> Vec<ParticleSystem> {
    let mut systems = Vec::new();
    for_each_attached_effect(reader, object, |open| {
        let OpenEffect {
            effect: object_effect,
            root,
            world_oriented,
            ..
        } = *open;
        let times = &open.times;
        // The effect's own stream (`effect_seed`): its `fixed random seed`
        // where it sets one, else a value of this play's, here the path's.
        let streams = reader.rules().particles.system_streams;
        let effect_seed = crate::app::model_preview::effects::effect_seed(root, &object_effect.path);
        let mut effect_stream = Random(effect_seed);
        for (at, event) in open.events() {
            for (index, system) in elements(event, "particle systems").into_iter().enumerate() {
                // Each system of the event draws its seed in block order; where
                // the events are rolled, as the game draws it among their times
                // and parts (`effects::rolls`).
                let in_order = system_seed_from(&mut effect_stream);
                let system_seed = times.system_seed(at, index).unwrap_or(in_order);
                let Some(location) = open.location(system, "location") else {
                    continue;
                };
                let name = object_effect.marker_of(location);
                let Some(parts) = read_system_parts(reader, system) else {
                    continue;
                };
                let parts = parts.dying_with(reader, event);
                let children = read_attached_parts(reader, &parts.look);
                let carried: Vec<_> = parts
                    .look
                    .attachments
                    .iter()
                    .filter(|(trigger, _)| *trigger == ParticleTrigger::Birth)
                    .flat_map(|(_, path)| read_carried_strips(reader, path))
                    .map(Arc::new)
                    .collect();
                // The same children at every marker.
                let attached: Vec<_> = children
                    .iter()
                    .enumerate()
                    .map(|(at, child)| (child.0, at + 1))
                    .collect();
                let placed = object_effect.locations(markers, &name, &frame);
                let synchronized = parts
                    .synchronized
                    .then(|| Synchronized::of_effect(effect_seed));
                for (location, marker) in placed.iter().enumerate() {
                    let (place, node) = frame(marker);
                    let (own, follow) = world_oriented_place(place, world_oriented);
                    let parts = parts.clone();
                    // Each marker is one of the system's locations.
                    let (location_seed, seeding) = if streams {
                        let location = location as u32;
                        let (_, location_seed, _) = system_stream(system_seed, location);
                        let seeding = SystemSeeding::Stream {
                            system_seed,
                            location,
                            locations: placed.len() as u32,
                            synchronized,
                        };
                        (location_seed, seeding)
                    } else {
                        let location_seed = (systems.len() as f32 * 0.618_034).fract();
                        (location_seed, SystemSeeding::Indexed)
                    };
                    systems.push(ParticleSystem {
                        seeding,
                        scale_by: object_effect.scale_by.clone(),
                        secondary_by: object_effect.secondary_by.clone(),
                        attached: attached.clone(),
                        child: false,
                        follow,
                        carried: carried.clone(),
                        ..ParticleSystem::placed(
                            parts,
                            (&own, node, marker),
                            owner,
                            (Arc::clone(times), at),
                            location_seed,
                        )
                    });
                    for (_, parts, times, event) in &children {
                        let location_seed = (systems.len() as f32 * 0.618_034).fract();
                        systems.push(ParticleSystem {
                            seeding: if streams {
                                SystemSeeding::StreamPerRun {
                                    synchronized: parts.synchronized,
                                }
                            } else {
                                SystemSeeding::Indexed
                            },
                            ..ParticleSystem::placed(
                                parts.clone(),
                                (&place, node, marker),
                                owner,
                                (Arc::clone(times), *event),
                                location_seed,
                            )
                        });
                    }
                }
            }
        }
    });
    systems
}

impl ParticleSystem {
    /// Its sort position, nudged by its tag: `add_element`'s `sort_bias`.
    pub(crate) fn distance(&self, bones: Option<&[[f32; 4]]>, view: &ViewFrame) -> f32 {
        let (origin, _) = location(self, bones);
        let eye: [f32; 3] = std::array::from_fn(|axis| origin[axis] - view.eye[axis]);
        dot(view.forward, eye) - self.sort_bias * 0.05
    }
}

attached!(ParticleSystem);

#[cfg(test)]
impl ParticleSystem {
    /// A system at `object`, scaled by `scale_by`, running `emitters`: the shape a test steps
    /// without reading a tag. See [`ParticleLook::for_test`] for what it leaves unconfigured.
    pub(in crate::app::model_preview) fn for_test(
        object: u8,
        scale_by: &str,
        emitters: Vec<Arc<Emitter>>,
    ) -> Self {
        Self {
            node: 0,
            position: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            only_under: None,
            object,
            scale_by: scale_by.to_owned(),
            secondary_by: String::new(),
            sort_bias: 0.0,
            world: false,
            location_seed: 0.0,
            near_range: 0.0,
            near_cutoff: 0.0,
            far_fade: far_fade(0.0, 0.0),
            times: Arc::new(EffectTimes::of_events(
                &[([0.0; 2], [100.0; 2])],
                true,
            )),
            event: 0,
            look: Arc::new(ParticleLook::for_test()),
            emitters,
            attached: Vec::new(),
            child: false,
            follow: PartFollow::Turned,
            carried: Vec::new(),
            hidden: false,
            die_with_effect: false,
            lod: None,
            seeding: SystemSeeding::Indexed,
            weather: false,
            tile: None,
            gpu_occlusion: false,
        }
    }
}

#[cfg(test)]
mod orphan_tests {
    use super::*;
    use crate::app::export::load_referenced_tag_from_source;
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::core::game::GameId;

    /// `(event, system)` of `path`'s events, read with `game`'s rules from the Halo 3 kit at `root`.
    fn with_systems(root: &std::path::Path, game: GameId, path: &str, visit: impl Fn(&TagReader, TagStruct<'_>, TagStruct<'_>)) {
        let source = kit_source_at(root, game);
        let effect = load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
        let reader = TagReader::new(&source);
        for event in elements(effect.root(), "events") {
            for system in elements(event, "particle systems") {
                visit(&reader, event, system);
            }
        }
    }

    /// With `BLAM_TEST_H3EK`: Halo 3's `c_particle_system::create` (halo3.dll
    /// 0x180222434, `& 0x1001`) makes a `particles freeze when offscreen`
    /// system die when orphaned. salvation's holo trails' first system sets
    /// that flag alone. Controls: the same system read under Reach's rules
    /// (not traced there) stays as its own flags say, and riverworld's
    /// waterfall spray (old layout: `cinematics`, `expensive visibility`)
    /// does not die.
    #[test]
    fn kit_halo3_freeze_when_offscreen_dies_when_orphaned() {
        let Some(root) = kit_root(GameId::Halo3) else { return };
        let read = |game: GameId, path: &str, index: usize| {
            let found = std::cell::Cell::new(None);
            let at = std::cell::Cell::new(0);
            with_systems(&root, game, path, |reader, _, system| {
                if at.get() == index {
                    let flagged = has_flag(system, "flags", FREEZE_WHEN_OFFSCREEN);
                    let own = has_flag_labelled(system, "flags", &DIE_WITH_EFFECT);
                    found.set(read_system_parts(reader, system).map(|parts| (flagged, own, parts.die_with_effect)));
                }
                at.set(at.get() + 1);
            });
            found.into_inner().expect("the system reads")
        };
        let trails = "levels\\multi\\salvation\\fx\\guardian_holo_trails\\guadian_holo_trails";
        assert_eq!(read(GameId::Halo3, trails, 0), (true, false, true), "freeze alone dies when orphaned");
        assert_eq!(read(GameId::HaloReach, trails, 0), (true, false, false), "control: not under Reach's rules");
        let spray = "levels\\multi\\riverworld\\fx\\waterfall\\waterfall_base";
        assert_eq!(read(GameId::Halo3, spray, 1), (false, false, false), "control: an unflagged system");
    }

    /// With `BLAM_TEST_H3EK`: an event's own `particles die when effect ends`
    /// makes each of its systems die when orphaned (`event_create_particle_systems`).
    /// The bubble shield's events set it; control: those of their systems
    /// whose own flags do not (the first event's first two) read as living
    /// on until the event's flag is taken in.
    #[test]
    fn kit_halo3_event_flag_makes_its_systems_die_when_orphaned() {
        let Some(root) = kit_root(GameId::Halo3) else { return };
        let mut checked = 0;
        let count = std::cell::Cell::new(0);
        with_systems(&root, GameId::Halo3, "objects\\equipment\\bubbleshield\\fx\\active", |reader, event, system| {
            if !has_flag_labelled(event, "flags", &EVENT_DIE_WITH_EFFECT) || has_flag_labelled(system, "flags", &DIE_WITH_EFFECT) {
                return;
            }
            let Some(parts) = read_system_parts(reader, system) else { return };
            assert!(!parts.die_with_effect, "control: the system's own flags leave it ({:?})", system.field("flags").and_then(|field| field.value()));
            assert!(parts.dying_with(reader, event).die_with_effect, "the event's flag makes it die when orphaned");
            count.set(count.get() + 1);
        });
        checked += count.get();
        assert!(checked > 0, "the bubble shield's flagged event has systems");
    }
}
