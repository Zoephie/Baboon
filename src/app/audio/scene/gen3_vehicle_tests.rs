use std::collections::HashSet;
use std::sync::Arc;

use blam_audio::media::MediaService;
use blam_audio::offline::render_offline;
use blam_audio::session::{AudioSession, SessionConfig};
use blam_audio::{BLOCK_FRAMES, MIX_RATE};
use blam_sim::game::world_clock::{StepEvents, WorldClock};
use blam_sim::objects::object_functions::{FunctionInputs, read_object_rest_definition};
use blam_sim::sound::sound_commands::{ListenerState, PieceKind, PlaybackFeedback, SoundOp};
use blam_sim::sound::sound_ids::{MediaId, ProducerKind, QueueGeneration, RequestId, WorldId};
use blam_sim::sound::sound_media::MediaSource;
use blam_sim::sound::sound_scene::{
    ObjectSceneInput, PrepareOptions, SceneInput, prepare_sound_scene,
};
use blam_sim::sound::sound_world::{OwnerPose, OwnerRef, SoundStep, SoundWorld};
use blam_sim::units::vehicle_type_human_jeep::{JeepDrive, JeepEngine, JeepExports};
use blam_tags::audio::bank_path_from_tags_root;
use blam_tags::game::GameId;

use crate::core::{source::store::loose_tags, test_kits};

use super::owner_inputs;

const WARTHOG: &str = r"objects\vehicles\warthog\warthog";
const REACH_WARTHOG: &str = r"objects\vehicles\human\warthog\warthog";
const ENGINE_LOD: &str = "warthog_engine_lod";
const HALO3_ENGINES: [(u32, &str); 3] = [
    (3, "new_warthog_left"),
    (4, "new_warthog_right"),
    (5, ENGINE_LOD),
];
const REACH_ENGINES: [(u32, &str); 3] = [
    (2, "prototype_load_left"),
    (3, ENGINE_LOD),
    (4, "prototype_load_right"),
];

#[test]
#[ignore = "read-only Halo 3 editing kit and FMOD banks (BLAM_TEST_H3EK)"]
fn halo3_warthog_engine_loops_play_decoded_pcm_and_stop_on_reset() {
    check_warthog(GameId::Halo3, WARTHOG, HALO3_ENGINES);
}

#[test]
#[ignore = "read-only Halo 3: ODST editing kit and FMOD banks (BLAM_TEST_ODSTEK)"]
fn odst_warthog_engine_loops_play_decoded_pcm_and_stop_on_reset() {
    check_warthog(GameId::Halo3Odst, WARTHOG, HALO3_ENGINES);
}

#[test]
#[ignore = "read-only Halo: Reach editing kit and FMOD banks (BLAM_TEST_HREK)"]
fn reach_warthog_engine_loops_play_decoded_pcm_and_stop_on_reset() {
    check_warthog(GameId::HaloReach, REACH_WARTHOG, REACH_ENGINES);
}

#[derive(Default)]
struct Playback {
    energy: f64,
    tail_energy: f64,
    starts: Vec<(u32, RequestId, PieceKind)>,
    bodies: Vec<(RequestId, QueueGeneration, u32, MediaId)>,
    feedback: Vec<PlaybackFeedback>,
}

impl Playback {
    fn record(&mut self, ops: &[SoundOp]) {
        for op in ops {
            let (request, generation, pieces) = match op {
                SoundOp::Start {
                    request,
                    role,
                    generation,
                    pieces,
                    ..
                } => {
                    assert_eq!(role.producer, ProducerKind::Attachment, "{role:?}");
                    self.starts.push((role.ordinal, *request, pieces.first().expect("a start has a piece").kind));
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
            self.bodies.extend(
                pieces
                    .iter()
                    .filter(|piece| piece.kind == PieceKind::Loop)
                    .map(|piece| (*request, *generation, piece.seq, piece.media)),
            );
        }
    }

    fn assert_silent(&self) {
        assert!(
            self.starts.is_empty(),
            "inactive Warthog starts: {:?}",
            self.starts
        );
        assert_eq!(
            self.energy, 0.0,
            "the inactive Warthog should render silence"
        );
    }

    fn assert_ended(&self, requests: [RequestId; 3]) {
        assert!(self.starts.iter().all(|(_, _, kind)| *kind == PieceKind::Out), "only authored outs can start during release: {:?}", self.starts);
        for request in requests {
            assert!(
                self.feedback.iter().any(|event| matches!(
                    event, PlaybackFeedback::Ended { request: ended, .. } if *ended == request
                )),
                "engine request {request:?} did not end"
            );
        }
    }
}

fn check_warthog(game: GameId, warthog_path: &str, engines: [(u32, &str); 3]) {
    const DRIVER: &str = JeepExports::CONTROL;
    const POWER: &str = JeepExports::POWER;
    const SOUND_POWER: &str = "sound_engine_power";
    const GEOMETRY_ID: u64 = 1;

    let root = test_kits::kit_tags(game);
    let vehicle_file = root.join(format!("{}.vehicle", warthog_path.replace('\\', "/")));
    if !vehicle_file.is_file() {
        test_kits::skip_missing(test_kits::kit_var(game).unwrap(), &vehicle_file);
        return;
    }
    // The scene's media resolver takes the tags root. The bank belongs beside
    // that tree at <kit>/fmod/pc/sfx.fsb.
    let bank = bank_path_from_tags_root(&root);
    assert!(
        bank.is_file(),
        "missing installed FMOD bank: {}",
        bank.display()
    );

    let tags = loose_tags(&root, game, test_kits::definitions());
    let vehicle = tags
        .read_tag_shared("vehicle", warthog_path)
        .expect("read the Warthog");
    let jeep = JeepEngine::read(game, &vehicle).expect("powered human jeep");
    assert_eq!(jeep.maximum_angular_velocity, 9.5);
    let functions = read_object_rest_definition(&tags, &vehicle, game)
        .functions
        .expect("read the Warthog's function graph");
    let engine = functions
        .functions
        .iter()
        .find(|f| f.export == SOUND_POWER)
        .expect("read the authored sound engine function");
    assert_eq!(engine.import, POWER);
    assert_eq!(engine.turn_off_with, DRIVER);
    assert!(functions.type_exports(DRIVER));
    assert!(functions.type_exports(POWER));

    let object = ObjectSceneInput {
        group: "vehicle",
        path: warthog_path,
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
    .expect("prepare the Warthog's sound scene")
    .plan;
    let warthog = plan
        .owners
        .iter()
        .find(|owner| owner.definition.as_deref() == Some(warthog_path))
        .expect("plan the Warthog's owner");
    let engine_bodies = engines.map(|(ordinal, name)| {
        let directory = format!(r"sound\vehicles\warthog\{name}");
        let attachment = warthog.attachments.iter()
            .find(|attachment| u32::from(attachment.ordinal) == ordinal)
            .unwrap_or_else(|| panic!("missing Warthog attachment {ordinal}"));
        assert_eq!(attachment.looping, format!(r"{directory}\{name}"));
        assert_eq!(attachment.primary_scale.as_deref(), Some(SOUND_POWER));
        assert_eq!(attachment.primary_rest, None);
        assert_eq!(attachment.turn_off_with.as_deref(), Some(DRIVER));
        // Reach's two sides switch to their loaded loop by the throttle.
        let loaded = (game == GameId::HaloReach && name != ENGINE_LOD).then_some(JeepExports::ABS_THROTTLE);
        assert_eq!(attachment.alternate_function.as_deref(), loaded, "{name}");

        let body = format!(r"{directory}\track1\loop");
        let mut media_ids = HashSet::new();
        for media in plan.media.iter().filter(|media| media.stamp.tag == body) {
            assert!(
                matches!(
                    &media.source,
                    MediaSource::Fmod {
                        tags_root, subsound_id: Some(_), allow_name_fallback: false, audition: false, ..
                    } if bank_path_from_tags_root(tags_root) == bank
                ),
                "{body} did not plan exact-id playback from {}: {:?}",
                bank.display(),
                media.source
            );
            media_ids.insert(media.id);
        }
        assert!(!media_ids.is_empty(), "missing engine body {body}");
        (ordinal, media_ids)
    });

    let host_inputs = owner_inputs(&plan);
    let names = &host_inputs
        .iter()
        .find(|owner| owner.level_object.is_none())
        .expect("the standalone host asks for functions")
        .functions;
    assert!(!names.iter().any(|name| name == DRIVER), "the engine's own value carries its gate");
    assert!(names.iter().any(|name| name == SOUND_POWER));
    let evaluate = |inputs: &FunctionInputs, time, occupied, expected_power: f32| {
        let values = functions.values_with_activity(inputs, GEOMETRY_ID, names, time, 0);
        let gate = functions.values_with_activity(inputs, GEOMETRY_ID, &[DRIVER.to_owned()], time, 0);
        for (values, wanted, expected_value) in [
            (&gate, DRIVER, if occupied { 1.0 } else { 0.0 }),
            (&values, SOUND_POWER, expected_power),
        ] {
            let (_, value, active) = values.iter().find(|(name, _, _)| name == wanted).unwrap();
            assert_eq!(*active, occupied, "{wanted} = {value}");
            assert!(
                (value - expected_value).abs() < 1e-5,
                "{wanted} = {value}, expected {expected_value}"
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
    let rate = clock.tick_rate();
    assert_eq!(rate, 60.0);
    let frames_per_tick = u64::from(MIX_RATE) / ticks_per_second;
    // LOD's authored don't-play/attack distances are 10/20, while
    // the stereo pair ends at 40. Listen inside the overlap of all three.
    let listener = ListenerState {
        position: [-21.0, 0.0, 0.0],
        ..ListenerState::default()
    };
    let events = StepEvents::default();
    let mut ready = HashSet::new();
    let mut run = |ticks: u64, inputs: &FunctionInputs, occupied, scale| {
        let pose = OwnerPose {
            owner: OwnerRef::Root,
            transform: warthog.transform,
            markers: Vec::new(),
            functions: evaluate(inputs, clock.seconds() as f32, occupied, scale),
            node_zero: warthog.node_zero,
            teleported: false,
            speed: None,
        };
        let mut playback = Playback::default();
        let mut block_feedback = Vec::new();
        for tick in 0..ticks {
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
            playback.record(&batch.ops);
            session
                .submit(batch)
                .expect("submit the Warthog sound step");
            for sample in render_offline(&mut session, frames_per_tick, BLOCK_FRAMES) {
                assert!(sample.is_finite(), "non-finite Warthog PCM");
                let energy = f64::from(sample).powi(2);
                playback.energy += energy;
                if ticks - tick <= ticks_per_second {
                    playback.tail_energy += energy;
                }
            }
            session.drain_feedback(&mut block_feedback);
            for event in &block_feedback {
                match event {
                    PlaybackFeedback::MediaReady { media, frames, .. } if *frames > 0 => {
                        ready.insert(*media);
                    }
                    PlaybackFeedback::MediaFailed { .. } => {
                        panic!("Warthog media failed: {event:?}")
                    }
                    _ => {}
                }
            }
            let reply = world.feedback(&block_feedback);
            if !reply.is_empty() {
                playback.record(&reply.ops);
                session
                    .submit(reply)
                    .expect("submit Warthog playback feedback");
            }
            playback.feedback.append(&mut block_feedback);
        }
        if ticks > 1 {
            eprintln!("{game:?} {ticks} ticks controlled={occupied} sound power={scale} energy={:.6} final second={:.6} starts={:?} live={}",
                playback.energy, playback.tail_energy, playback.starts, world.snapshot().live_requests);
        }
        playback
    };
    let assert_playing = |playback: &Playback| {
        // Each side has an independent intro request, and one loop request
        // for each of the two overlapping pitch ranges that hold this
        // power's pitch (761 cents: 65..802 and 602..1068). The LOD track
        // goes straight to its one-range loop, with no intro or outro.
        assert_eq!(playback.starts.len(), 7, "{:?}", playback.starts);
        for &(ordinal, name) in &engines {
            let kinds: Vec<_> = playback.starts.iter().filter(|s| s.0 == ordinal).map(|s| s.2).collect();
            if name == ENGINE_LOD {
                assert_eq!(kinds, [PieceKind::Loop], "{name}");
            } else {
                assert_eq!(kinds, [PieceKind::In, PieceKind::Loop, PieceKind::Loop], "{name}");
            }
        }
        assert!(
            playback.tail_energy > 1e-3,
            "no sustained engine PCM in the final second"
        );
        engine_bodies.each_ref().map(|(ordinal, media)| {
            let (_, request, _) = playback.starts.iter().find(|(slot, _, kind)| slot == ordinal && *kind == PieceKind::Loop)
                .unwrap_or_else(|| panic!("engine attachment {ordinal} did not start"));
            let recording = playback.bodies.iter().find_map(|(body_request, generation, seq, recording)| {
                (body_request == request && media.contains(recording) && playback.feedback.iter().any(|event| matches!(
                    event, PlaybackFeedback::PieceStarted {
                        request: started, generation: started_generation, seq: started_seq, ..
                    } if started == request && started_generation == generation && started_seq == seq
                )))
                .then_some(*recording)
            }).unwrap_or_else(|| panic!("engine attachment {ordinal} did not play its loop body"));
            (*request, recording)
        })
    };

    let mut inputs = FunctionInputs::new();
    let mut drive = JeepDrive { controlled: true, ..Default::default() };
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, rate)));
    let _ = evaluate(&inputs, 0.0, true, 0.0); // Occupied at zero power is still active.
    inputs.set_jeep(GEOMETRY_ID, None);
    run(ticks_per_second / 2, &inputs, false, 0.0).assert_silent();
    drive = JeepDrive { controlled: false, angular_velocity: 4.75, seat_power: 1.0, ..Default::default() };
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, rate)));
    run(ticks_per_second / 2, &inputs, false, 0.0).assert_silent();

    drive.controlled = true;
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, rate)));
    let started = assert_playing(&run(4 * ticks_per_second, &inputs, true, 0.543893));
    eprintln!("{game:?} decoded bodies {started:?}");
    drive.shift_counter = Some(0);
    for counter in 0..=28 {
        let sample = jeep.sample(drive, rate);
        inputs.set_jeep(GEOMETRY_ID, Some(sample));
        let expected = engine.function.evaluate(sample.engine_power, 1.0);
        let shifting = run(1, &inputs, true, expected);
        // The pitch dips and comes back, so a side may drop a pitch range
        // and start it again. Nothing else starts.
        assert!(
            shifting.starts.iter().all(|(ordinal, _, kind)| *kind == PieceKind::Loop && engines.iter().any(|(slot, name)| slot == ordinal && *name != ENGINE_LOD)),
            "shift restarted the engine: {:?}",
            shifting.starts
        );
        if matches!(counter, 0 | 6 | 14 | 28) {
            eprintln!("{game:?} shift {counter}: engine {}, mapped {expected}, PCM energy {}", sample.engine_power, shifting.energy);
        }
        drive.advance(1, rate);
    }
    assert_eq!(drive.shift_counter, None);

    drive.controlled = false; // Leave engine power supplied.
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, rate)));
    run(5 * ticks_per_second, &inputs, false, 0.0)
        .assert_ended(started.map(|(request, _)| request));
    run(ticks_per_second / 2, &inputs, false, 0.0).assert_silent();

    drive.controlled = true;
    drive.seat_power = 0.01;
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, rate)));
    let restarted = assert_playing(&run(4 * ticks_per_second, &inputs, true, 0.543893));
    for ((before, _), (after, _)) in started.into_iter().zip(restarted) {
        assert_ne!(before, after, "restart reused an ended request");
    }

    inputs.set_jeep(GEOMETRY_ID, None);
    run(5 * ticks_per_second, &inputs, false, 0.0)
        .assert_ended(restarted.map(|(request, _)| request));
    run(ticks_per_second / 2, &inputs, false, 0.0).assert_silent();
    for (_, recording) in started.into_iter().chain(restarted) {
        assert!(
            ready.contains(&recording),
            "engine loop body {recording:?} did not decode"
        );
    }
    assert_eq!(world.snapshot().live_requests, 0);
    assert!(
        session
            .snapshot(id)
            .expect("the world remains installed")
            .requests
            .is_empty()
    );
}
