use std::sync::Arc;

use blam_audio::media::MediaService;
use blam_audio::offline::render_offline;
use blam_audio::session::{AudioSession, SessionConfig};
use blam_audio::{BLOCK_FRAMES, MIX_RATE};
use blam_sim::game::world_clock::{StepEvents, WorldClock};
use blam_sim::objects::object_functions::object_functions_halo1::read_ce_object_functions;
use blam_sim::sound::sound_commands::{ListenerState, PieceKind, PlaybackFeedback, SilenceReason, SoundOp};
use blam_sim::sound::sound_ids::{ProducerKind, WorldId};
use blam_sim::sound::sound_scene::{ObjectSceneInput, PrepareOptions, SceneInput, prepare_sound_scene};
use blam_sim::sound::sound_world::{OwnerPose, OwnerRef, SoundStep, SoundWorld};
use blam_tags::game::GameId;

use crate::core::{source::store::loose_tags, test_kits};

use super::{ce_function_values_active, owner_inputs};

#[test]
#[ignore = "read-only Halo CE editing kit (BLAM_TEST_HCEEK)"]
fn ce_warthog_engine_loop_plays_decoded_pcm_and_stops_on_reset() {
    const WARTHOG: &str = r"vehicles\warthog\warthog";
    const ENGINE: &str = r"sound\sfx\vehicles\warthog_7_engine";
    const SECONDARY: &str = r"sound\sfx\vehicles\warthog_engine5";
    let root = test_kits::hceek_tags();
    let vehicle_file = root.join("vehicles/warthog/warthog.vehicle");
    if !vehicle_file.is_file() {
        test_kits::skip_missing("BLAM_TEST_HCEEK", &vehicle_file);
        return;
    }

    let game = GameId::HaloCe;
    let tags = loose_tags(&root, game, test_kits::definitions());
    let vehicle = tags
        .read_tag_shared("vehicle", WARTHOG)
        .expect("read the CE Warthog");
    let evaluator = read_ce_object_functions(&vehicle).expect("read the Warthog's object functions");
    let input_index = |option| {
        evaluator.input_names
            .iter()
            .position(|name| name.as_deref() == Some(option))
            .unwrap_or_else(|| panic!("missing Warthog input option {option:?}"))
    };
    let driver = input_index("driver seat power");
    let engine = input_index("engine hack");

    let object = ObjectSceneInput {
        group: "vehicle",
        path: WARTHOG,
        loaded: None,
        variant: None,
        animation_graph: None,
        held_weapons: [None; 2],
    };
    let plan = prepare_sound_scene(&tags, SceneInput::Object(object), &PrepareOptions::default())
        .expect("prepare the Warthog's real sound scene")
        .plan;
    let warthog = plan
        .owners
        .iter()
        .find(|owner| owner.definition.as_deref() == Some(WARTHOG))
        .expect("plan the Warthog owner");
    let attachment = warthog
        .attachments
        .iter()
        .find(|attachment| attachment.ordinal == 3)
        .expect("plan attachment 3");
    assert_eq!(attachment.looping, ENGINE);
    assert_eq!(attachment.primary_scale.as_deref(), Some("C out"));
    assert_eq!(attachment.primary_rest, None);
    assert_eq!(attachment.turn_off_with.as_deref(), Some("A out"));
    let engine_media: Vec<_> = plan
        .media
        .iter()
        .filter(|media| media.stamp.tag == ENGINE)
        .map(|media| media.id)
        .collect();
    assert!(!engine_media.is_empty(), "plan the engine loop body recording");
    // At the Drive preset both tracks start in their first (medium)
    // range. Their track gains must survive every subsequent refill.
    let check_body = |op: &SoundOp| {
        let pieces = match op {
            SoundOp::Start { pieces, .. } | SoundOp::Queue { pieces, .. } => pieces,
            _ => return,
        };
        for piece in pieces.iter().filter(|piece| piece.kind == PieceKind::Loop) {
            let media = plan.media.iter().find(|m| m.id == piece.media).unwrap();
            let (gain, natural) = match media.stamp.tag.as_str() {
                ENGINE => (0.6, 1.75),
                SECONDARY => (0.3, 1.63),
                other => panic!("unexpected Warthog body: {other}"),
            };
            assert_eq!(media.pitch_range, 0, "wrong recording: {}", media.label);
            assert!((10f32.powf(piece.gain_db / 20.0) - gain).abs() < 1e-5, "gain changed: {piece:?}");
            assert!(((piece.pitch_cents / 1200.0).exp2() * natural - 1.0).abs() < 1e-5, "pitch counted twice: {piece:?}");
        }
    };
    let host_inputs = owner_inputs(&plan);
    let names = &host_inputs
        .iter()
        .find(|owner| owner.level_object.is_none())
        .expect("the standalone host asks for functions")
        .functions;
    assert!(names.iter().any(|name| name == "c out"));
    // Only scales: `C out`'s own active bit carries its gate, `A out`.
    let scales: Vec<String> = warthog.attachments.iter().filter_map(|a| a.primary_scale.as_ref()).map(|name| name.to_ascii_lowercase()).collect();
    assert!(names.iter().all(|name| scales.contains(name)), "{names:?} of {scales:?}");

    let id = WorldId::default();
    let mut world = SoundWorld::new(id, Arc::clone(&plan));
    let mut session = AudioSession::new(SessionConfig::default(), MediaService::deterministic());
    session.set_world_game(id, game);
    let mut clock = WorldClock::for_game(game);
    let ticks_per_second = clock.tick_rate() as u64;
    let frames_per_tick = u64::from(MIX_RATE) / ticks_per_second;
    let listener = ListenerState { position: [-1.0, 0.0, 0.0], ..ListenerState::default() };
    let events = StepEvents::default();
    let mut run = |ticks, inputs: &[f32; 4], expected_active| {
        let (outputs, active) = evaluator.outputs_active(inputs, 0.0);
        assert_eq!(active[2], expected_active, "C out activity");
        if expected_active {
            assert!((outputs[2] - 0.5).abs() < 1e-6, "C out = {}", outputs[2]);
        }
        let pose = OwnerPose {
            owner: OwnerRef::Root,
            transform: warthog.transform,
            markers: Vec::new(),
            functions: ce_function_values_active(names, outputs, active),
            node_zero: None,
            teleported: false,
            speed: None,
        };
        let mut energy = 0.0;
        let mut starts = Vec::new();
        let mut feedback = Vec::new();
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
            for op in &batch.ops {
                if expected_active {
                    check_body(op);
                }
                if let SoundOp::Start { request, role, .. } = op {
                    assert_eq!((role.producer, role.ordinal), (ProducerKind::Attachment, 3));
                    starts.push((role.part, *request));
                }
            }
            session.submit(batch).expect("submit the Warthog sound step");
            for sample in render_offline(&mut session, frames_per_tick, BLOCK_FRAMES) {
                assert!(sample.is_finite(), "non-finite PCM from the Warthog scene");
                energy += f64::from(sample).powi(2);
            }
            session.drain_feedback(&mut block_feedback);
            let reply = world.feedback(&block_feedback);
            if !reply.is_empty() {
                if expected_active {
                    reply.ops.iter().for_each(check_body);
                }
                session.submit(reply).expect("submit the Warthog sound feedback");
            }
            feedback.append(&mut block_feedback);
        }
        assert!(
            !feedback.iter().any(|event| matches!(event, PlaybackFeedback::MediaFailed { .. })),
            "Warthog engine media failed: {feedback:?}",
        );
        eprintln!(
            "{ticks} ticks: seat {}, engine {}, C out {} active {}, PCM energy {energy:.6}, starts {}, live {}",
            inputs[driver], inputs[engine], outputs[2], active[2], starts.len(), world.snapshot().live_requests,
        );
        (energy, starts, feedback)
    };

    let (energy, starts, idle) = run(ticks_per_second / 2, &evaluator.inputs, false);
    assert!(
        starts.is_empty(),
        "a parked Warthog started the engine: {starts:?}"
    );
    assert_eq!(energy, 0.0, "a parked Warthog should render silence");

    let mut driving = evaluator.inputs;
    driving[driver] = 1.0;
    driving[engine] = 0.5;
    let (energy, starts, played) = run(10 * ticks_per_second, &driving, true);
    assert!(
        energy > 1e-3,
        "the active engine did not render audible PCM: energy {energy}"
    );
    assert!(
        idle.iter().chain(&played).any(|event| matches!(
            event, PlaybackFeedback::MediaReady { media, frames, .. }
                if engine_media.contains(media) && *frames > 0
        )),
        "the real Warthog engine loop body did not decode"
    );
    assert_eq!(starts.len(), 3, "one intro and two continuous tracks");
    assert!(!played.iter().any(|event| matches!(event, PlaybackFeedback::Starved { .. })));
    let intro = starts.iter().find(|(part, _)| *part == 0x1_0000).unwrap().1;
    assert!(played.iter().any(|event| matches!(event,
        PlaybackFeedback::Ended { request, reason: SilenceReason::NaturalEnd, .. } if *request == intro
    )));
    for track in [0, 1] {
        let id = starts.iter().find(|(part, _)| *part == track).unwrap().1;
        let mut last = None;
        let mut joins = 0;
        for event in &played {
            match event {
                PlaybackFeedback::PieceConsumed { request, frame, .. } if *request == id => last = Some(*frame),
                PlaybackFeedback::PieceStarted { request, frame, seq, .. } if *request == id && *seq > 0 => {
                    assert_eq!(last.take(), Some(frame - 1), "track {track} had a gap before piece {seq}");
                    joins += 1;
                }
                _ => {}
            }
        }
        assert!(joins >= 2, "track {track} needs multiple repeats to check the post-intro mix");
    }

    // Releasing the driver withdraws C out even with engine input still
    // supplied. Give both authored tracks time for their end/fade-out.
    driving[driver] = evaluator.inputs[driver];
    let (_, _, released) = run(5 * ticks_per_second, &driving, false);
    for (part, id) in starts.into_iter().filter(|(part, _)| *part < 2) {
        assert!(
            released.iter().any(|event| matches!(
                event, PlaybackFeedback::Ended { request, .. } if *request == id
            )),
            "engine track {part} request {id:?} did not terminate after releasing the driver"
        );
    }
    let (energy, starts, _) = run(ticks_per_second / 2, &evaluator.inputs, false);
    assert!(starts.is_empty(), "the inactive engine restarted: {starts:?}");
    assert_eq!(energy, 0.0, "the reset Warthog should render silence");
    // Drive again in the same world and reset both controls at once. This
    // time there is no intervening driver release to stop the tracks.
    driving[driver] = 1.0;
    let (energy, starts, _) = run(4 * ticks_per_second, &driving, true);
    assert!(!starts.is_empty() && energy > 1e-3, "the engine must restart after release");
    run(5 * ticks_per_second, &evaluator.inputs, false);
    let (energy, starts, _) = run(ticks_per_second / 2, &evaluator.inputs, false);
    assert!(starts.is_empty());
    assert_eq!(energy, 0.0);
    assert_eq!(world.snapshot().live_requests, 0);
    assert!(session.snapshot(id).expect("the same world remains installed").requests.is_empty());
}
