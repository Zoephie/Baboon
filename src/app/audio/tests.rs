use super::*;

use blam_sim::sound::sound_media::MediaRef;

fn owner(kit: u64, key: &str) -> SoundOwner {
    SoundOwner {
        kit: KitId(kit),
        key: key.to_owned(),
    }
}

fn numbered(frames: i16) -> Arc<Waveform> {
    let samples = (0..frames)
        .flat_map(|f| [f.wrapping_mul(10), f.wrapping_mul(10).wrapping_add(1)])
        .collect();
    Arc::new(Waveform::new(waveform::clip_of(samples, 2, 1000)))
}

fn pcm_source(waveform: &Waveform, looping: bool) -> (PcmSource, Arc<PlaybackShared>) {
    let shared = Arc::new(PlaybackShared::new(looping, 1.0));
    let source = PcmSource::new(waveform, waveform.clip().samples.clone(), shared.clone(), 0);
    (source, shared)
}

#[test]
fn paged_interpolation_wraps_across_evicted_loop_pages() {
    let frames = 1_200_000;
    let samples: Vec<i16> = (0..frames).flat_map(|i| {
        let s = (i % 1000) as i16 * 2;
        [s, -s]
    }).collect();
    let mut clip = waveform::clip_of(Vec::new(), 2, 48000);
    let paged = Pcm::from(samples).stereo(frames, 2).unwrap();
    assert!(paged.backing_bytes() > 0);
    let mutable = Arc::get_mut(&mut clip).unwrap();
    mutable.samples = Arc::new(paged);
    mutable.frames = frames as u64;
    let wave = Waveform::new(clip);
    let shared = Arc::new(PlaybackShared::new(true, 0.5));
    let start = 32767;
    shared.region_start.store(start, Ordering::Relaxed);
    shared.region_end.store(1_150_000, Ordering::Relaxed);
    let mut source = PcmSource::new(&wave, wave.clip().samples.clone(), shared.clone(), start);
    assert_eq!(source.by_ref().take(6).collect::<Vec<_>>(), [1534, -1534, 1535, -1535, 1536, -1536]);
    // Displace the loop head from the shared cache using another reader.
    for i in 4..36 {
        assert!(wave.clip().samples.sample(i * 65536).is_some());
    }
    shared.seek.store(1_149_999, Ordering::Relaxed);
    assert_eq!(source.by_ref().take(10).collect::<Vec<_>>(),
        [1998, -1998, 1998, -1998, 1534, -1534, 1535, -1535, 1536, -1536]);
}

/// The source plays the shared buffer in order, reports where it is a
/// whole frame at a time, takes a seek at the next frame boundary, and
/// either ends or wraps at the end.
#[test]
fn the_pcm_source_reports_position_seeks_and_loops() {
    let pcm = numbered(4);
    let (mut source, shared) = pcm_source(&pcm, false);
    assert_eq!(source.next(), Some(0));
    assert_eq!(
        shared.frame.load(Ordering::Relaxed),
        0,
        "half a frame is not a frame"
    );
    assert_eq!(source.next(), Some(1));
    assert_eq!(shared.frame.load(Ordering::Relaxed), 1);
    shared.seek.store(3, Ordering::Relaxed);
    assert_eq!(source.next(), Some(30), "the seek lands on the next frame");
    assert_eq!(source.next(), Some(31));
    assert_eq!(source.next(), None, "no loop: the sound ends");
    assert_eq!(shared.frame.load(Ordering::Relaxed), 4);

    let (mut source, shared) = pcm_source(&pcm, true);
    shared.seek.store(3, Ordering::Relaxed);
    let played: Vec<i16> = source.by_ref().take(4).collect();
    assert_eq!(played, [30, 31, 0, 1], "looping wraps to the start");
}

/// A voice with no sink — nothing is playing — still keeps a playhead the
/// player can move and read.
#[test]
fn a_stopped_voice_keeps_a_playhead_the_player_can_move() {
    let voice = Voice::new(PreparedPlay::new(numbered(1000)).unwrap(), "x".to_owned(), None, None, false, 1.0);
    voice.seek(250);
    let view = voice.view();
    assert_eq!(view.position, 0.25);
    assert_eq!(view.duration, 1.0);
    assert!(!view.playing);
    voice.seek(5000);
    assert_eq!(
        voice.view().position,
        1.0,
        "a seek past the end stops at the end"
    );
}

/// The transport in one tab does not reach another tab's sound, and each
/// tab sees only its own.
#[test]
fn transport_from_another_tab_does_not_move_this_tab_s_sound() {
    let a = owner(1, "file:a.sound");
    let b = owner(1, "file:b.sound");
    let mut audio = AudioState {
        voice: Some(Voice::new(
            PreparedPlay::new(numbered(1000)).unwrap(),
            "a".to_owned(),
            Some(a.clone()),
            None,
            false,
            1.0,
        )),
        ..Default::default()
    };
    let ctx = egui::Context::default();
    audio.pending.push_back(SoundRequest {
        owner: Some(b.clone()),
        clip: None,
        preview: false,
        action: SoundAction::Seek(0.5),
    });
    audio.process(&ctx);
    assert_eq!(audio.playback(Some(&a)).unwrap().position, 0.0);
    assert!(audio.playback(Some(&b)).is_none());

    audio.pending.push_back(SoundRequest {
        owner: Some(a.clone()),
        clip: None,
        preview: false,
        action: SoundAction::Seek(0.5),
    });
    audio.process(&ctx);
    assert_eq!(audio.playback(Some(&a)).unwrap().position, 0.5);

    // A Stop from the other tab neither stops nor rewinds this tab's sound.
    audio.pending.push_back(SoundRequest {
        owner: Some(b),
        clip: None,
        preview: false,
        action: SoundAction::Stop,
    });
    audio.process(&ctx);
    assert_eq!(audio.playback(Some(&a)).unwrap().position, 0.5);
}

/// A volume or speed that is not a number is refused: `clamp` passes a NaN
/// through, and the player showed "NaN%" and handed the sink a NaN gain.
#[test]
fn a_volume_or_speed_that_is_not_a_number_is_refused() {
    let mut audio = AudioState::default();
    for action in [SoundAction::SetVolume(0.5), SoundAction::SetVolume(f32::NAN), SoundAction::SetSpeed(2.0), SoundAction::SetSpeed(f32::INFINITY)] {
        audio.pending.push_back(SoundRequest { owner: None, clip: None, preview: false, action });
        audio.process(&egui::Context::default());
    }
    assert_eq!(audio.volume.0, 0.5);
    assert_eq!(audio.speed.0, 2.0);
}

#[test]
fn the_source_plays_a_region_and_loops_it() {
    let pcm = numbered(10);
    let (mut source, shared) = pcm_source(&pcm, false);
    shared.region_start.store(3, Ordering::Relaxed);
    shared.region_end.store(5, Ordering::Relaxed);
    shared.seek.store(3, Ordering::Relaxed);
    let played: Vec<i16> = source.by_ref().collect();
    assert_eq!(played, [30, 31, 40, 41], "the region, then stop");
    assert_eq!(shared.frame.load(Ordering::Relaxed), 5);

    let (mut source, shared) = pcm_source(&pcm, true);
    shared.region_start.store(3, Ordering::Relaxed);
    shared.region_end.store(5, Ordering::Relaxed);
    shared.seek.store(4, Ordering::Relaxed);
    let played: Vec<i16> = source.by_ref().take(6).collect();
    assert_eq!(played, [40, 41, 30, 31, 40, 41], "the region, looped");
}

#[test]
fn play_starts_at_the_playhead_inside_the_region_else_its_start() {
    assert_eq!(play_from(4, (3, 8)), 4);
    assert_eq!(play_from(1, (3, 8)), 3, "before the region");
    assert_eq!(play_from(8, (3, 8)), 3, "at its end: again from the start");
    assert_eq!(
        play_from(10, (0, 10)),
        0,
        "no region, finished: from the top"
    );
}

/// Speed steps through the sound: 2× every other frame, ½× halfway
/// between frames (not past a region's end), 0× silence with the
/// playhead held.
#[test]
fn the_source_plays_at_the_speed_set() {
    let pcm = numbered(10);
    let (source, shared) = pcm_source(&pcm, false);
    shared.speed.store(2.0f32.to_bits(), Ordering::Relaxed);
    let left: Vec<i16> = source.step_by(2).collect();
    assert_eq!(left, [0, 20, 40, 60, 80]);

    let (source, shared) = pcm_source(&pcm, false);
    shared.speed.store(0.5f32.to_bits(), Ordering::Relaxed);
    shared.region_start.store(0, Ordering::Relaxed);
    shared.region_end.store(2, Ordering::Relaxed);
    let left: Vec<i16> = source.step_by(2).collect();
    assert_eq!(
        left,
        [0, 5, 10, 10],
        "halfway between frames, held at the region's last"
    );

    let (mut source, shared) = pcm_source(&pcm, false);
    shared.speed.store(0.0f32.to_bits(), Ordering::Relaxed);
    shared.seek.store(4, Ordering::Relaxed);
    let held: Vec<i16> = source.by_ref().take(20).collect();
    assert!(held.iter().all(|sample| *sample == 0), "{held:?}");
    assert_eq!(
        shared.frame.load(Ordering::Relaxed),
        4,
        "the playhead moved at 0x"
    );
}

/// Speed is clamped to its range and reaches the sound playing now.
#[test]
fn setting_the_speed_reaches_the_sound_playing() {
    let mut audio = AudioState {
        voice: Some(Voice::new(
            PreparedPlay::new(numbered(100)).unwrap(),
            "a".to_owned(),
            None,
            None,
            false,
            1.0,
        )),
        ..Default::default()
    };
    assert_eq!(audio.speed(), 1.0, "speed starts at 1x");
    audio.pending.push_back(SoundAction::SetSpeed(7.0).into());
    audio.process(&egui::Context::default());
    assert_eq!(audio.speed(), 7.0, "a typed speed past the slider stands");
    assert_eq!(audio.voice.as_ref().unwrap().shared.speed(), 7.0);
    audio.pending.push_back(SoundAction::SetSpeed(50.0).into());
    audio.process(&egui::Context::default());
    assert_eq!(audio.speed(), SPEED_LIMIT);
    audio.pending.push_back(SoundAction::SetSpeed(-1.0).into());
    audio.process(&egui::Context::default());
    assert_eq!(audio.speed(), 0.0);
}

fn tone(label: &str, frames: u64) -> ClipSource {
    let media = MediaRef::synthetic(label, frames, 1, 1000, 100.0);
    ClipSource::Media(PlannedMedia { media: Arc::new(media), localized: None })
}

fn play(source: ClipSource) -> SoundAction {
    SoundAction::Play { source, label: "clip".to_owned() }
}

#[test]
fn reentering_audition_cancels_the_pending_idle_sweep() {
    let ctx = egui::Context::default();
    let mut audio = AudioState::default();
    let tab = owner(3, "file:idle.sound");
    for _ in 0..2 {
        SoundRequests::new(&mut audio.pending, Some(tab.clone())).preview_clip(play(tone("idle", 1024)), "clip".into());
        audio.process(&ctx);
        audio.wait_for_audio_jobs();
        assert!(audio.release_at.is_none());
        assert_eq!(scene::library(&ctx).stats().decodes, 1);
        audio.follow_tabs(|_| false);
        assert!(audio.release_at.is_some());
    }
    audio.release_at = Some(std::time::Instant::now());
    audio.process(&ctx);
    assert!(audio.release_at.is_none());
    let library = scene::library(&ctx);
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while library.stats().cached_bytes != 0 {
        assert!(std::time::Instant::now() < until, "unused PCM was not released");
        std::thread::yield_now();
    }
}

#[test]
fn committed_close_clears_only_that_tabs_audition_before_a_reopen() {
    let mut app = crate::app::Baboon::for_test();
    let ctx = app.egui_ctx.clone();
    let key = "file:shared.sound";
    let a = SoundOwner { kit: app.model.active_kit_id(), key: key.to_owned() };
    app.kit_and_view(0).open_tag_pane(key);
    let b = SoundOwner { kit: app.add_kit(), key: key.to_owned() };
    app.kit_and_view(1).open_tag_pane(key);
    app.audio.silent_output = true;

    for tab in [&a, &b] {
        let mut requests = SoundRequests::new(&mut app.audio.pending, Some(tab.clone()));
        requests.push_for_clip(SoundAction::SetRegion(Some((0.2, 0.8))), "clip".into());
        requests.preview_clip(play(tone("shared", 1000)), "clip".into());
    }
    SoundRequests::new(&mut app.audio.pending, Some(b.clone()))
        .play_clip(play(tone("shared", 1000)), "clip".into());
    app.audio.process(&ctx);
    app.audio.wait_for_audio_jobs();
    let shared = app.audio.preview_waveform(Some(&a), Some("clip")).unwrap();
    assert!(Arc::ptr_eq(&shared, &app.audio.preview_waveform(Some(&b), Some("clip")).unwrap()));
    let retained = Arc::downgrade(&shared);
    drop(shared);

    SoundRequests::new(&mut app.audio.pending, Some(a.clone()))
        .play_clip(play(tone("replacement", 2000)), "clip".into());
    let request = app.audio.pending.pop_front().unwrap();
    app.audio.process_request(request, &ctx);
    SoundRequests::new(&mut app.audio.pending, Some(a.clone())).push_back(SoundAction::Stop);
    SoundRequests::new(&mut app.audio.pending, Some(b.clone())).push_back(SoundAction::Seek(0.4));

    app.close_tab_without_history_in(0, key);
    assert!(app.audio.play.is_none());
    assert!(app.audio.preview_for(&a).is_none());
    assert!(!app.audio.regions.contains_key(&a));
    assert_eq!(app.audio.status_text(), None);
    assert_eq!(app.audio.pending.len(), 1);
    assert!(app.audio.preview_for(&b).is_some());
    assert!(app.audio.regions.contains_key(&b));
    assert!(app.audio.playback(Some(&b)).unwrap().playing);
    assert!(retained.upgrade().is_some(), "the surviving owner still holds its summary");

    let mut drawn_before_close = VecDeque::new();
    SoundRequests::new(&mut drawn_before_close, Some(a.clone()))
        .play_clip(play(tone("stale", 1000)), "clip".into());
    app.apply_audio_command(AudioCommand::Queue(drawn_before_close));
    assert_eq!(app.audio.pending.len(), 1);

    app.kit_and_view(0).open_tag_pane(key);
    app.audio.process(&ctx);
    app.audio.wait_for_audio_jobs();
    assert!(app.audio.preview_for(&a).is_none(), "the old decode reached the reopened tab");
    assert_eq!(app.audio.playback(Some(&b)).unwrap().position, 0.4);
}

#[test]
fn removing_a_kit_releases_its_voice_and_leaves_the_other_kits_preview() {
    let mut app = crate::app::Baboon::for_test();
    let ctx = app.egui_ctx.clone();
    let key = "file:shared.sound";
    let a = SoundOwner { kit: app.model.active_kit_id(), key: key.to_owned() };
    app.kit_and_view(0).open_tag_pane(key);
    let b = SoundOwner { kit: app.add_kit(), key: key.to_owned() };
    app.kit_and_view(1).open_tag_pane(key);
    app.audio.silent_output = true;

    SoundRequests::new(&mut app.audio.pending, Some(a.clone()))
        .play_clip(play(tone("a", 1000)), "clip".into());
    // Labels do not identify decoded audio. Use different PCM here so
    // removing A should release its waveform even though B remains open.
    SoundRequests::new(&mut app.audio.pending, Some(b.clone()))
        .preview_clip(play(tone("b", 2000)), "clip".into());
    app.audio.process(&ctx);
    app.audio.wait_for_audio_jobs();
    assert!(app.audio.playback(Some(&a)).unwrap().playing, "the background kit stays audible");
    app.move_tab_to_window(a.kit, key, None);
    assert!(app.audio.playback(Some(&a)).unwrap().playing, "moving the tab keeps its voice");
    let waveform = Arc::downgrade(&app.audio.playback(Some(&a)).unwrap().waveform);

    app.remove_kit(a.kit);
    assert!(app.audio.now_playing().is_none());
    assert!(app.audio.preview_for(&a).is_none());
    assert!(app.audio.status_text().is_none());
    assert!(waveform.upgrade().is_none());
    assert!(app.audio.preview_for(&b).is_some());
}

#[test]
fn seek_queued_after_play_becomes_its_start_and_stays_inside_its_region() {
    let ctx = egui::Context::default();
    let a = owner(1, "file:a.sound");
    let b = owner(2, "file:b.sound");
    let mut audio = AudioState { silent_output: true, ..Default::default() };
    let mut requests = SoundRequests::new(&mut audio.pending, Some(a.clone()));
    requests.push_for_clip(SoundAction::SetRegion(Some((0.2, 0.8))), "a".into());
    requests.play_clip(play(tone("a", 1000)), "a".into());
    requests.push_back(SoundAction::Seek(0.5));
    SoundRequests::new(&mut audio.pending, Some(b)).push_back(SoundAction::Seek(0.25));

    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    let playing = audio.playback(Some(&a)).unwrap();
    assert_eq!(playing.position, 0.5);
    assert_eq!(audio.voice.as_ref().unwrap().region(), Some((0.2, 0.8)));
    assert!(playing.playing);

    audio.follow_tabs(|_| true);
    assert!(audio.now_playing().unwrap().1.playing);
    audio.follow_tabs(|_| false);
    assert!(audio.now_playing().is_none());
}

#[test]
fn a_round_trip_selection_cannot_play_the_superseded_clip() {
    let ctx = egui::Context::default();
    let a = owner(1, "file:a.sound");
    let mut audio = AudioState { silent_output: true, ..Default::default() };
    let mut requests = SoundRequests::new(&mut audio.pending, Some(a.clone()));
    requests.play_clip(play(tone("a", 1000)), "a".into());
    requests.push_for_clip(SoundAction::SelectClip, "b".into());
    requests.push_for_clip(SoundAction::SelectClip, "a".into());
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    assert!(audio.playback(Some(&a)).is_none());
    assert_eq!(audio.status_text(), None);
}

#[test]
fn a_stopped_play_does_not_open_output_when_its_decode_finishes() {
    let ctx = egui::Context::default();
    let a = owner(1, "file:a.sound");
    let mut audio = AudioState { silent_output: true, ..Default::default() };
    let mut requests = SoundRequests::new(&mut audio.pending, Some(a.clone()));
    requests.play_clip(play(tone("a", 1000)), "a".into());
    requests.push_back(SoundAction::Stop);
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    assert!(audio.playback(Some(&a)).is_none());
    assert_eq!(audio.status_text(), Some("stopped"));
}

#[test]
fn preview_reports_nothing_and_can_retry_without_disturbing_playback() {
    let ctx = egui::Context::default();
    let a = owner(1, "file:a.sound");
    let b = owner(2, "file:b.sound");
    let mut audio = AudioState { silent_output: true, ..Default::default() };
    SoundRequests::new(&mut audio.pending, Some(a.clone())).play_clip(play(tone("a", 1000)), "a".into());
    audio.process(&ctx);
    audio.wait_for_audio_jobs();

    SoundRequests::new(&mut audio.pending, Some(b.clone())).preview_clip(
        play(ClipSource::Nothing(Arc::from("no source loaded"))), "b".into(),
    );
    audio.process(&ctx);
    assert!(matches!(&audio.preview_for(&b).unwrap().state, PreviewState::Failed(reason) if reason == "no source loaded"));

    SoundRequests::new(&mut audio.pending, Some(b.clone())).preview_clip(play(tone("b", 2000)), "b".into());
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    assert!(matches!(&audio.preview_for(&b).unwrap().state, PreviewState::Ready(wave) if wave.frames() == 2000));
    assert!(audio.playback(Some(&a)).unwrap().playing);
    assert!(audio.playback(Some(&b)).is_none());
    assert!(audio.status_is_for(&a) && !audio.status_is_for(&b));
}

#[test]
fn play_checks_current_audio_before_reusing_a_ready_preview() {
    let ctx = egui::Context::default();
    let a = owner(1, "file:a.sound");
    let mut audio = AudioState { silent_output: true, ..Default::default() };
    let source = tone("before", 1000);
    SoundRequests::new(&mut audio.pending, Some(a.clone())).preview_clip(play(source.clone()), "a".into());
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    let previous = audio.preview_waveform(Some(&a), Some("a")).unwrap();
    SoundRequests::new(&mut audio.pending, Some(a.clone())).play_clip(play(source), "a".into());
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    assert!(Arc::ptr_eq(&audio.playback(Some(&a)).unwrap().waveform, &previous));

    SoundRequests::new(&mut audio.pending, Some(a.clone())).play_clip(play(tone("after", 2000)), "a".into());
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    assert_eq!(audio.playback(Some(&a)).unwrap().duration, 2.0);
}

#[test]
fn multichannel_play_uses_the_preview_but_owns_its_stereo_fold() {
    let ctx = egui::Context::default();
    let tab = owner(1, "file:quad.sound");
    let media = MediaRef::synthetic("quad", 1000, 4, 1000, 100.0);
    let source = ClipSource::Media(PlannedMedia { media: Arc::new(media), localized: None });
    let mut audio = AudioState { silent_output: true, ..Default::default() };
    SoundRequests::new(&mut audio.pending, Some(tab.clone())).preview_clip(play(source.clone()), "quad".into());
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    let preview = audio.preview_waveform(Some(&tab), Some("quad")).unwrap();
    assert_eq!((preview.channels(), preview.frames()), (4, 1000));
    assert!(preview.peak(3, 0, 1000).is_some());

    SoundRequests::new(&mut audio.pending, Some(tab.clone())).play_clip(play(source), "quad".into());
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    let voice = audio.voice.as_ref().unwrap();
    assert!(Arc::ptr_eq(&voice.waveform, &preview));
    let stereo = Arc::downgrade(&voice.samples);
    let expected = blam_tags::audio::downmix_to_stereo(&preview.clip().samples.read(0..4000), 4);
    assert_eq!(voice.samples.read(0..voice.samples.len()).as_ref(), expected.as_slice());
    let mut pcm = PcmSource::new(&voice.waveform, voice.samples.clone(), voice.shared.clone(), 102);
    assert_eq!(pcm.channels(), 2);
    assert_eq!([pcm.next().unwrap(), pcm.next().unwrap()], [expected[204], expected[205]]);
    drop(pcm);

    audio.follow_tabs(|_| false);
    assert!(audio.preview_for(&tab).is_none());
    assert!(stereo.upgrade().is_none(), "holding a waveform does not keep its playback fold");
    assert_eq!(preview.clip().samples.len(), 4000);
}

#[test]
fn stereo_play_shares_the_decoded_sample_buffer() {
    let waveform = numbered(4);
    let prepared = PreparedPlay::new(waveform.clone()).unwrap();
    assert!(Arc::ptr_eq(&prepared.samples, &waveform.clip().samples));
}

#[test]
fn identical_errors_follow_the_tab_that_requested_play() {
    let ctx = egui::Context::default();
    let a = owner(1, "file:a.sound");
    let b = owner(2, "file:b.sound");
    let mut audio = AudioState::default();
    for tab in [&a, &b] {
        SoundRequests::new(&mut audio.pending, Some(tab.clone())).play_clip(
            play(ClipSource::Nothing(Arc::from("no source loaded"))), "clip".into(),
        );
        audio.process(&ctx);
        assert_eq!(audio.status_text(), Some("no source loaded"));
        assert_eq!(audio.status_is_for(&a), tab == &a);
        assert_eq!(audio.status_is_for(&b), tab == &b);
    }
    audio.follow_tabs(|open| open == &a);
    assert!(audio.status.is_none());
}

/// The same event starts separate streams in the French and English kits.
#[test]
#[ignore = "read-only Halo 4 English and French packages; set BLAM_TEST_H4EK"]
fn a_pending_wwise_play_keeps_its_original_language_across_tabs() {
    use blam_audio::wwise::WwisePackages;
    use blam_sim::sound::sound_banks::{BankRequest, BankScope};
    use blam_sim::sound::sound_media::{wwise_package_dir, wwise_short_id};
    use blam_tags::audio::wwise::wem::decode_wem;

    let root = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
    let packages: Arc<std::path::Path> = Arc::from(wwise_package_dir(&root));
    let event = "play_m10_servicerecord_00123";
    let french = "french(france)";
    let english = "english(us)";
    let recording = |locale: &str, id| {
        let request = BankRequest { packages: packages.clone(), language: Some(Arc::from(locale)), scope: BankScope::All, packs: None };
        let packages = WwisePackages::open(&request).unwrap();
        decode_wem(&packages.read_stream(id).unwrap()).unwrap()
    };
    let expected = recording(french, 1_002_998_614);
    let other = recording(english, 1_020_718_509);
    assert_ne!(expected.samples, other.samples);

    let mut media = MediaRef::synthetic(event, 1, 1, 1000, 100.0);
    media.source = MediaSource::WwiseEvent {
        packages: packages.clone(), event: Arc::from(event), event_id: wwise_short_id(event),
        language: Some(Arc::from(french)), external: None,
    };
    let ctx = egui::Context::default();
    let a = owner(1, "file:a.sound");
    let b = owner(2, "file:b.sound");
    let mut audio = AudioState::default();
    SoundRequests::new(&mut audio.pending, Some(a.clone())).play_clip(
        play(ClipSource::Media(PlannedMedia { media: Arc::new(media), localized: None })), "event".into(),
    );
    SoundRequests::new(&mut audio.pending, Some(b.clone())).push_back(SoundAction::FallbackLanguage(Some(english.into())));
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    assert_eq!(audio.language.as_deref(), Some(english));
    let waveform = audio.preview_waveform(Some(&a), Some("event")).expect("French waveform");
    assert_eq!(waveform.clip().sample_rate, expected.sample_rate);
    assert_eq!(waveform.clip().channels, expected.channels);
    assert_eq!(waveform.clip().samples.read(0..waveform.clip().samples.len()).as_ref(), &expected.samples[..]);
    assert!(audio.status_is_for(&a) && !audio.status_is_for(&b));
}
