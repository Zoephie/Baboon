//! The Warthog's engine loops from each game's kit, through the chain the
//! object page drives: what runs the engine (Halo CE's `driver seat power`
//! and `engine hack` inputs; the jeep's exports from Halo 2 on), the
//! object's functions, the poses [`Drawn::poses`] makes of them, the sound
//! world and an offline session. Parked it is silent, powered with nobody
//! driving it is silent (the engine's scale turns off with its driver),
//! driven its loops play decoded PCM, let go of they end, and parked again
//! it is silent. (Ported from the disconnected
//! `audio/scene/{warthog,halo2_vehicle,gen3_vehicle}_tests.rs`.)

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use blam_audio::media::MediaService;
use blam_audio::offline::render_offline;
use blam_audio::session::{AudioSession, SessionConfig};
use blam_audio::{BLOCK_FRAMES, MIX_RATE};
use blam_sim::animations::clip_poses::ObjectClips;
use blam_sim::game::world_clock::{StepEvents, WorldClock};
use blam_sim::objects::object_functions::names::FunctionName;
use blam_sim::objects::object_placement::{ObjectIndex, ObjectPicks, opened_object};
use blam_sim::objects::object_states::{ObjectMoment, ObjectStates};
use blam_sim::sound::sound_commands::{ListenerState, PieceKind, PlaybackFeedback, SoundOp, SoundSettings};
use blam_sim::sound::sound_environment_definitions::ListenerCluster;
use blam_sim::sound::sound_ids::{ProducerKind, RequestId, WorldId as SoundWorldId};
use blam_sim::sound::sound_scene::{SceneInput, SourceOwner, prepare_sound_scene};
use blam_sim::sound::sound_world::{SoundStep, SoundWorld};
use blam_sim::tag_files::test_kits::kit;
use blam_sim::units::vehicle_type_human_jeep::{JeepDrive, JeepEngine};
use blam_tags::game::GameId;
use blam_tags_definitions::runtime::TagReference;

use super::Drawn;

const ROOT: ObjectIndex = ObjectIndex(0);

#[test]
fn ce_warthog_engine_loop_plays_decoded_pcm_and_stops_on_reset() {
    engine_loops(GameId::HaloCe, r"vehicles\warthog\warthog", &[(3, "warthog_7_engine")], [-1.0, 0.0, 0.0]);
}

#[test]
fn halo2_warthog_engine_loops_play_decoded_pcm_and_stop_on_reset() {
    engine_loops(GameId::Halo2, r"objects\vehicles\warthog\warthog", &[(3, "new_warthog_left"), (4, "new_warthog_right")], [-1.0, 0.0, 0.0]);
}

/// The listener stands where the left and right loops and the far one
/// (`warthog_engine_lod`, which does not play near) are all heard.
#[test]
fn halo3_warthog_engine_loops_play_decoded_pcm_and_stop_on_reset() {
    engine_loops(GameId::Halo3, r"objects\vehicles\warthog\warthog", &GEN3_ENGINES, [-21.0, 0.0, 0.0]);
}

#[test]
fn odst_warthog_engine_loops_play_decoded_pcm_and_stop_on_reset() {
    engine_loops(GameId::Halo3Odst, r"objects\vehicles\warthog\warthog", &GEN3_ENGINES, [-21.0, 0.0, 0.0]);
}

#[test]
fn reach_warthog_engine_loops_play_decoded_pcm_and_stop_on_reset() {
    engine_loops(
        GameId::HaloReach,
        r"objects\vehicles\human\warthog\warthog",
        &[(2, "prototype_load_left"), (3, "warthog_engine_lod"), (4, "prototype_load_right")],
        [-21.0, 0.0, 0.0],
    );
}

const GEN3_ENGINES: [(u32, &str); 3] = [(3, "new_warthog_left"), (4, "new_warthog_right"), (5, "warthog_engine_lod")];

/// What a run of ticks gave.
#[derive(Default)]
struct Heard {
    energy: f64,
    /// The engine attachments' requests that started, by attachment, with
    /// the kind of their first piece (a track's `in` plays once and ends on
    /// its own; its `loop` runs until the track stops).
    starts: Vec<(u32, RequestId, Option<PieceKind>)>,
    /// Every request any attachment started.
    any_starts: usize,
    feedback: Vec<PlaybackFeedback>,
}

impl Heard {
    fn assert_silent(&self, what: &str) {
        assert_eq!(self.any_starts, 0, "{what}: something started: {:?}", self.starts);
        assert_eq!(self.energy, 0.0, "{what}: the Warthog is heard");
    }
}

/// How the engine is run: who drives it, and whether it has power.
fn run_engine(states: &mut ObjectStates, jeep: Option<&JeepEngine>, rate: f32, driven: bool, powered: bool) {
    match jeep {
        // Halo CE: the Warthog's `C out` scales the loop by `engine hack` and
        // turns off with `A out`, its `driver seat power`.
        None => {
            states.set_input(ROOT, FunctionName::of("driver seat power"), driven.then_some(1.0));
            states.set_input(ROOT, FunctionName::of("engine hack"), powered.then_some(0.5));
        }
        Some(jeep) => {
            let sample = (driven || powered).then(|| {
                let drive = JeepDrive {
                    controlled: driven,
                    seat_power: if powered { 1.0 } else { 0.0 },
                    angular_velocity: if powered { jeep.maximum_angular_velocity / 2.0 } else { 0.0 },
                    ..JeepDrive::default()
                };
                jeep.sample(drive, rate)
            });
            states.set_jeep(ROOT, sample);
        }
    }
}

fn engine_loops(game: GameId, path: &str, engines: &[(u32, &str)], listener: [f32; 3]) {
    let Some(kit) = kit(game) else { return };
    let tags = kit.tags();
    let reference = TagReference { group: Some(u32::from_be_bytes(*b"vehi")), path: path.to_owned() };
    let objects = Arc::new(opened_object(&reference, &ObjectPicks::default(), &tags).unwrap_or_else(|error| panic!("{game:?}: {error}")));
    let jeep = (game != GameId::HaloCe).then(|| {
        let tag = tags.tag((b"vehi", path)).unwrap_or_else(|error| panic!("{game:?} {path}: {error}"));
        JeepEngine::read(&tag).unwrap_or_else(|| panic!("{game:?}: the Warthog is a human jeep"))
    });
    let input = SceneInput { lineage: 1, objects: &objects, placed: &[], level: None, water: None };
    let plan = prepare_sound_scene(&tags, &input, &SoundSettings::default(), None).unwrap_or_else(|error| panic!("{game:?}: {error:?}"));
    let warthog = plan.owners.iter().find(|owner| owner.owner == SourceOwner::Object(ROOT)).expect("the Warthog sounds");
    for &(ordinal, name) in engines {
        let attachment = warthog.attachments.iter().find(|attachment| u32::from(attachment.ordinal) == ordinal)
            .unwrap_or_else(|| panic!("{game:?}: no attachment {ordinal}"));
        let leaf = attachment.looping.path.rsplit('\\').next().unwrap_or_default();
        assert_eq!(leaf, name, "{game:?}: attachment {ordinal}");
        assert!(attachment.primary.is_some(), "{game:?}: {name} is scaled by a function");
    }
    let engine_ordinals: BTreeSet<u32> = engines.iter().map(|&(ordinal, _)| ordinal).collect();

    let mut states = ObjectStates::new(Arc::clone(&objects), &ObjectClips::new(&tags));
    for planned in &plan.owners {
        if let SourceOwner::Object(object) = planned.owner
            && !planned.functions.is_empty()
        {
            states.watch(object, &planned.functions);
        }
    }
    let mut drawn = Drawn::new(Arc::clone(&plan), Arc::clone(&objects), None, None);
    let id = SoundWorldId::default();
    let mut world = SoundWorld::new(id, Arc::clone(&plan));
    let mut session = AudioSession::new(SessionConfig::default(), MediaService::deterministic());
    session.set_world_game(id, game);
    let mut clock = WorldClock::for_game(game);
    let rate = clock.tick_rate();
    let ticks_per_second = rate as u64;
    let frames_per_tick = u64::from(MIX_RATE) / ticks_per_second;
    let listener = ListenerState { position: listener, ..ListenerState::default() };
    let events = StepEvents::default();
    let mut decoded = false;

    let mut run = |states: &mut ObjectStates, ticks: u64| -> Heard {
        let mut heard = Heard::default();
        let mut block = Vec::new();
        for _ in 0..ticks {
            let step = clock.advance_ticks(1);
            states.step(&ObjectMoment { time: clock.seconds(), dt: step.seconds() as f32, step, eyes: &[] });
            let owners = drawn.poses(states, &BTreeMap::new(), |_| false);
            let batch = world.advance(&SoundStep {
                plan: plan.id,
                step,
                listener,
                listener_teleported: false,
                listener_cluster: ListenerCluster::default(),
                owners: &owners,
                absent: &[],
                skipped: &[],
                events: &events,
                colliders: None,
                rain: 0.0,
                raining: None,
                underwater: None,
            });
            let record = |ops: &[SoundOp], heard: &mut Heard| {
                for op in ops {
                    if let SoundOp::Start { request, role, pieces, .. } = op
                        && role.producer == ProducerKind::Attachment
                    {
                        heard.any_starts += 1;
                        if engine_ordinals.contains(&role.ordinal) {
                            heard.starts.push((role.ordinal, *request, pieces.first().map(|piece| piece.kind)));
                        }
                    }
                }
            };
            record(&batch.ops, &mut heard);
            session.submit(batch).expect("the step's batch");
            for sample in render_offline(&mut session, frames_per_tick, BLOCK_FRAMES) {
                assert!(sample.is_finite(), "{game:?}: PCM that is no number");
                heard.energy += f64::from(sample).powi(2);
            }
            session.drain_feedback(&mut block);
            for event in &block {
                match event {
                    PlaybackFeedback::MediaFailed { .. } => panic!("{game:?}: {event:?}"),
                    PlaybackFeedback::MediaReady { frames, .. } if *frames > 0 => decoded = true,
                    _ => {}
                }
            }
            let reply = world.feedback(&block);
            if !reply.is_empty() {
                record(&reply.ops, &mut heard);
                session.submit(reply).expect("the feedback's batch");
            }
            heard.feedback.append(&mut block);
        }
        heard
    };

    run_engine(&mut states, jeep.as_ref(), rate, false, false);
    run(&mut states, ticks_per_second / 2).assert_silent(&format!("{game:?} parked"));
    run_engine(&mut states, jeep.as_ref(), rate, false, true);
    run(&mut states, ticks_per_second / 2).assert_silent(&format!("{game:?} powered with nobody driving"));

    run_engine(&mut states, jeep.as_ref(), rate, true, true);
    let driven = run(&mut states, 4 * ticks_per_second);
    for &(ordinal, name) in engines {
        assert!(driven.starts.iter().any(|(started, _, _)| *started == ordinal), "{game:?}: {name} did not start: {:?}", driven.starts);
    }
    assert!(driven.energy > 1e-3, "{game:?}: the driven engine is not heard: {}", driven.energy);
    assert!(!driven.feedback.iter().any(|event| matches!(event, PlaybackFeedback::Starved { .. })), "{game:?}: a loop ran dry");

    run_engine(&mut states, jeep.as_ref(), rate, false, true);
    let released = run(&mut states, 5 * ticks_per_second);
    let ended = |feedback: &[PlaybackFeedback], request: &RequestId| {
        feedback.iter().any(|event| matches!(event, PlaybackFeedback::Ended { request: ended, .. } if ended == request))
    };
    for (ordinal, request, kind) in &driven.starts {
        // A request may already have ended while the Warthog was driven: a
        // track's `in` plays once, and from Halo 2 on a loop sound left by
        // the track's pitch (a crossfade to a better range, or one of
        // several overlapping ranges the pitch moved out of) fades and ends
        // while another range's request plays on. Everything still playing
        // when the driver leaves must end once nobody drives it.
        let before = ended(&driven.feedback, request);
        assert!(
            before || ended(&released.feedback, request),
            "{game:?}: attachment {ordinal}'s request {request:?} ({kind:?}) went on with nobody driving"
        );
    }
    run_engine(&mut states, jeep.as_ref(), rate, false, false);
    run(&mut states, ticks_per_second / 2).assert_silent(&format!("{game:?} parked again"));

    // Driven once more, and parked at once.
    run_engine(&mut states, jeep.as_ref(), rate, true, true);
    let again = run(&mut states, 4 * ticks_per_second);
    assert!(!again.starts.is_empty() && again.energy > 1e-3, "{game:?}: the engine did not start again");
    assert!(
        again.starts.iter().all(|(_, request, _)| !driven.starts.iter().any(|(_, ended, _)| ended == request)),
        "{game:?}: a request that ended was used again"
    );
    run_engine(&mut states, jeep.as_ref(), rate, false, false);
    run(&mut states, 5 * ticks_per_second);
    run(&mut states, ticks_per_second / 2).assert_silent(&format!("{game:?} reset"));
    assert!(decoded, "{game:?}: no recording decoded");
    assert_eq!(world.snapshot().live_requests, 0, "{game:?}: requests left alive");
}
