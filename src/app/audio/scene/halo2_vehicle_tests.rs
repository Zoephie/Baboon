use std::sync::Arc;

use blam_audio::media::MediaService;
use blam_audio::offline::render_offline;
use blam_audio::session::{AudioSession, SessionConfig};
use blam_audio::{BLOCK_FRAMES, MIX_RATE};
use blam_sim::game::world_clock::{StepEvents, WorldClock};
use blam_sim::objects::function_exports_halo2::Halo2JeepEngine;
use blam_sim::objects::object_functions::{FunctionInputs, read_object_functions};
use blam_sim::sound::sound_commands::{ListenerState, PieceKind, PlaybackFeedback, SoundOp};
use blam_sim::sound::sound_ids::{MediaId, ProducerKind, QueueGeneration, RequestId, WorldId};
use blam_sim::sound::sound_scene::{
    ObjectSceneInput, PrepareOptions, SceneInput, prepare_sound_scene,
};
use blam_sim::sound::sound_world::{OwnerPose, OwnerRef, SoundStep, SoundWorld};
use blam_tags::game::GameId;

use crate::core::{source::store::loose_tags, test_kits};

use super::owner_inputs;

#[derive(Default)]
struct Playback {
    energy: f64,
    starts: Vec<(u32, RequestId)>,
    bodies: Vec<(RequestId, QueueGeneration, u32, MediaId)>,
    feedback: Vec<PlaybackFeedback>,
}

#[test]
#[ignore = "read-only Halo 2 editing kit (BLAM_TEST_H2EK)"]
fn halo2_warthog_engine_loops_play_decoded_pcm_and_stop_on_reset() {
    const WARTHOG: &str = r"objects\vehicles\warthog\warthog";
    const CONTROLLER: &str = Halo2JeepEngine::CONTROL;
    const RPM: &str = Halo2JeepEngine::RPM;
    const POWER: &str = "sound_engine_power";
    const GEOMETRY_ID: u64 = 1;
    let root = test_kits::h2ek_tags();
    let vehicle_file = root.join("objects/vehicles/warthog/warthog.vehicle");
    if !vehicle_file.is_file() {
        test_kits::skip_missing("BLAM_TEST_H2EK", &vehicle_file);
        return;
    }

    let game = GameId::Halo2;
    let tags = loose_tags(&root, game, test_kits::definitions());
    let vehicle = tags
        .read_tag_shared("vehicle", WARTHOG)
        .expect("read the Halo 2 Warthog");
    let jeep = Halo2JeepEngine::read(&vehicle).expect("human jeep");
    assert_eq!(jeep.maximum_angular_velocity, 7.75);
    let object = ObjectSceneInput {
        group: "vehicle",
        path: WARTHOG,
        loaded: None,
        variant: None,
        animation_graph: None,
        held_weapons: [None; 2],
    };
    let plan = prepare_sound_scene(
        &tags,
        SceneInput::Object(object),
        &PrepareOptions::default(),
    )
    .expect("prepare the Warthog's real sound scene")
    .plan;
    eprintln!("Warthog: {} media, diagnostics {:?}", plan.media.len(), plan.diagnostics);
    let warthog = plan
        .owners
        .iter()
        .find(|owner| owner.definition.as_deref() == Some(WARTHOG))
        .expect("plan the Warthog owner");
    let model = tags
        .read_tag_shared(
            "model",
            warthog.model.as_deref().expect("the Warthog's model path"),
        )
        .expect("read the Warthog's model");
    let functions =
        read_object_functions(&vehicle, Some(&model)).expect("read the Warthog's object functions");
    let engine = functions
        .functions
        .iter()
        .find(|function| function.export == POWER)
        .expect("read the Warthog's authored engine function");
    assert_eq!(engine.import, RPM);
    assert_eq!(engine.turn_off_with, CONTROLLER);
    assert!(functions.type_exports(RPM));
    assert!(functions.type_exports(CONTROLLER));

    let engines = [(3, "new_warthog_left"), (4, "new_warthog_right")].map(|(ordinal, side)| {
        let attachment = warthog
            .attachments
            .iter()
            .find(|attachment| attachment.ordinal == ordinal)
            .unwrap_or_else(|| panic!("missing Warthog attachment {ordinal}"));
        let directory = format!(r"sound\vehicles\warthog\{side}");
        assert_eq!(attachment.looping, format!(r"{directory}\{side}"));
        assert_eq!(attachment.primary_scale.as_deref(), Some(POWER));
        assert_eq!(attachment.primary_rest, None);
        assert_eq!(attachment.turn_off_with.as_deref(), Some(CONTROLLER));
        let body = format!(r"{directory}\track1\loop");
        for transition in ["in", "out"] {
            let path = format!(r"{directory}\track1\{transition}");
            assert_eq!(plan.media.iter().filter(|m| m.stamp.tag == path).count(), 1, "{path}");
        }
        let media: Vec<_> = plan
            .media
            .iter()
            .filter(|media| media.stamp.tag == body)
            .map(|media| media.id)
            .collect();
        assert_eq!(media.len(), 10, "all four ranges and ten variations for attachment {ordinal}");
        (u32::from(ordinal), media)
    });
    let host_inputs = owner_inputs(&plan);
    let names = &host_inputs
        .iter()
        .find(|owner| owner.level_object.is_none())
        .expect("the standalone host asks for functions")
        .functions;
    assert!(names.iter().any(|name| name == POWER));
    assert!(!names.iter().any(|name| name == CONTROLLER), "the engine's own value carries its gate");

    let evaluate = |inputs: &FunctionInputs,
                    time,
                    controlled,
                    expected_power: Option<f32>|
     -> Vec<(String, f32)> {
        let values = functions.values_with_activity(inputs, GEOMETRY_ID, names, time, 0);
        let value_of = |wanted: &str| {
            values
                .iter()
                .find(|(name, _, _)| name == wanted)
                .map(|(_, value, active)| (*value, *active))
                .unwrap_or_else(|| panic!("the host did not evaluate {wanted}"))
        };
        let gate = functions.values_with_activity(inputs, GEOMETRY_ID, &[CONTROLLER.to_owned()], time, 0);
        assert_eq!(
            (gate[0].1, gate[0].2),
            (if controlled { 1.0 } else { 0.0 }, controlled)
        );
        let (power, active) = value_of(POWER);
        assert_eq!(active, expected_power.is_some(), "{POWER} = {power}");
        if let Some(expected) = expected_power {
            assert!(
                (power - expected).abs() < 1e-6,
                "{POWER} = {power}, expected {expected}"
            );
        }
        values
            .into_iter()
            .map(|(name, value, active)| (name, if active { value } else { f32::NAN }))
            .collect()
    };
    let id = WorldId::default();
    let mut world = SoundWorld::new(id, Arc::clone(&plan));
    let mut session = AudioSession::new(SessionConfig::default(), MediaService::deterministic());
    session.set_world_game(id, game);
    let mut clock = WorldClock::for_game(game);
    let ticks_per_second = clock.tick_rate() as u64;
    let frames_per_tick = u64::from(MIX_RATE) / ticks_per_second;
    let listener = ListenerState {
        position: [-1.0, 0.0, 0.0],
        ..ListenerState::default()
    };
    let events = StepEvents::default();
    let record = |playback: &mut Playback, ops: &[SoundOp]| {
        for op in ops {
            let (request, generation, pieces) = match op {
                SoundOp::Start {
                    request,
                    role,
                    generation,
                    pieces,
                    ..
                } => {
                    assert_eq!(role.producer, ProducerKind::Attachment);
                    assert!(engines.iter().any(|(ordinal, _)| *ordinal == role.ordinal));
                    playback.starts.push((role.ordinal, *request));
                    (request, generation, pieces)
                }
                SoundOp::Queue {
                    request,
                    generation,
                    pieces,
                    ..
                } => (request, generation, pieces),
                _ => continue,
            };
            playback.bodies.extend(
                pieces
                    .iter()
                    .filter(|piece| piece.kind == PieceKind::Loop)
                    .map(|piece| (*request, *generation, piece.seq, piece.media)),
            );
            for piece in pieces.iter().filter(|p| matches!(p.kind, PieceKind::In | PieceKind::Out)) {
                let name = &plan.media.iter().find(|m| m.id == piece.media).unwrap().stamp.tag;
                eprintln!("{}: {name}", piece.kind.label());
            }
        }
    };
    let mut run = |ticks, inputs: &FunctionInputs, controlled, expected_power| {
        let pose = OwnerPose {
            owner: OwnerRef::Root,
            transform: warthog.transform,
            markers: Vec::new(),
            functions: evaluate(inputs, clock.seconds() as f32, controlled, expected_power),
            node_zero: warthog.node_zero,
            teleported: false,
            speed: None,
        };
        let mut playback = Playback::default();
        let mut block_feedback = Vec::new();
        for _ in 0..ticks {
            let batch = world.advance(&SoundStep {
                step: clock.advance_ticks(1),
                listener,
                listener_teleported: false,
                listener_cluster: Default::default(),
                owners: std::slice::from_ref(&pose),
                removed: &[],
                skipped: &[],
                events: &events,
                weather: None,
                raining: None,
                underwater: None,
            });
            record(&mut playback, &batch.ops);
            session
                .submit(batch)
                .expect("submit the Warthog sound step");
            for sample in render_offline(&mut session, frames_per_tick, BLOCK_FRAMES) {
                assert!(sample.is_finite(), "non-finite PCM from the Warthog scene");
                playback.energy += f64::from(sample).powi(2);
            }
            session.drain_feedback(&mut block_feedback);
            let reply = world.feedback(&block_feedback);
            if !reply.is_empty() {
                record(&mut playback, &reply.ops);
                session
                    .submit(reply)
                    .expect("submit the Warthog sound feedback");
            }
            playback.feedback.append(&mut block_feedback);
        }
        for event in &playback.feedback {
            assert!(
                !matches!(event, PlaybackFeedback::MediaFailed { .. }),
                "Warthog media failed: {event:?}"
            );
        }
        eprintln!(
            "{ticks} ticks: controller {controlled}, RPM {}, power {expected_power:?}, PCM energy {:.6}, starts {:?}, live {}",
            inputs.get(GEOMETRY_ID, RPM).unwrap_or_default(), playback.energy, playback.starts, world.snapshot().live_requests,
        );
        playback
    };
    let assert_silent = |playback: &Playback| {
        assert!(
            playback.starts.is_empty(),
            "the inactive engine started: {:?}",
            playback.starts
        );
        assert_eq!(
            playback.energy, 0.0,
            "the inactive Warthog should render silence"
        );
    };
    let assert_playing = |playback: &Playback| {
        assert!(
            playback.energy > 1e-3,
            "active engine PCM energy: {}",
            playback.energy
        );
        engines.each_ref().map(|(ordinal, media)| {
            playback
                .bodies
                .iter()
                .find_map(|(request, generation, seq, recording)| {
                    (playback.starts.contains(&(*ordinal, *request))
                        && media.contains(recording)
                        && playback.feedback.iter().any(|event| matches!(
                            event, PlaybackFeedback::PieceStarted {
                                request: started, generation: started_generation, seq: started_seq, ..
                            } if started == request && started_generation == generation && started_seq == seq
                        )))
                    .then_some((*request, *recording))
                })
                .unwrap_or_else(|| panic!("attachment {ordinal} did not render its loop body"))
        })
    };
    let assert_ended = |bodies: [(RequestId, MediaId); 2], playback: &Playback| {
        for (request, _) in bodies {
            assert!(
                playback.feedback.iter().any(|event| matches!(
                    event, PlaybackFeedback::Ended { request: ended, .. } if *ended == request
                )),
                "engine request {request:?} did not terminate"
            );
        }
    };

    let mut inputs = FunctionInputs::new();
    // The controller alone enables the function even at zero RPM.
    inputs.insert(GEOMETRY_ID, CONTROLLER, 1.0);
    let _ = evaluate(&inputs, 0.0, true, Some(0.0));
    inputs.remove(GEOMETRY_ID, CONTROLLER);
    let parked = run(ticks_per_second / 2, &inputs, false, None);
    assert_silent(&parked);
    inputs.insert(GEOMETRY_ID, RPM, jeep.normalized_rpm(3.875));
    let uncontrolled = run(ticks_per_second / 2, &inputs, false, None);
    assert_silent(&uncontrolled);
    inputs.insert(GEOMETRY_ID, CONTROLLER, 1.0);
    let driving = run(4 * ticks_per_second, &inputs, true, Some(0.5));
    let started = assert_playing(&driving);
    eprintln!("left/right decoded bodies {started:?}");
    for (_, recording) in started {
        assert!(
            parked.feedback.iter().chain(&uncontrolled.feedback).chain(&driving.feedback).any(|event| matches!(
                event, PlaybackFeedback::MediaReady { media, frames, .. } if *media == recording && *frames > 0
            )),
            "the Warthog loop body {recording:?} did not decode"
        );
    }

    // Releasing the controller leaves the RPM override intact.
    inputs.insert(GEOMETRY_ID, CONTROLLER, 0.0);
    let released = run(5 * ticks_per_second, &inputs, false, None);
    assert_ended(started, &released);
    assert_silent(&run(ticks_per_second / 2, &inputs, false, None));

    // Start both loops again at a different RPM, then restore authored rest
    // while they are playing.
    inputs.insert(GEOMETRY_ID, CONTROLLER, 1.0);
    inputs.insert(GEOMETRY_ID, RPM, jeep.normalized_rpm(5.8125));
    let restarted = assert_playing(&run(4 * ticks_per_second, &inputs, true, Some(0.75)));
    for ((before, _), (after, _)) in started.into_iter().zip(restarted) {
        assert_ne!(before, after, "restart reused an ended request");
    }
    inputs.remove(GEOMETRY_ID, CONTROLLER);
    inputs.remove(GEOMETRY_ID, RPM);
    let reset = run(5 * ticks_per_second, &inputs, false, None);
    assert_ended(restarted, &reset);
    assert_silent(&run(ticks_per_second / 2, &inputs, false, None));
    assert_eq!(world.snapshot().live_requests, 0);
    assert!(
        session
            .snapshot(id)
            .expect("the same world remains installed")
            .requests
            .is_empty()
    );
}
