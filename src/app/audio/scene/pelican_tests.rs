use std::sync::Arc;

use blam_audio::diagnostics::RequestSnapshot;
use blam_audio::media::MediaService;
use blam_audio::offline::render_offline;
use blam_audio::session::{AudioSession, SessionConfig};
use blam_audio::{BLOCK_FRAMES, MIX_RATE};
use blam_sim::game::world_clock::{StepEvents, WorldClock};
use blam_sim::objects::object_placement::CreationOptions;
use blam_sim::scenario::scenario_zone_state::level_load;
use blam_sim::sound::game_sound_spatialization::{Emitter, SpatialInputs, sound_distance_bounds, spatialize};
use blam_sim::sound::looping_sound_manager::SoundLookup;
use blam_sim::sound::sound_commands::{ListenerState, PieceKind, PlaybackFeedback, SoundOp};
use blam_sim::sound::sound_environment_definitions::listener_cluster;
use blam_sim::sound::sound_ids::{ProducerKind, WorldId};
use blam_sim::sound::sound_scene::{PrepareOptions, SceneInput, prepare_sound_scene};
use blam_sim::sound::sound_world::{SoundStep, SoundWorld};
use blam_tags::game::GameId;
use blam_tags::math::matrix_math::transform_point;

use crate::core::{source::store::loose_tags, test_kits};

#[test]
#[ignore = "read-only Halo CE editing kit (BLAM_TEST_HCEEK)"]
fn ce_b30_pelican_fades_with_altitude_and_cuts_out_beyond_range() {
    const B30: &str = r"levels\b30\b30";
    const PELICAN: &str = r"vehicles\pelican\pelican";
    const ENGINE: &str = r"sound\sfx\vehicles\pelican_engine";
    const ENGINE_ATTACHMENT: u16 = 2;
    let root = test_kits::hceek_tags();
    let scenario = root.join("levels/b30/b30.scenario");
    if !scenario.is_file() {
        test_kits::skip_missing("BLAM_TEST_HCEEK", &scenario);
        return;
    }

    let game = GameId::HaloCe;
    let tags = loose_tags(&root, game, test_kits::definitions());
    let level = level_load(&tags, B30, None, &CreationOptions::default()).expect("load b30's initial BSP");
    let mut plan = prepare_sound_scene(&tags, SceneInput::Level(&level), &PrepareOptions::default())
        .expect("prepare b30's real sound scene")
        .plan;

    // Keep the initial editor roster. Prefer the named insertion craft;
    // among other stock placements, use the highest one for this ascent.
    let owner = plan
        .owners
        .iter()
        .filter(|owner| {
            owner.level_object.is_some()
                && owner.definition.as_deref().is_some_and(|path| path.eq_ignore_ascii_case(PELICAN))
        })
        .max_by(|a, b| {
            let insertion = |name: Option<&str>| name.is_some_and(|name| name.eq_ignore_ascii_case("insertion_pelican_1"));
            insertion(a.name.as_deref()).cmp(&insertion(b.name.as_deref()))
                .then_with(|| a.transform[11].total_cmp(&b.transform[11]))
        })
        .expect("the initial b30 roster contains a stock Pelican");
    let attachment = owner.attachments.iter().find(|a| a.ordinal == ENGINE_ATTACHMENT)
        .expect("the Pelican has its engine attachment");
    let looping = plan.looping(&attachment.looping).expect("read the Pelican engine loop");
    assert!(
        looping.tracks.iter().any(|track| track.r#loop.as_deref().is_some_and(|path| path.eq_ignore_ascii_case(ENGINE))),
        "Pelican attachment {ENGINE_ATTACHMENT} must loop {ENGINE}",
    );
    let body = plan.sound(ENGINE).expect("read the real Pelican engine sound");
    assert_eq!(body.encoding, Some(0), "the engine recording is mono");
    assert!(!body.media.is_empty(), "the engine has recordings to decode");
    let bounds = sound_distance_bounds(game, &body, plan.classes.class(body.class), None);
    assert_eq!((bounds.minimum, bounds.maximum), (15.0, 75.0), "the stock engine's audibility range");

    // The wind recording shares the craft, but CE routes stereo through
    // the 2D channels. Its output goes to zero at the tag's maximum.
    let wind_attachment = owner.attachments.iter().find(|a| a.ordinal == 3).expect("Pelican wind attachment");
    let wind_loop = plan.looping(&wind_attachment.looping).expect("Pelican wind loop");
    let wind = plan.sound(wind_loop.tracks[0].r#loop.as_deref().unwrap()).expect("Pelican wind recording");
    assert_eq!(wind.encoding, Some(1));
    let class = plan.classes.class(wind.class);
    let bounds = sound_distance_bounds(game, &wind, class, None);
    assert_eq!((bounds.minimum, bounds.maximum), (3.0, 30.0));
    let wind_at = |distance| {
        let listener = ListenerState { position: [0.0, distance, 0.0], ..ListenerState::default() };
        let (voice, audible) = spatialize(game, &wind, class, &Emitter::default(), &listener, &SpatialInputs::default());
        assert!(!voice.spatialized, "a stereo sample keeps its own image");
        (voice.gain, audible)
    };
    let full = wind_at(3.0).0;
    assert!(full > 0.0 && (wind_at(16.5).0 - full * 0.5).abs() < 1e-6);
    assert_eq!(wind_at(30.0), (0.0, true));
    assert_eq!(wind_at(31.0), (0.0, false));

    let marker = attachment.marker.as_deref().filter(|name| !name.is_empty());
    let origin = if let Some(marker) = marker {
        let (_, frame) = owner.markers.iter().find(|(name, _)| name.eq_ignore_ascii_case(marker))
            .expect("the Pelican's sound marker resolves on its model");
        transform_point(&owner.transform, [frame[9], frame[10], frame[11]])
    } else {
        [owner.transform[9], owner.transform[10], owner.transform[11]]
    };
    // After establishing a valid observer, climb above the sound marker.
    // 528 world units is one mile.
    let near = 45.0;
    let just_outside = 76.0;
    let farther = 90.0;
    let high = 528.0;

    // Keep the real BSP, its PAS and the placed vehicle's root location.
    // Isolate the dry engine so no background loop or room tail can mask it.
    let ground = listener_cluster(&level, origin);
    assert!(ground.bsp_cluster.is_some());
    assert_eq!(listener_cluster(&level, [origin[0], origin[1], origin[2] + high]).bsp_cluster, None);
    assert!(plan.obstruction.as_ref().unwrap().bsps.iter().any(|b| b.sound_pas.is_some()));
    let mut pelican = owner.clone();
    pelican.attachments.retain(|attachment| attachment.ordinal == ENGINE_ATTACHMENT);
    let isolated = Arc::make_mut(&mut plan);
    isolated.owners = vec![pelican];
    isolated.environment = None;
    let id = WorldId::default();
    let events = StepEvents::default();
    let mut world = SoundWorld::new(id, plan);
    let config = SessionConfig { latency_frames: 0, ..SessionConfig::default() };
    let mut session = AudioSession::new(config, MediaService::deterministic());
    session.set_world_game(id, game);
    let mut clock = WorldClock::for_game(game);
    let ticks_per_sec = clock.tick_rate() as u64;
    let frames_per_tick = u64::from(MIX_RATE) / ticks_per_sec;

    let mut run = |ticks: u64, height: f32| {
        let position = [origin[0], origin[1], origin[2] + height];
        let listener = ListenerState { position, ..ListenerState::default() };
        let listener_cluster = listener_cluster(&level, position);
        let mut energy = 0.0;
        let mut ops = Vec::new();
        for tick in 0..ticks {
            let batch = world.advance(&SoundStep {
                step: clock.advance_ticks(1),
                listener,
                listener_teleported: tick == 0,
                listener_cluster,
                owners: &[],
                removed: &[],
                skipped: &[],
                events: &events,
                weather: None,
                raining: None,
                underwater: None,
            });
            for op in &batch.ops {
                if let SoundOp::Start { role, .. } = op {
                    assert_eq!((role.producer, role.ordinal), (ProducerKind::Attachment, u32::from(ENGINE_ATTACHMENT)));
                }
                if matches!(op, SoundOp::Start { .. } | SoundOp::SetGain { .. }) {
                    ops.push(op.clone());
                }
            }
            session.submit(batch).expect("submit the b30 sound step");
            for sample in render_offline(&mut session, frames_per_tick, BLOCK_FRAMES) {
                assert!(sample.is_finite(), "non-finite PCM from the Pelican");
                energy += f64::from(sample).powi(2);
            }
            let mut feedback = Vec::new();
            session.drain_feedback(&mut feedback);
            assert!(
                !feedback.iter().any(|event| matches!(event, PlaybackFeedback::MediaFailed { .. })),
                "Pelican media failed: {feedback:?}",
            );
            let reply = world.feedback(&feedback);
            if !reply.is_empty() {
                session.submit(reply).expect("submit the b30 sound feedback");
            }
        }
        let audio = session.snapshot(id).expect("the b30 sound world remains installed");
        (energy, ops, audio.requests, world.snapshot().live_requests)
    };

    let body_is_playing = |voice: &RequestSnapshot| {
        voice.piece.as_ref().is_some_and(|piece| {
            piece.kind == PieceKind::Loop.label() && piece.started_frame.is_some()
                && body.media.iter().any(|media| media.id == piece.media)
        })
    };
    let (ground_energy, _, _, _) = run(3 * ticks_per_sec, 0.0);
    assert!(ground_energy > 1e-3);
    let (near_energy, _, near_voices, _) = run(2 * ticks_per_sec, near);
    let near_voice = near_voices.iter().find(|voice| body_is_playing(voice))
        .unwrap_or_else(|| panic!("the real Pelican loop body never played: {near_voices:?}"));
    assert!(near_energy > 1e-3 && near_voice.spatialized, "the mono engine must be audible and positional");

    let tracked_engine = |voices: Vec<RequestSnapshot>| {
        voices.into_iter().find(|voice| voice.request == near_voice.request)
            .expect("the original engine request remains live during an in-flight fade")
    };
    let engine_ramp = |ops: &[SoundOp], ms: f32, target_matches: fn(f32) -> bool| {
        ops.iter().any(|op| matches!(
            op, SoundOp::SetGain { request, gain_db, ramp_ms, .. }
                if *request == near_voice.request && (*ramp_ms - ms).abs() <= 1.0 && target_matches(*gain_db)
        ))
    };
    let fades_out = |ops: &[SoundOp]| engine_ramp(ops, 2000.0, |db| db < 0.0);
    let quarter_sec = ticks_per_sec / 4;
    let (out_energy, out_ops, out_voices, _) = run(quarter_sec, just_outside);
    let out_voice = tracked_engine(out_voices);
    assert!(
        fades_out(&out_ops) && out_energy > 0.0
            && out_voice.gains.control > 0.0 && out_voice.gains.control < near_voice.gains.control,
        "crossing 75 units starts a two-second audible fade: {out_voice:?}; {out_ops:?}",
    );
    let (farther_energy, _, farther_voices, _) = run(quarter_sec, farther);
    let farther_voice = tracked_engine(farther_voices);
    let distance_ratio = out_voice.gains.spatial / farther_voice.gains.spatial;
    assert!(
        farther_energy > 0.0 && farther_voice.gains.control < out_voice.gains.control
            && (distance_ratio - farther / just_outside).abs() < 0.01,
        "mono distance gain keeps falling with inverse distance during the fade: {out_voice:?}; {farther_voice:?}",
    );

    let (recovering_energy, return_ops, recovering_voices, _) = run(quarter_sec, near);
    let recovering_voice = tracked_engine(recovering_voices);
    assert!(
        engine_ramp(&return_ops, 500.0, |db| db == 0.0) && recovering_energy > 0.0
            && recovering_voice.gains.control > farther_voice.gains.control
            && recovering_voice.gains.control < near_voice.gains.control,
        "reentry reverses the fade on the same request over half a second: {recovering_voice:?}; {return_ops:?}",
    );
    let (_, _, recovered, _) = run(ticks_per_sec / 2, near);
    assert!((tracked_engine(recovered).gains.control - near_voice.gains.control).abs() < 1e-5);

    // A failed observer lookup retains the cluster, never the old distance.
    let (tail, high_ops, high_voices, _) = run(quarter_sec, high);
    let high_voice = tracked_engine(high_voices);
    assert!(fades_out(&high_ops), "the high ascent also takes the native fade: {high_ops:?}");
    assert!(tail > 0.0 && (high_voice.gains.spatial / near_voice.gains.spatial - near / high).abs() < 0.005);
    let (_, end_ops, _, _) = run(2 * ticks_per_sec + 2 - quarter_sec, high);
    let (high_energy, held_ops, high_voices, live) = run(ticks_per_sec / 2, high);
    assert_eq!(high_energy, 0.0, "the engine must be silent at 528 units after its deadline");
    assert!(high_voices.is_empty() && live == 0, "engine requests remain out of earshot: {high_voices:?}; world live {live}");
    assert!(
        !high_ops.iter().chain(&end_ops).chain(&held_ops).any(|op| matches!(op, SoundOp::Start { .. })),
        "the engine retriggered while the listener was high: {high_ops:?}; {held_ops:?}",
    );

    let (returned_energy, restart, returned_voices, _) = run(5 * ticks_per_sec, 0.0);
    assert!(restart.iter().any(|op| matches!(
        op, SoundOp::Start { pieces, .. } if pieces[0].kind == PieceKind::Loop && pieces[0].fade_in_ms == 2000.0
    )), "re-entering after retirement should bring back the fading loop body: {restart:?}");
    eprintln!("b30 observer {:?}, engine spatial gain at 45/76/90/528 wu: {:.6}/{:.6}/{:.6}/{:.6}; energy after fade: {high_energy}",
        ground.bsp_cluster, near_voice.gains.spatial, out_voice.gains.spatial, farther_voice.gains.spatial, high_voice.gains.spatial);
    assert!(
        returned_energy > 1e-3 && returned_voices.iter().any(|voice| {
            voice.request != near_voice.request && body_is_playing(voice)
        }),
        "the Pelican must play its real loop body again when the camera returns: {returned_voices:?}",
    );
}
