//! Opt-in, device-free audition and scene ownership benchmark on installed MCC kits.

use std::time::Instant;

use blam_audio::media::MediaService;
use blam_audio::offline::render_offline;
use blam_audio::session::{AudioSession, SessionConfig};
use blam_audio::{BLOCK_FRAMES, MIX_RATE};
use blam_sim::game::world_clock::{Discontinuity, Tick, TickTime};
use blam_sim::sound::sound_commands::{
    Piece, PieceKind, PlaybackFeedback, SilenceReason, SoundBatch, SoundOp, VoiceParams,
};
use blam_sim::sound::sound_definitions::read_wwise_sound_events;
use blam_sim::sound::sound_ids::{OwnerId, ProducerKind, QueueGeneration, RequestId, RoleId, WorldId};
use blam_sim::sound::sound_media::{MediaRef, ResourceStamp, wwise_package_dir, wwise_short_id};
use blam_sim::tag_files::test_kits::kit;
use blam_tags::game::GameId;

use super::*;
use crate::core::test_kits;

struct Fixture {
    game: GameId,
    path: &'static str,
    seconds: f64,
    subsound: Option<u32>,
}

const FIXTURES: [Fixture; 7] = [
    Fixture {
        game: GameId::HaloCe,
        path: "sound/music/anfast/anfast.sound",
        seconds: 93.62,
        subsound: None,
    },
    Fixture {
        game: GameId::Halo2,
        path: "sound/cinematics/01_spacestation/x01/music/x01_01_mus.sound",
        seconds: 106.48,
        subsound: None,
    },
    Fixture {
        game: GameId::Halo3,
        path: "sound/music/numbers/5_full_nl/track1/loop.sound",
        seconds: 170.74,
        subsound: Some(0xbb02_b70e),
    },
    Fixture {
        game: GameId::Halo3Odst,
        path: "sound/music/atlas/misc/variation1a_nl/track1/loop.sound",
        seconds: 193.98,
        subsound: Some(0x40b4_377f),
    },
    Fixture {
        game: GameId::HaloReach,
        path: "sound/music/poignant/cv/track1/loop.sound",
        seconds: 295.86,
        subsound: Some(0x0567_59f7),
    },
    Fixture {
        game: GameId::Halo4,
        path: "sound/environments/solo/m060/amb_m60_final/amb_m60_ac/ambience/events/amb_m60_ac_new_area_27_outside_infinity_in.sound",
        seconds: 56.85,
        subsound: None,
    },
    Fixture {
        game: GameId::Halo2Amp,
        path: "sound/sway/environments/warlock/sfx/ambience/ca_war_amb_hell_lp_start.sound",
        seconds: 54.31,
        subsound: None,
    },
];

#[test]
#[ignore = "real MCC kits; set BABOON_AUDIO_LIFECYCLE to one MCC game ID or all"]
fn benchmark_real_kit_audio_lifecycle() {
    let selection = std::env::var("BABOON_AUDIO_LIFECYCLE")
        .expect("set BABOON_AUDIO_LIFECYCLE to an MCC game ID or all");
    let fixtures: Vec<_> = FIXTURES.iter()
        .filter(|fixture| selection == "all" || selection == fixture.game.as_str())
        .collect();
    assert!(!fixtures.is_empty(), "unknown MCC game ID {selection:?}");
    for fixture in fixtures {
        benchmark_fixture(fixture);
    }
}

fn fixture_media(fixture: &Fixture) -> PlannedMedia {
    let root = test_kits::kit_tags(fixture.game);
    let path = root.join(fixture.path);
    let kit_var = test_kits::kit_var(fixture.game).unwrap();
    assert!(path.is_file(), "set {kit_var} to the kit's tags folder; missing {}", path.display());
    let kit = kit(fixture.game).unwrap_or_else(|| panic!("cannot read {}", root.display()));
    let sound = TagReference {
        group: Some(u32::from_be_bytes(*b"snd!")),
        path: fixture.path.strip_suffix(".sound").unwrap().replace('/', "\\"),
    };
    if matches!(fixture.game, GameId::Halo4 | GameId::Halo2Amp) {
        // The page's event builder is private to the editor. Resolve the authored
        // event through the same audition worker rather than feed it a loose WEM.
        let tag = kit.tags().raw(&sound).expect("read the Wwise sound tag");
        let events = read_wwise_sound_events(&tag.tag);
        assert!(!events.external_source, "fixture should play a bank recording");
        let event: Arc<str> = Arc::from(events.event.expect("authored Wwise event"));
        let event_id = wwise_short_id(&event);
        let stamp = Arc::new(ResourceStamp {
            source: Arc::from(root.to_str().expect("Unicode tags folder")),
            tag: Arc::from(sound.path.as_str()),
            language: None,
            edition: false,
        });
        let place = (0, 0, 0);
        let content = StableHasher::default().u64(u64::from(event_id)).str(&event).finish();
        return PlannedMedia {
            media: Arc::new(MediaRef {
                id: MediaRef::id_of(&stamp, place, content),
                stamp,
                source: MediaSource::WwiseEvent {
                    packages: Arc::from(wwise_package_dir(&root)),
                    event,
                    event_id,
                    language: None,
                    external: None,
                },
                content,
                sample_count: None,
                marker_chunk_ends: None,
                reach_chunks: Vec::new(),
                place,
            }),
            localized: None,
        };
    }

    let params = SoundParams::default();
    let mut media = resolve_named(&kit, &sound, &params)
        .unwrap_or_else(|error| panic!("{}: {error}", fixture.path));
    if let Some(expected) = fixture.subsound {
        let exact = |source: &MediaSource| matches!(
            source,
            MediaSource::Fmod { subsound_id: Some(id), allow_name_fallback: false, .. }
                if *id == expected
        );
        if !exact(&media.media.source) {
            let definition = kit.tags().runtime::<SoundDefinition>(&sound, &params)
                .expect("read the FMOD sound definition");
            let recording = definition.media.iter().find(|recording| exact(&recording.source))
                .unwrap_or_else(|| panic!("{} has no subsound {expected:#010x}", fixture.path));
            let mut recording = recording.for_audition();
            // The other permutations use the same class and language as the first.
            if let (
                MediaSource::Fmod { language, .. },
                MediaSource::Fmod { language: routed, .. },
            ) = (&mut recording.source, &media.media.source) {
                *language = routed.clone();
            }
            media.media = Arc::new(recording);
        }
        assert!(matches!(
            &media.media.source,
            MediaSource::Fmod { subsound_id: Some(id), allow_name_fallback: false, audition: true, .. }
                if *id == expected
        ), "expected FMOD subsound {expected:#010x}, got {:?}", media.media.source);
    }
    media
}

fn drain_jobs(audio: &mut AudioState, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(90);
    while audio.jobs.running > 0 {
        let done = audio.jobs.receive.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|error| panic!("audition worker did not finish: {error}; {:?}", audio.status_text()));
        audio.apply_job(done, ctx);
    }
}

fn ready_preview<'a>(audio: &'a AudioState, owner: &SoundOwner) -> &'a Arc<Waveform> {
    match &audio.preview_for(owner).expect("audition preview").state {
        PreviewState::Ready(waveform) => waveform,
        PreviewState::Failed(error) => panic!("{}: {error}", owner.key),
        PreviewState::Pending => panic!("{}: preview did not finish", owner.key),
    }
}

fn scene_recording(library: &MediaLibrary, audition: &PlannedMedia) -> PlannedMedia {
    if let MediaSource::WwiseEvent { packages, event, event_id, language, external } = &audition.media.source {
        let banks = EventBanks::open(library, packages, language.as_deref()).expect("open Wwise packages");
        banks.recordings(event, *event_id, external.as_ref()).expect("resolve Wwise event")
            .into_iter().next().expect("event recording")
    } else {
        audition.clone()
    }
}

fn benchmark_fixture(fixture: &Fixture) {
    let total_started = Instant::now();
    let ctx = egui::Context::default();
    let library = scene::library(&ctx);
    let mut audio = AudioState { silent_output: true, ..Default::default() };
    let audition = fixture_media(fixture);
    let owner = SoundOwner { kit: KitId(1), key: fixture.path.to_owned() };
    let other = SoundOwner { kit: KitId(2), key: owner.key.clone() };
    let clip = || fixture.path.to_owned();
    let play = || SoundAction::Play {
        source: ClipSource::Media(audition.clone()),
        label: clip(),
    };

    let cold_started = Instant::now();
    SoundRequests::new(&mut audio.pending, Some(owner.clone())).preview_clip(play(), clip());
    SoundRequests::new(&mut audio.pending, Some(other.clone())).preview_clip(play(), clip());
    audio.process(&ctx);
    drain_jobs(&mut audio, &ctx);
    let cold = cold_started.elapsed();
    let waveform = ready_preview(&audio, &owner);
    assert!(Arc::ptr_eq(waveform, ready_preview(&audio, &other)), "duplicate waveform summaries");
    let summary_bytes = waveform.summary_bytes();
    let cold_pressure = library.pressure();
    assert!(cold_pressure.encoded_bytes > 0);
    let summary = Arc::downgrade(waveform);
    assert!(Arc::ptr_eq(waveform.clip(), ready_preview(&audio, &other).clip()),
        "the two cold previews did not share one PCM buffer");
    assert_eq!(library.stats().decodes, 1, "the two cold previews decoded the same PCM twice");
    assert!(audio.now_playing().is_none(), "a preview started playback");
    let (frames, rate, channels, pcm_bytes) = (
        waveform.frames(), waveform.clip().sample_rate, waveform.channels(), waveform.clip().bytes(),
    );
    let seconds = waveform.duration_secs();
    assert!((seconds - fixture.seconds).abs() < 0.75, "{}: expected {:.2}s, got {seconds:.3}s", fixture.path, fixture.seconds);
    assert_eq!(waveform.clip().samples.len() as u64, frames * u64::from(channels));
    // Compare against a separate checkout without holding a second recording
    // in memory. Only the explicit reference run creates temporary PCM.
    if let Some(dir) = std::env::var_os("BABOON_AUDIO_REFERENCE") {
        use std::io::{Read, Write};
        let path = std::path::PathBuf::from(dir).join(fixture.game.as_str());
        let record = std::env::var_os("BABOON_AUDIO_RECORD_REFERENCE").is_some();
        let mut file = std::fs::OpenOptions::new().read(!record).write(record).create_new(record).open(path).unwrap();
        let mut block = [0u8; 16384];
        for (i, samples) in waveform.clip().samples.chunks(8192).enumerate() {
            let bytes = &mut block[..samples.len() * 2];
            if record {
                for (out, sample) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
                    out.copy_from_slice(&sample.to_le_bytes());
                }
                file.write_all(bytes).unwrap();
            } else {
                file.read_exact(bytes).unwrap();
                assert!(bytes.as_chunks::<2>().0.iter().zip(samples).all(|(b, s)| *b == s.to_le_bytes()), "PCM disagreement in block {i}");
            }
        }
        if !record {
            assert_eq!(file.read(&mut block).unwrap(), 0);
            eprintln!("matched_samples={} ", waveform.clip().samples.len());
        }
    }
    let original_pcm = Arc::downgrade(&waveform.clip().samples);

    let warm_started = Instant::now();
    SoundRequests::new(&mut audio.pending, Some(owner.clone())).play_clip(play(), clip());
    audio.process(&ctx);
    drain_jobs(&mut audio, &ctx);
    let warm = warm_started.elapsed();
    let voice = audio.voice.as_ref().expect("audition reached the silent sink");
    assert!(voice.is_playing());
    assert_eq!(voice.owner.as_ref(), Some(&owner));
    assert!(Arc::ptr_eq(&voice.waveform, ready_preview(&audio, &owner)));
    assert!(Arc::ptr_eq(voice.waveform.clip(), ready_preview(&audio, &other).clip()));
    assert_eq!(library.stats().decodes, 1, "warm auditions decoded the same PCM again");

    // Pick two adjacent audible quarters near the middle, so silence cannot
    // hide a bad seek or a stopped scene. These times convert to exact frames.
    let rate_frames = u64::from(rate);
    assert_eq!(rate_frames % 4, 0);
    let middle = frames / rate_frames / 2;
    let start_seconds = (middle - 4..=middle + 4).max_by_key(|second| {
        let start = second * rate_frames;
        let quarter = rate_frames / 4;
        let level = |first| {
            let peak = voice.waveform.peak(0, first, first + quarter).unwrap();
            i32::from(peak.max).max(-i32::from(peak.min))
        };
        level(start).min(level(start + quarter))
    }).unwrap();
    let start = start_seconds * rate_frames;
    let seek = start + rate_frames / 4;
    let end = start + rate_frames / 2;
    let (start_seconds, seek_seconds, end_seconds) = (
        start_seconds as f64, seek as f64 / f64::from(rate), end as f64 / f64::from(rate),
    );
    let source_slice = |waveform: &Waveform, first: u64, last: u64| -> Vec<i16> {
        let stride = usize::from(channels);
        let samples = &waveform.clip().samples[first as usize * stride..last as usize * stride];
        blam_tags::audio::downmix_to_stereo(samples, stride)
    };
    let at_seek = source_slice(&voice.waveform, seek, end);
    let at_wrap = source_slice(&voice.waveform, start, start + 16);
    assert!(at_seek.iter().chain(&at_wrap).any(|&sample| sample != 0), "silent PCM probe");
    let mut pcm = PcmSource::new(&voice.waveform, voice.samples.clone(), voice.shared.clone(), 0);
    let pcm_started = Instant::now();
    let mut transport = SoundRequests::new(&mut audio.pending, Some(owner.clone()));
    transport.push_for_clip(SoundAction::SetRegion(Some((start_seconds, end_seconds))), clip());
    transport.push_back(SoundAction::SetLooping(true));
    transport.push_for_clip(SoundAction::Seek(seek_seconds), clip());
    audio.process(&ctx);
    assert_eq!(audio.playback(Some(&owner)).unwrap().position, seek_seconds);
    assert!(pcm.by_ref().take(at_seek.len() + at_wrap.len()).eq(at_seek.iter().chain(&at_wrap).copied()),
        "audition PCM differs across the seek or loop seam");
    assert_eq!(audio.voice.as_ref().unwrap().position(), start + 16);
    let pcm_elapsed = pcm_started.elapsed();
    drop(pcm);

    let scene_started = Instant::now();
    let media = scene_recording(&library, &audition);
    let world = WorldId::default();
    let request = RequestId { world, serial: 1 };
    let piece = Piece {
        seq: 0, media: media.media.id, kind: PieceKind::Loop, gain_db: 0.0, pitch_cents: 0.0,
        fade_in_ms: 0.0, overlap_ms: 0.0, start_frame: start, choice: Default::default(),
    };
    let mut session = AudioSession::new(SessionConfig::default(), MediaService::new(library.clone()));
    session.set_world_game(world, fixture.game);
    session.submit(SoundBatch {
        world, epoch: 0, sequence: 1, from: Tick(0), to: Tick(1), tick_rate: 60.0,
        discontinuity: Some(Discontinuity::Start), scope: Default::default(),
        ops: vec![
            SoundOp::RegisterMedia(media),
            SoundOp::Start {
                request,
                role: RoleId {
                    owner: OwnerId { world, ..Default::default() },
                    producer: ProducerKind::Attachment, ordinal: 0, part: 0,
                },
                at: TickTime::at(Tick(0)),
                voice: VoiceParams { persistent: true, ..Default::default() },
                generation: QueueGeneration(0),
                pieces: vec![piece],
            },
        ],
    }).expect("start a scene owner on the audition's cached recording");
    let render_frames = u64::from(MIX_RATE) / 4;
    let mixed = render_offline(&mut session, render_frames, BLOCK_FRAMES);
    assert!(mixed.iter().all(|sample| sample.is_finite()));
    assert!(mixed.iter().any(|sample| sample.abs() > 1e-5), "silent scene mix");
    let mut feedback = Vec::new();
    session.drain_feedback(&mut feedback);
    assert!(feedback.iter().any(|event| matches!(event,
        PlaybackFeedback::PieceStarted { request: started, seq: 0, .. } if *started == request
    )), "scene never started its recording: {feedback:?}");
    assert_eq!(session.media().stats().pinned, 1);
    assert_eq!(library.stats().decodes, 1, "scene did not use the audition's cached PCM");
    assert_eq!(library.pressure().encoded_bytes, cold_pressure.encoded_bytes);
    assert_eq!(library.pressure().pinned_bytes, pcm_bytes);
    assert_eq!(library.release_inactive(), 0, "live owners must keep the clip");
    let scene_elapsed = scene_started.elapsed();

    audio.follow_tabs(|tab| tab == &owner);
    assert!(audio.preview_for(&other).is_none());
    assert!(audio.playback(Some(&owner)).unwrap().playing);
    audio.follow_tabs(|_| false);
    assert!(audio.now_playing().is_none() && audio.preview_for(&owner).is_none());
    assert!(audio.regions.is_empty());
    assert_eq!(library.pressure().pinned_bytes, pcm_bytes, "closing audition released scene PCM");
    assert_eq!(library.release_inactive(), 0, "the scene is still using the clip");
    let mixed = render_offline(&mut session, render_frames, BLOCK_FRAMES);
    assert!(mixed.iter().all(|sample| sample.is_finite()));
    assert!(mixed.iter().any(|sample| sample.abs() > 1e-5), "closing audition stopped the scene");

    let retire_started = Instant::now();
    session.retire_world(world, 0.0);
    let _ = render_offline(&mut session, BLOCK_FRAMES as u64, BLOCK_FRAMES);
    session.drain_feedback(&mut feedback);
    assert!(feedback.iter().any(|event| matches!(event,
        PlaybackFeedback::Ended { request: ended, reason: SilenceReason::Retired, .. } if *ended == request
    )), "missing retirement feedback: {feedback:?}");
    assert!(session.worlds().is_empty());
    assert_eq!(library.pressure().pinned_bytes, 0, "a retired owner still holds PCM");
    let released = library.release_inactive();
    let retire = retire_started.elapsed();
    assert_eq!(released, pcm_bytes);
    assert_eq!(library.stats().cached_bytes, 0);
    let idle = library.pressure();
    assert_eq!((idle.fmod_sets, idle.package_sets), (0, 0), "inactive bank retention");
    assert!(original_pcm.upgrade().is_none(), "the old PCM still has an owner");
    assert!(summary.upgrade().is_none(), "waveform index kept a closed audition alive");

    let reload_started = Instant::now();
    SoundRequests::new(&mut audio.pending, Some(owner.clone())).preview_clip(play(), clip());
    audio.process(&ctx);
    drain_jobs(&mut audio, &ctx);
    let reload = reload_started.elapsed();
    let waveform = ready_preview(&audio, &owner);
    assert_eq!((waveform.frames(), waveform.clip().sample_rate, waveform.channels()), (frames, rate, channels));
    assert!(source_slice(waveform, seek, end) == at_seek && source_slice(waveform, start, start + 16) == at_wrap,
        "reopened audition decoded different PCM");
    audio.follow_tabs(|_| false);
    let released_again = library.release_inactive();
    let stats = library.stats();
    let pressure = library.pressure();
    eprintln!(
        "{} {}: {frames} frames, {rate} Hz, {channels}ch, {seconds:.2}s, pcm_bytes={pcm_bytes} summary_bytes={summary_bytes}; \
         cold={cold:?} warm={warm:?} seek_loop={pcm_elapsed:?} scene={scene_elapsed:?} \
         retire_release={retire:?} reload={reload:?} total={:?}; released={released}+{released_again}; \
         decodes={} evictions={} cached_bytes={} pinned_bytes={} queued={} running={} \
         peak_jobs={} peak_bytes={} cancelled={} discarded={} encoded_once={} fmod_sets={} package_sets={}",
        fixture.game.as_str(), fixture.path, total_started.elapsed(), stats.decodes, stats.evictions,
        stats.cached_bytes, pressure.pinned_bytes, pressure.queued, pressure.running, pressure.peak_jobs,
        pressure.peak_bytes, pressure.cancelled, pressure.discarded, cold_pressure.encoded_bytes,
        pressure.fmod_sets, pressure.package_sets,
    );
    assert_eq!(released_again, pcm_bytes);
    assert_eq!(pressure.encoded_bytes, 2 * cold_pressure.encoded_bytes);
    assert_eq!((stats.ready, stats.pending, stats.failed, stats.cached_bytes, stats.decodes), (0, 0, 0, 0, 2));
    assert_eq!((pressure.pinned_bytes, pressure.queued, pressure.running), (0, 0, 0));
    assert_eq!((pressure.peak_jobs, pressure.peak_bytes), (1, pcm_bytes));
}
