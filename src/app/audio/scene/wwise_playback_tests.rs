use std::sync::Arc;

use blam_audio::media::MediaService;
use blam_audio::offline::render_offline;
use blam_audio::session::{AudioSession, SessionConfig};
use blam_audio::wwise::ActionOutcome;
use blam_audio::{BLOCK_FRAMES, MIX_RATE};
use blam_sim::game::world_clock::{StepEvents, WorldClock};
use blam_sim::objects::object_functions::{FunctionInputs, read_object_rest_definition};
use blam_sim::sound::sound_commands::{ListenerState, PlaybackFeedback, SoundOp};
use blam_sim::sound::sound_ids::{ProducerKind, WorldId};
use blam_sim::sound::sound_media::wwise_package_dir;
use blam_sim::sound::sound_scene::{
    ObjectSceneInput, PrepareOptions, SceneInput, prepare_sound_scene,
};
use blam_sim::sound::sound_world::{OwnerPose, OwnerRef, SoundStep, SoundWorld};
use blam_sim::units::vehicle_type_human_jeep::{JeepDrive, JeepEngine};
use blam_tags::game::GameId;

use crate::core::{source::store::loose_tags, test_kits};

use super::owner_inputs;

#[test]
#[ignore = "read-only Halo 4 kit with PC Wwise packages (BLAM_TEST_H4EK)"]
fn halo4_warthog_engine_offline_playback() {
    check_offline_playback(
        GameId::Halo4,
        r"objects\vehicles\human\storm_warthog\storm_warthog",
        "play_vehicles_storm_warthog_nonplayer_engine_mikecav",
        "play_vehicles_storm_warthog_nonplayer_engine_out_mikecav",
        930_525_504,
    );
}

#[test]
#[ignore = "read-only Halo 2: Anniversary kit with PC Wwise packages (BLAM_TEST_H2AEK)"]
fn h2amp_warthog_engine_offline_playback() {
    check_offline_playback(
        GameId::Halo2Amp,
        r"objects\vehicles\h2a_warthog\h2a_warthog",
        "ca_vhcle_warthog_engine_lp_start_nonplayer",
        "ca_vhcle_warthog_engine_lp_stop_nonplayer",
        177_979_573,
    );
}

fn check_offline_playback(
    game: GameId,
    vehicle_path: &str,
    start_event: &str,
    stop_event: &str,
    loop_target: u32,
) {
    const GEOMETRY_ID: u64 = 1;
    const ENGINE_SLOT: u32 = 12;
    const TICKS_PER_SECOND: u64 = 60;

    let root = test_kits::kit_tags(game);
    let vehicle_file = root.join(format!("{}.vehicle", vehicle_path.replace('\\', "/")));
    if !vehicle_file.is_file() {
        test_kits::skip_missing(test_kits::kit_var(game).unwrap(), &vehicle_file);
        return;
    }
    let packages = wwise_package_dir(&root);
    assert!(
        packages.join("sfxbank.pck").is_file(),
        "{game:?}: missing Warthog event bank package {}/sfxbank.pck",
        packages.display(),
    );
    let tags = loose_tags(&root, game, test_kits::definitions());
    let vehicle = tags
        .read_tag_shared("vehicle", vehicle_path)
        .expect("read the Warthog");
    let engine = JeepEngine::read(game, &vehicle).expect("read the Warthog's human jeep engine");
    let functions = read_object_rest_definition(&tags, &vehicle, game)
        .functions
        .expect("read the Warthog's object function graph");
    let plan = prepare_sound_scene(
        &tags,
        SceneInput::Object(ObjectSceneInput {
            group: "vehicle",
            path: vehicle_path,
            loaded: None,
            variant: None,
            animation_graph: None,
            held_weapons: [None; 2],
        }),
        &PrepareOptions::default(),
    )
    .expect("prepare the Warthog's sound scene")
    .plan;
    let owner = plan
        .owners
        .iter()
        .find(|owner| owner.definition.as_deref() == Some(vehicle_path))
        .expect("find the Warthog's root sound owner");
    let host_inputs = owner_inputs(&plan);
    let names = &host_inputs
        .iter()
        .find(|inputs| inputs.level_object.is_none())
        .expect("find the standalone preview's object function inputs")
        .functions;

    let id = WorldId::default();
    let mut world = SoundWorld::new(id, Arc::clone(&plan));
    let mut session = AudioSession::new(SessionConfig::default(), MediaService::deterministic());
    session.set_world_game(id, game);
    let mut clock = WorldClock::for_game(game);
    assert_eq!(clock.tick_rate(), TICKS_PER_SECOND as f32);
    let frames_per_tick = u64::from(MIX_RATE) / TICKS_PER_SECOND;
    let listener = ListenerState {
        position: [
            owner.transform[9] - 5.0,
            owner.transform[10],
            owner.transform[11],
        ],
        ..ListenerState::default()
    };
    let events = StepEvents::default();
    let mut engine_posts = Vec::new();
    let mut playback_feedback = Vec::new();
    let mut run = |ticks, mut driving: Option<JeepDrive>| {
        let mut inputs = FunctionInputs::new();
        let mut feedback = Vec::new();
        let mut energy = 0.0;
        let mut samples = 0;
        for tick in 0..ticks {
            if let Some(drive) = driving.as_mut() {
                engine.audio_speed.unwrap().advance(drive, 1);
                inputs.set_jeep(GEOMETRY_ID, Some(engine.sample(*drive, clock.tick_rate())));
            }
            let pose = OwnerPose {
                owner: OwnerRef::Root,
                transform: owner.transform,
                markers: Vec::new(),
                functions: functions
                    .values_with_activity(&inputs, GEOMETRY_ID, names, clock.seconds() as f32, 0)
                    .into_iter()
                    .map(|(name, value, active)| {
                        let sample = inputs.sound_value(GEOMETRY_ID, &name, value, active);
                        (name, sample)
                    })
                    .collect(),
                node_zero: owner.node_zero,
                teleported: false,
                speed: None,
            };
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
                if let SoundOp::PostEvent {
                    request,
                    role,
                    event_name,
                    ..
                } = op
                    && role.producer == ProducerKind::Attachment
                    && role.ordinal == ENGINE_SLOT
                {
                    engine_posts.push((*request, role.owner, event_name.clone()));
                }
            }
            session.submit(batch).expect("submit Warthog sound batch");
            for sample in render_offline(&mut session, frames_per_tick, BLOCK_FRAMES) {
                assert!(sample.is_finite(), "{game:?}: non-finite Warthog PCM");
                // Measure the sustained sound, after the start or stop transient.
                if ticks - tick <= TICKS_PER_SECOND / 2 {
                    energy += f64::from(sample).powi(2);
                    samples += 1;
                }
            }
            session.drain_feedback(&mut feedback);
            let reply = world.feedback(&feedback);
            if !reply.is_empty() {
                session
                    .submit(reply)
                    .expect("submit Warthog playback feedback");
            }
            playback_feedback.append(&mut feedback);
        }
        (energy / f64::from(samples)).sqrt()
    };

    let idle_rms = run(TICKS_PER_SECOND, None);
    let drive = JeepDrive {
        controlled: true,
        angular_velocity: 4.75,
        velocity: [2.5, 0.0, 0.0],
        gear: engine.gear_ratios.iter().position(|r| *r > 0.0),
        seat_power: 1.0,
        throttle: [0.5, 0.0],
        ..Default::default()
    };
    let driving_rms = run(5 * TICKS_PER_SECOND, Some(drive));
    let released_rms = run(3 * TICKS_PER_SECOND, None);
    eprintln!("{game:?} RMS parked {idle_rms:.7}, driving {driving_rms:.7}, reset {released_rms:.7}; engine events {engine_posts:?}");

    let reports = session.wwise_reports(id);
    let diagnostics = || {
        format!(
            "{game:?} Warthog, packages {} (expected event bank 2988784439), \
             engine posts {engine_posts:?}, reports {reports:#?}, feedback {playback_feedback:#?}",
            packages.display(),
        )
    };
    let [
        (start, emitter, actual_start),
        (stop, stop_emitter, actual_stop),
    ] = engine_posts.as_slice()
    else {
        panic!("expected one engine start and one stop: {}", diagnostics());
    };
    assert_eq!(actual_start, start_event);
    assert_eq!(actual_stop, stop_event);
    assert_eq!(emitter, stop_emitter);
    let report_for = |request| {
        assert!(
            playback_feedback.iter().any(|feedback| matches!(
                feedback,
                PlaybackFeedback::WwisePosted { request: posted, .. } if *posted == request
            )),
            "Wwise did not admit {request:?}: {}",
            diagnostics(),
        );
        reports
            .iter()
            .find(|report| report.playing == request)
            .unwrap_or_else(|| panic!("no Wwise report for {request:?}: {}", diagnostics()))
    };
    let started = report_for(*start);
    assert!(
        !started.voices.is_empty()
            && started.actions.iter().any(|action| {
                action.kind == "Play"
                    && action.target == loop_target
                    && action.outcome == ActionOutcome::Executed
            }),
        "engine event did not start its authored loop: {}",
        diagnostics(),
    );
    let stopped = report_for(*stop);
    eprintln!("{game:?} voices {}, stop actions {:?}", started.voices.len(), stopped.actions);
    assert!(
        stopped.actions.iter().any(|action| {
            action.kind == "Stop"
                && action.target == loop_target
                && action.outcome == ActionOutcome::Executed
                && action
                    .detail
                    .split_once(" voices,")
                    .is_some_and(|(count, _)| count.parse::<usize>().is_ok_and(|count| count > 0))
        }),
        "engine stop did not reach a live voice under the authored loop target: {}",
        diagnostics(),
    );
    assert!(
        driving_rms > 1e-4 && driving_rms > 2.0 * idle_rms.max(released_rms),
        "expected sustained engine PCM that decays after release \
         (RMS idle {idle_rms:.6}, driving {driving_rms:.6}, released {released_rms:.6}): {}",
        diagnostics(),
    );
}
