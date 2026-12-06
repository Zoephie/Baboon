use super::*;

fn queued<const N: usize>(actions: [SoundAction; N]) -> VecDeque<SoundRequest> {
    actions.into_iter().map(SoundRequest::from).collect()
}

fn pcm(samples: usize) -> Arc<Waveform> {
    Arc::new(Waveform::new(Arc::new(DecodedPcm {
        samples: vec![0; samples],
        channels: 1,
        sample_rate: 48_000,
    })))
}

/// Every audition used to stay decoded for the rest of the session.
#[test]
fn the_pcm_cache_drops_the_least_recently_played_first() {
    let mut cache = PcmCache::<u32> {
        budget: 250,
        ..Default::default()
    };
    let each = pcm(50).bytes(); // 100 bytes of samples and a summary
    cache.budget = each * 2 + each / 2;
    cache.insert(1, &pcm(50));
    cache.insert(2, &pcm(50));
    assert!(cache.get(&1).is_some(), "replaying 1 makes 2 the oldest");
    cache.insert(3, &pcm(50));
    assert!(cache.get(&2).is_none(), "over budget: 2 went");
    assert!(cache.get(&1).is_some() && cache.get(&3).is_some());
    assert_eq!(cache.bytes, each * 2);
}

fn decoded(request: u64, cache: Option<PcmKey>) -> AudioDone {
    AudioDone::Decoded {
        request,
        cache,
        label: "rifle_fire".to_owned(),
        owner: None,
        clip: None,
        preview: false,
        skipped_chunks: 0,
        result: Ok(pcm(8)),
    }
}

/// A decode that lands after the user moved on is kept for next time but
/// not played over what they are listening to now.
#[test]
fn a_superseded_decode_is_cached_but_not_played() {
    let mut audio = AudioState {
        // No output device, so playing says so instead of opening one.
        play_request: 2,
        ..Default::default()
    };
    audio.jobs.running = 1;
    let key = || PcmKey::Event {
        generation: 0,
        name: "rifle_fire".to_owned(),
    };
    audio.apply_job(decoded(1, Some(key())));
    assert_eq!(audio.status, None, "request 1 is stale: not played");
    assert!(
        audio.event_cache.get(&"rifle_fire".to_owned()).is_some(),
        "but cached"
    );

    audio.apply_job(decoded(2, None));
    assert_eq!(audio.status_text(), Some("no audio output device"));
    assert_eq!(audio.jobs.running, 0);
}

/// Event names must not be cached against a replacement Wwise bank set.
#[test]
fn a_decode_for_reopened_wwise_banks_is_not_cached() {
    let mut audio = AudioState {
        wwise_generation: 3,
        ..Default::default()
    };
    audio.apply_job(decoded(
        0,
        Some(PcmKey::Event {
            generation: 2,
            name: "rifle_fire".to_owned(),
        }),
    ));
    assert!(audio.event_cache.get(&"rifle_fire".to_owned()).is_none());
}

fn missing_bank_fixture(name: &str) -> (PathBuf, ExtractRequest, PathBuf) {
    let root = crate::core::test_kits::unique_temp_dir(name);
    let tags = root.join("tags");
    std::fs::create_dir_all(&tags).unwrap();
    let output = root.join("data/sound/test.wav");
    let request = ExtractRequest {
        skipped: 0,
        items: vec![crate::app::export::sound_extract::ExtractItem {
            out_path: output.clone(),
            source: ExtractSource::Bank {
                id: Some(123),
                key: "test".to_owned(),
                language: None,
            },
        }],
        tags_root: Some(tags),
        label: "test sound".to_owned(),
    };
    (root, request, output)
}

#[test]
fn extraction_without_fmod_banks_is_cancelled_before_writing() {
    let (root, request, output) = missing_bank_fixture("missing-extract-bank");
    let mut audio = AudioState::default();

    audio.run_extract(request, &egui::Context::default());
    // The banks are opened and checked on the worker, not the UI thread;
    // the check still runs before anything is written.
    audio.wait_for_audio_jobs();

    assert!(
        audio
            .status_text()
            .is_some_and(|status| status.starts_with("Extraction cancelled — FMOD banks"))
    );
    assert!(!output.exists());
    let _ = std::fs::remove_dir_all(root);
}

/// Process `audio` until the FMOD open its play started on a worker has
/// landed and the play that waited on it has run.
fn process_until_fmod_opened(audio: &mut AudioState) {
    let ctx = egui::Context::default();
    audio.process(&ctx);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while audio.fmod_loading.is_some() {
        assert!(std::time::Instant::now() < deadline, "the FMOD open never answered");
        std::thread::sleep(std::time::Duration::from_millis(2));
        audio.process(&ctx);
    }
}

/// A play whose FMOD banks are not open yet opens them on a worker and
/// waits, saying so; the play goes on once they land (here, to say why
/// they could not be opened).
#[test]
fn a_play_opens_its_fmod_banks_on_a_worker_and_waits_for_them() {
    let (root, request, _) = missing_bank_fixture("fmod-open-worker");
    let tags = request.tags_root.unwrap();
    let mut audio = AudioState {
        pending: queued([SoundAction::Play {
            id: Some(123),
            key: "test".to_owned(),
            label: "test".to_owned(),
            tags_root: Some(tags),
        }]),
        ..Default::default()
    };
    let spawned = crate::app::shell::worker::workers_spawned_on_this_thread();
    audio.process(&egui::Context::default());
    assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), spawned + 1, "the open went to a worker");
    assert!(audio.fmod_deferred.is_some(), "the play waits for its banks");
    assert_eq!(audio.status_text().as_deref(), Some("loading sound banks\u{2026}"));
    process_until_fmod_opened(&mut audio);
    assert!(audio.fmod_deferred.is_none());
    assert!(audio.status_text().is_some_and(|status| status.starts_with("FMOD audio unavailable:")), "{:?}", audio.status);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn player_reports_the_missing_fmod_bank_location() {
    let (root, request, _) = missing_bank_fixture("missing-player-bank");
    let tags = request.tags_root.unwrap();
    let mut audio = AudioState {
        pending: queued([SoundAction::Play {
            id: Some(123),
            key: "test".to_owned(),
            label: "test".to_owned(),
            tags_root: Some(tags),
        }]),
        ..Default::default()
    };

    process_until_fmod_opened(&mut audio);

    let status = audio.status_text().expect("visible player error");
    assert!(status.starts_with("FMOD audio unavailable:"));
    let expected = root.join("fmod").join("pc").display().to_string();
    assert!(
        status.contains(&expected),
        "{status:?} did not contain {expected:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn player_uses_the_tags_own_kit_instead_of_the_active_kit() {
    let (root, request, _) = missing_bank_fixture("player-owning-kit");
    let owning_tags = request.tags_root.unwrap();
    let other_tags = root.join("other-kit/tags");
    std::fs::create_dir_all(&other_tags).unwrap();
    let mut audio = AudioState {
        pending: queued([SoundAction::Play {
            id: Some(123),
            key: "test".to_owned(),
            label: "test".to_owned(),
            tags_root: Some(owning_tags),
        }]),
        ..Default::default()
    };

    process_until_fmod_opened(&mut audio);

    let status = audio.status_text().expect("visible player error");
    let expected = root.join("fmod").join("pc").display().to_string();
    let wrong = root
        .join("other-kit")
        .join("fmod")
        .join("pc")
        .display()
        .to_string();
    assert!(
        status.contains(&expected),
        "{status:?} did not contain {expected:?}"
    );
    assert!(
        !status.contains(&wrong),
        "player used the active kit: {status:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn language_fallback_does_not_overwrite_the_play_request() {
    let (root, request, _) = missing_bank_fixture("language-then-play");
    let tags = request.tags_root.unwrap();
    let play = SoundAction::Play {
        id: Some(123),
        key: "test".to_owned(),
        label: "test".to_owned(),
        tags_root: Some(tags),
    };
    let mut audio = AudioState {
        language: Some("language-from-another-kit".to_owned()),
        pending: queued([SoundAction::SetLanguage(None), play]),
        ..Default::default()
    };

    audio.process(&egui::Context::default());
    assert_eq!(audio.language, None);
    assert_eq!(audio.pending.len(), 1, "Play was lost behind SetLanguage");

    process_until_fmod_opened(&mut audio);
    assert!(
        audio
            .status_text()
            .is_some_and(|status| status.starts_with("FMOD audio unavailable:")),
        "the preserved Play action was not processed: {:?}",
        audio.status
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn player_retries_a_failed_fmod_open_without_a_restart() {
    let (root, request, _) = missing_bank_fixture("retry-player-bank");
    let tags = request.tags_root.unwrap();
    let play = || SoundAction::Play {
        id: Some(123),
        key: "test".to_owned(),
        label: "test".to_owned(),
        tags_root: Some(tags.clone()),
    };
    let mut audio = AudioState {
        pending: queued([play()]),
        ..Default::default()
    };
    process_until_fmod_opened(&mut audio);
    let first = audio.status.clone().expect("first bank error");

    let bank_dir = root.join("fmod").join("pc");
    std::fs::create_dir_all(&bank_dir).unwrap();
    std::fs::write(bank_dir.join("sfx.fsb"), b"new but invalid").unwrap();
    audio.pending.push_back(play().into());
    process_until_fmod_opened(&mut audio);
    let second = audio.status.clone().expect("retried bank error");

    assert_ne!(first, second, "the original missing-bank result was cached");
    assert!(second.text().contains("read header"), "{second}");
    let _ = std::fs::remove_dir_all(root);
}

fn owner(kit: u64, key: &str) -> SoundOwner {
    SoundOwner {
        kit: KitId(kit),
        key: key.to_owned(),
    }
}

/// A Wwise play by `owner` waiting on the banks under `root`.
fn deferred_event(event: &str, owner: &SoundOwner, root: &str) -> DeferredEvent {
    DeferredEvent {
        event_name: event.to_owned(),
        label: event.to_owned(),
        owner: Some(owner.clone()),
        clip: None,
        root: PathBuf::from(root),
    }
}

/// Two-channel frames whose samples say where they came from:
/// frame `f` holds `(f * 10, f * 10 + 1)`.
fn numbered(frames: i16) -> Arc<DecodedPcm> {
    Arc::new(DecodedPcm {
        samples: (0..frames)
            .flat_map(|f| [f.wrapping_mul(10), f.wrapping_mul(10).wrapping_add(1)])
            .collect(),
        channels: 2,
        sample_rate: 1000,
    })
}

fn wave(frames: i16) -> Arc<Waveform> {
    Arc::new(Waveform::new(numbered(frames)))
}

fn pcm_source(pcm: &Arc<DecodedPcm>, looping: bool) -> (PcmSource, Arc<PlaybackShared>) {
    let shared = Arc::new(PlaybackShared::new(looping, 1.0));
    let source = PcmSource::new(pcm.clone(), shared.clone(), 0);
    (source, shared)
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
    let voice = Voice::new(wave(1000), "x".to_owned(), None, None, false, 1.0);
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

/// Closing a tab disposes of its sound, and of a decode or Wwise load
/// still on its way for it. Another tab closing leaves it alone.
#[test]
fn closing_its_tab_disposes_of_the_sound_and_what_is_coming_for_it() {
    let a = owner(1, "file:a.sound");
    let mut audio = AudioState {
        voice: Some(Voice::new(
            wave(10),
            "a".to_owned(),
            Some(a.clone()),
            None,
            false,
            1.0,
        )),
        decode_owner: Some(a.clone()),
        wwise_deferred: Some(deferred_event("event", &a, "/kit-a/tags")),
        play_request: 7,
        ..Default::default()
    };

    audio.follow_tabs(|owner| owner.key != "file:b.sound");
    assert!(audio.voice.is_some() && audio.wwise_deferred.is_some());
    assert_eq!(audio.play_request, 7, "another tab closing cancels nothing");

    audio.follow_tabs(|owner| owner.key != "file:a.sound");
    assert!(
        audio.voice.is_none(),
        "the closed tab's sound is disposed of"
    );
    assert!(audio.wwise_deferred.is_none(), "its Wwise play is dropped");
    assert_eq!(
        audio.play_request, 8,
        "its decode will not play when it lands"
    );
    assert!(audio.playback(Some(&a)).is_none());
}

/// The transport in one tab does not reach another tab's sound, and each
/// tab sees only its own.
#[test]
fn transport_from_another_tab_does_not_move_this_tab_s_sound() {
    let a = owner(1, "file:a.sound");
    let b = owner(1, "file:b.sound");
    let mut audio = AudioState {
        voice: Some(Voice::new(
            wave(1000),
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

/// cpal's Windows backend keeps one device enumerator for the whole process,
/// made in the COM apartment of the first thread to ask for a device; when
/// that thread ends, the next use of it from another is an access violation.
/// Test threads end, so every test that opens the output device runs on this
/// one thread, which never does — as the app opens it on its UI thread.
fn on_the_audio_thread(test: impl FnOnce() + Send + 'static) {
    /// A test, and where to say how it went.
    type Job = (Box<dyn FnOnce() + Send>, Sender<std::thread::Result<()>>);
    static THREAD: std::sync::OnceLock<Mutex<Sender<Job>>> = std::sync::OnceLock::new();
    let thread = THREAD.get_or_init(|| {
        let (send, receive) = std::sync::mpsc::channel::<Job>();
        std::thread::spawn(move || {
            for (test, done) in receive {
                let _ = done.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(test)));
            }
        });
        Mutex::new(send)
    });
    let (done, result) = std::sync::mpsc::channel();
    thread
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .send((Box::new(test), done))
        .expect("the audio thread runs for the whole process");
    if let Err(panic) = result.recv().expect("the audio thread answers") {
        std::panic::resume_unwind(panic);
    }
}

/// Focus moving to another tab leaves the sound playing, for the mini
/// player to stop. Needs an output device, so it skips without one.
#[test]
fn another_tab_taking_focus_leaves_the_sound_playing() {
    on_the_audio_thread(|| {
        let a = owner(1, "file:a.sound");
        let b = owner(1, "file:b.sound");
        let mut audio = AudioState {
            output: true,
            ..Default::default()
        };
        if audio.ensure_engine().is_err() {
            eprintln!("skipping: no audio output device");
            return;
        }
        audio.volume = Volume(0.0);
        audio.play_decoded(wave(30_000), "a", Some(a.clone()), None);
        assert!(audio.playback(Some(&a)).unwrap().playing);

        audio.follow_tabs(|_| true);
        assert!(
            audio.playback(Some(&a)).unwrap().playing,
            "another tab's focus leaves it playing"
        );
        assert_eq!(audio.now_playing().map(|(owner, _)| owner), Some(a.clone()));

        // The mini player's Pause speaks for the sound's own tab.
        audio.pending.push_back(SoundRequest {
            owner: Some(a.clone()),
            clip: None,
            preview: false,
            action: SoundAction::TogglePause,
        });
        audio.process(&egui::Context::default());
        assert!(!audio.playback(Some(&a)).unwrap().playing, "its Pause pauses it");

        // Another tab's controls do not reach it.
        audio.pending.push_back(SoundRequest {
            owner: Some(b),
            clip: None,
            preview: false,
            action: SoundAction::TogglePause,
        });
        audio.process(&egui::Context::default());
        assert!(!audio.playback(Some(&a)).unwrap().playing, "b's Play leaves it");

        audio.follow_tabs(|owner| owner != &a);
        assert!(audio.now_playing().is_none(), "closing its tab disposes of it");
    });
}

/// A play that finds the system default output device changed reopens the
/// stream on it, and a paused sound resumes there from where it stood.
/// Needs an output device, so it skips without one.
#[test]
fn play_follows_a_change_of_output_device() {
    on_the_audio_thread(|| {
        let a = owner(1, "file:a.sound");
        let mut audio = AudioState {
            output: true,
            ..Default::default()
        };
        if audio.ensure_engine().is_err() {
            eprintln!("skipping: no audio output device");
            return;
        }
        audio.volume = Volume(0.0);
        audio.play_decoded(wave(30_000), "a", Some(a.clone()), None);
        let voice = audio.voice.as_mut().unwrap();
        voice.pause();
        voice.seek(12_000);

        // As if the default changed since the stream was opened.
        audio.engine.as_mut().unwrap().default_device = Some("unplugged".to_owned());
        audio.pending.push_back(SoundRequest {
            owner: Some(a.clone()),
            clip: None,
            preview: false,
            action: SoundAction::TogglePause,
        });
        audio.process(&egui::Context::default());

        let engine = audio.engine.as_ref().unwrap();
        assert_ne!(
            engine.default_device.as_deref(),
            Some("unplugged"),
            "reopened"
        );
        let playback = audio.playback(Some(&a)).unwrap();
        assert!(playback.playing, "resumed on the new stream");
        assert!(playback.position >= 12.0, "from where it stood");
    });
}

/// A status line belongs to the tab whose sound caused it: a failure in
/// one tab (or kit) does not show in another's player, a status no tab
/// caused shows in all of them, and closing the tab clears its own.
#[test]
fn a_status_line_shows_only_in_the_tab_that_caused_it() {
    let a = owner(1, "file:a.sound");
    let b = owner(2, "file:b.sound");
    let mut audio = AudioState::default();
    audio.pending.push_back(SoundRequest {
        owner: Some(a.clone()),
        clip: None,
        preview: false,
        action: SoundAction::Play {
            id: None,
            key: "dth1".to_owned(),
            label: "dth1".to_owned(),
            tags_root: None,
        },
    });
    audio.process(&egui::Context::default());
    assert_eq!(audio.status_text(), Some("no source loaded"));
    assert!(audio.status_is_for(&a));
    assert!(
        !audio.status_is_for(&b),
        "another kit's tab shows a's failure"
    );

    // Another tab's volume change leaves a's status a's.
    audio.pending.push_back(SoundRequest {
        owner: Some(b.clone()),
        clip: None,
        preview: false,
        action: SoundAction::SetVolume(0.5),
    });
    audio.process(&egui::Context::default());
    assert!(audio.status_is_for(&a) && !audio.status_is_for(&b));

    audio.follow_tabs(|owner| owner != &a);
    assert!(audio.status.is_none(), "closing a left its status behind");

    audio.apply_job(AudioDone::Extracted(Status::info("extracted 3 file(s)")));
    assert!(audio.status_is_for(&a) && audio.status_is_for(&b));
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

fn inline_pcm(frames: usize) -> SoundAction {
    SoundAction::PlayInline {
        bytes: (0..frames * 2)
            .flat_map(|i| ((i % 100) as i16 * 100).to_le_bytes())
            .collect(),
        codec: Ok(InlineCodec::Pcm { big_endian: false }),
        channels: 2,
        sample_rate: 1000,
        chunk_offsets: Vec::new(),
        label: "pcm".to_owned(),
    }
}

fn preview_of(owner: &SoundOwner, clip: &str, action: SoundAction) -> SoundRequest {
    SoundRequest {
        owner: Some(owner.clone()),
        clip: Some(clip.to_owned()),
        preview: true,
        action,
    }
}

/// A preview decodes its clip for the waveform without touching playback:
/// another tab's sound, the status line, a play still decoding and a
/// deferred Wwise play are all left alone. Playing the clip afterwards
/// starts no second decode.
#[test]
fn a_preview_decodes_without_disturbing_playback() {
    let a = owner(1, "file:a.sound");
    let b = owner(1, "file:b.sound");
    let mut audio = AudioState {
        voice: Some(Voice::new(
            wave(100),
            "a".to_owned(),
            Some(a.clone()),
            None,
            false,
            1.0,
        )),
        status: Some(Status::info("\u{25B6} a")),
        status_owner: Some(a.clone()),
        wwise_deferred: Some(deferred_event("event", &a, "/kit-a/tags")),
        play_request: 5,
        ..Default::default()
    };
    let ctx = egui::Context::default();
    audio
        .pending
        .push_back(preview_of(&b, "clip", inline_pcm(1500)));
    audio.process(&ctx);
    assert!(matches!(
        audio.preview_for(&b).unwrap().state,
        PreviewState::Pending
    ));
    audio.wait_for_audio_jobs();
    let PreviewState::Ready(waveform) = &audio.preview_for(&b).unwrap().state else {
        panic!("the preview did not land");
    };
    assert_eq!((waveform.channels(), waveform.frames()), (2, 1500));
    assert_eq!(audio.status_text(), Some("\u{25B6} a"));
    assert!(audio.status_is_for(&a) && !audio.status_is_for(&b));
    assert_eq!(audio.play_request, 5, "the preview superseded a play");
    assert!(
        audio.wwise_deferred.is_some(),
        "the preview dropped a deferred play"
    );
    assert_eq!(
        audio.voice.as_ref().and_then(|voice| voice.owner.clone()),
        Some(a)
    );

    // Playing the previewed clip uses the preview: no decode starts.
    audio.pending.push_back(SoundRequest {
        owner: Some(b.clone()),
        clip: Some("clip".to_owned()),
        preview: false,
        action: inline_pcm(1500),
    });
    audio.process(&ctx);
    assert_eq!(
        audio.jobs.running, 0,
        "the previewed clip was decoded again"
    );
    assert!(
        audio.wwise_deferred.is_none(),
        "a's deferred play would start over b's once its banks land"
    );

    audio.follow_tabs(|owner| owner != &b);
    assert!(
        audio.preview_for(&b).is_none(),
        "closing b kept its preview"
    );
}

/// A preview with nothing to show says why, in the preview rather than
/// on the status line.
#[test]
fn a_preview_that_resolves_nothing_says_why() {
    let b = owner(1, "file:b.sound");
    let mut audio = AudioState::default();
    audio.pending.push_back(preview_of(
        &b,
        "clip",
        SoundAction::Play {
            id: None,
            key: "k".to_owned(),
            label: "k".to_owned(),
            tags_root: None,
        },
    ));
    audio.process(&egui::Context::default());
    let PreviewState::Failed(reason) = &audio.preview_for(&b).unwrap().state else {
        panic!("no failure recorded");
    };
    assert_eq!(reason, "no source loaded");
    assert!(audio.status.is_none(), "a preview wrote the status line");
}

/// A region plays its frames and stops at its end, or wraps to its start
/// when looping.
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

/// A region set on a clip before it is loaded holds when it plays; one
/// set on another clip does not. Needs an output device.
#[test]
fn a_region_set_before_loading_holds_for_its_clip() {
    on_the_audio_thread(|| {
        let a = owner(1, "file:a.sound");
        let mut audio = AudioState {
            output: true,
            ..Default::default()
        };
        if audio.ensure_engine().is_err() {
            eprintln!("skipping: no audio output device");
            return;
        }
        audio.volume = Volume(0.0);
        audio.pending.push_back(SoundRequest {
            owner: Some(a.clone()),
            clip: Some("c".to_owned()),
            preview: false,
            action: SoundAction::SetRegion(Some((0.25, 0.5))),
        });
        audio.process(&egui::Context::default());
        audio.play_decoded(wave(1000), "c", Some(a.clone()), Some("c".to_owned()));
        assert_eq!(audio.voice.as_ref().unwrap().region(), Some((0.25, 0.5)));
        assert!(
            audio.playback(Some(&a)).unwrap().position >= 0.25,
            "play did not start at the region"
        );

        audio.play_decoded(wave(1000), "d", Some(a), Some("d".to_owned()));
        assert_eq!(
            audio.voice.as_ref().unwrap().region(),
            None,
            "another clip took the region"
        );
    });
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
            wave(100),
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

/// How far the left channel's second difference at frame `f` stands out from
/// the 200 frames before it: about 1 for continuous audio, tens for a click.
fn boundary_jump(pcm: &DecodedPcm, f: usize) -> f64 {
    let ch = usize::from(pcm.channels);
    let l = |i: usize| f64::from(pcm.samples[i * ch]);
    let d2 = |i: usize| (l(i) - 2.0 * l(i - 1) + l(i - 2)).abs();
    let local: f64 = (f - 200..f - 3).map(d2).sum::<f64>() / 197.0;
    d2(f) / (local + 1.0)
}

/// Halo 2 splits an Opus entry into chunks that are slices of one continuous
/// stream, each ending in a packet whose length is stored negated. Built here
/// the same way, from one encoder: a tone cut into three chunks has to come
/// back without a click at either cut, which a fresh decoder per chunk made.
#[test]
fn chunked_opus_decodes_as_one_stream() {
    let frames = 48_000 * 2;
    let tone: Vec<i16> = (0..frames)
        .flat_map(|i| {
            let s = (8000.0 * (i as f64 * 440.0 * std::f64::consts::TAU / 48_000.0).sin()) as i16;
            [s, s]
        })
        .collect();
    let mut bytes = blam_tags::audio::encode_opus(&tone, 2).unwrap();

    // Packet starts, then three chunks of equal packet count, each ending in
    // a negated length (the encoder already negates the stream's last one).
    let mut packets = Vec::new();
    let mut pos = 0;
    while pos + 2 <= bytes.len() {
        packets.push(pos);
        pos += 2 + usize::from(i16::from_le_bytes([bytes[pos], bytes[pos + 1]]).unsigned_abs());
    }
    let per_chunk = packets.len() / 3;
    let offsets: Vec<usize> = (0..3).map(|c| packets[c * per_chunk]).collect();
    for c in 1..=3 {
        let last = if c == 3 { packets.len() - 1 } else { c * per_chunk - 1 };
        let at = packets[last];
        let len = i16::from_le_bytes([bytes[at], bytes[at + 1]]);
        bytes[at..at + 2].copy_from_slice(&(-len.abs()).to_le_bytes());
    }

    let pcm = decode_inline_chunked(InlineCodec::Opus, &bytes, &offsets, 2, 48_000).unwrap().pcm;
    // Each packet is 5 ms, so a cut falls at a multiple of 240 frames.
    let frame = blam_tags::audio::H2_OPUS_FRAME_SAMPLES;
    for c in 1..3 {
        let cut = c * per_chunk * frame;
        let jump = boundary_jump(&pcm, cut);
        assert!(jump < 8.0, "a click at the cut after chunk {c}: {jump:.1}x the audio around it");
    }
    assert_eq!(pcm.frame_count(), packets.len() * frame, "every packet decoded once");
}

/// A Wwise load in flight for `root`, delivering `result` (or nothing yet,
/// while the returned sender is held).
fn wwise_load(
    root: &str,
    result: Option<Result<WwiseBanks, String>>,
) -> (WwiseLoad, Sender<Result<WwiseBanks, String>>) {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(result) = result {
        tx.send(result).unwrap();
    }
    let load = WwiseLoad {
        root: PathBuf::from(root),
        language: None,
        rx,
    };
    (load, tx)
}

fn play_event(root: &str) -> SoundAction {
    SoundAction::PlayEvent {
        event_name: "event".to_owned(),
        label: "event".to_owned(),
        tags_root: Some(PathBuf::from(root)),
    }
}

/// A failed Wwise load tells the tab waiting on it why, not whichever tab
/// asked for something last, and keeps nothing that would stop the next
/// play trying again.
#[test]
fn a_failed_wwise_load_tells_the_waiting_tab_why() {
    let a = owner(1, "file:a.sound");
    let b = owner(1, "file:b.sound");
    let (load, _tx) = wwise_load("/kit-a/tags", Some(Err("no .pck under sound\\pc".to_owned())));
    let mut audio = AudioState {
        wwise_loading: Some(load),
        wwise_deferred: Some(deferred_event("event", &a, "/kit-a/tags")),
        request_owner: Some(b.clone()),
        ..Default::default()
    };
    audio.process(&egui::Context::default());
    assert_eq!(
        audio.status_text(),
        Some("Wwise audio unavailable: no .pck under sound\\pc")
    );
    assert!(audio.status_is_for(&a) && !audio.status_is_for(&b));
    assert!(audio.wwise_root.is_none(), "a failed index was kept as built");
    assert!(audio.wwise_loading.is_none() && audio.wwise_deferred.is_none());

    // A preview of the same banks reads the failure rather than building
    // them again on every repaint.
    audio.pending.push_back(preview_of(&b, "clip", play_event("/kit-a/tags")));
    audio.process(&egui::Context::default());
    let PreviewState::Failed(reason) = &audio.preview_for(&b).unwrap().state else {
        panic!("the preview did not record the failure");
    };
    assert_eq!(reason, "Wwise audio unavailable: no .pck under sound\\pc");
    assert!(audio.wwise_loading.is_none(), "the preview started the load again");
}

/// With nobody waiting on it, a failed load leaves the status line alone.
#[test]
fn a_failed_wwise_load_nobody_waits_on_says_nothing() {
    let b = owner(1, "file:b.sound");
    let (load, _tx) = wwise_load("/kit-a/tags", Some(Err("broken".to_owned())));
    let mut audio = AudioState {
        wwise_loading: Some(load),
        status: Some(Status::info("\u{25B6} b")),
        status_owner: Some(b.clone()),
        request_owner: Some(owner(1, "file:a.sound")),
        ..Default::default()
    };
    audio.process(&egui::Context::default());
    assert_eq!(audio.status_text(), Some("\u{25B6} b"));
    assert!(audio.status_is_for(&b));
}

/// A play waiting on one kit's banks does not play from another kit's that
/// land first: it waits for its own.
#[test]
fn a_deferred_wwise_play_waits_for_its_own_kit_s_banks() {
    let a = owner(1, "file:a.sound");
    let (load, _tx) = wwise_load("/kit-b/tags", Some(Err("kit b's banks".to_owned())));
    let mut audio = AudioState {
        wwise_loading: Some(load),
        wwise_deferred: Some(deferred_event("event", &a, "/kit-a/tags")),
        ..Default::default()
    };
    audio.process(&egui::Context::default());
    assert!(
        audio.wwise_deferred.as_ref().is_some_and(|deferred| deferred.root == Path::new("/kit-a/tags")),
        "the play was dropped or answered with kit b's banks"
    );
    assert!(
        audio.wwise_loading.as_ref().is_some_and(|load| load.root == Path::new("/kit-a/tags")),
        "its own banks were not asked for"
    );
    assert_eq!(audio.status, None, "kit b's failure was reported to a");
}

/// A preview never replaces a load another kit's play is waiting on, and it
/// is asked for again once that load lands rather than recorded as failed.
#[test]
fn a_preview_leaves_another_kit_s_wwise_load_in_flight() {
    let a = owner(1, "file:a.sound");
    let b = owner(2, "file:b.sound");
    let (load, _tx) = wwise_load("/kit-a/tags", None);
    let mut audio = AudioState {
        wwise_loading: Some(load),
        wwise_deferred: Some(deferred_event("event", &a, "/kit-a/tags")),
        ..Default::default()
    };
    audio.pending.push_back(preview_of(&b, "clip", play_event("/kit-b/tags")));
    audio.process(&egui::Context::default());
    assert!(audio.wwise_loading.as_ref().is_some_and(|load| load.root == Path::new("/kit-a/tags")));
    assert!(audio.wwise_deferred.as_ref().is_some_and(|deferred| deferred.owner == Some(a.clone())));
    assert!(audio.preview_for(&b).is_none(), "the waiting preview is asked for again later");
}

/// A preview that fails at once records why even while an unrelated Wwise
/// load runs; dropping it made the player ask again on every repaint.
#[test]
fn a_preview_failing_during_another_wwise_load_records_why() {
    let b = owner(1, "file:b.sound");
    let (load, _tx) = wwise_load("/kit-a/tags", None);
    let mut audio = AudioState {
        wwise_loading: Some(load),
        ..Default::default()
    };
    audio.pending.push_back(preview_of(
        &b,
        "clip",
        SoundAction::Play {
            id: None,
            key: "k".to_owned(),
            label: "k".to_owned(),
            tags_root: None,
        },
    ));
    audio.process(&egui::Context::default());
    let Some(Preview { state: PreviewState::Failed(reason), .. }) = audio.preview_for(&b) else {
        panic!("the failure was dropped");
    };
    assert_eq!(reason, "no source loaded");
}

/// A language change abandons a load for the old language. A play waiting
/// on it waits for the new language's banks; with none waiting, nothing
/// loads.
#[test]
fn a_language_change_retargets_the_wwise_load() {
    let (load, _tx) = wwise_load("/kit-a/tags", None);
    let mut audio = AudioState {
        wwise_loading: Some(load),
        ..Default::default()
    };
    audio.pending.push_back(SoundAction::SetLanguage(Some("french".to_owned())).into());
    audio.process(&egui::Context::default());
    assert!(audio.wwise_loading.is_none(), "the old language's load was kept");

    let a = owner(1, "file:a.sound");
    let (load, _tx) = wwise_load("/kit-a/tags", None);
    audio.wwise_loading = Some(load);
    audio.wwise_deferred = Some(deferred_event("event", &a, "/kit-a/tags"));
    audio.pending.push_back(SoundAction::SetLanguage(None).into());
    audio.process(&egui::Context::default());
    let load = audio.wwise_loading.as_ref().expect("the waiting play's banks reload");
    assert_eq!((load.root.as_path(), load.language.as_deref()), (Path::new("/kit-a/tags"), None));
    assert!(audio.wwise_deferred.is_some());
}

/// A sound with no sample rate is refused before it reaches rodio, whose
/// rate converter asserts on one.
#[test]
fn a_sound_with_no_sample_rate_is_refused_rather_than_played() {
    let silent_rate = Arc::new(Waveform::new(Arc::new(DecodedPcm {
        samples: vec![0; 64],
        channels: 1,
        sample_rate: 0,
    })));
    let voice = Voice::new(silent_rate, "x".to_owned(), None, None, false, 1.0);
    assert_eq!(voice.unplayable(), Some("nothing to play: the sound has no sample rate"));
    let empty = Voice::new(pcm(0), "x".to_owned(), None, None, false, 1.0);
    assert!(empty.unplayable().is_some());
    assert_eq!(Voice::new(pcm(8), "x".to_owned(), None, None, false, 1.0).unplayable(), None);
}

/// Playing a sound with nothing in it says so, rather than showing it as
/// playing. Needs an output device, so it skips without one.
#[test]
fn a_play_that_cannot_start_says_why_instead_of_playing() {
    on_the_audio_thread(|| {
        let mut audio = AudioState {
            output: true,
            ..Default::default()
        };
        if audio.ensure_engine().is_err() {
            eprintln!("skipping: no audio output device");
            return;
        }
        audio.play_decoded(pcm(0), "empty", None, None);
        assert_eq!(audio.status_text(), Some("nothing to play: the sound has no audio"));
        assert!(audio.engine.is_some(), "a sound with no audio says nothing about the device");
    });
}

/// When no chunk decodes, the first chunk's error is the reason given.
#[test]
fn a_chunked_stream_with_no_decodable_chunk_says_why() {
    let Err(error) = decode_inline_chunked(InlineCodec::OggVorbis, &[0u8; 64], &[0, 32], 2, 44_100) else {
        panic!("no chunk decodes");
    };
    assert!(
        error.starts_with("no decodable chunks: ") && error.len() > "no decodable chunks: ".len(),
        "{error}"
    );
}

/// A preview decoded from a tag's old inline audio is not played once the
/// tag holds other audio under the same clip id: the play decodes what the
/// tag holds now, and the stale preview goes, for the player to ask again.
#[test]
fn a_preview_of_other_audio_is_not_played_for_the_clip() {
    let b = owner(1, "file:b.sound");
    let mut audio = AudioState::default();
    let ctx = egui::Context::default();
    audio.pending.push_back(preview_of(&b, "clip", inline_pcm(1500)));
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    assert!(matches!(audio.preview_for(&b).unwrap().state, PreviewState::Ready(_)));

    audio.pending.push_back(SoundRequest {
        owner: Some(b.clone()),
        clip: Some("clip".to_owned()),
        preview: false,
        action: inline_pcm(900),
    });
    audio.process(&ctx);
    assert_eq!(audio.jobs.running, 1, "the old preview was played instead of the tag's audio");
    assert!(audio.preview_for(&b).is_none(), "the stale preview was kept");
    audio.wait_for_audio_jobs();
}

/// The clip players are told once each time the FMOD or Wwise banks are
/// reopened, so they forget which clips had nothing to preview.
#[test]
fn the_players_are_told_once_each_time_the_banks_are_reopened() {
    let mut audio = AudioState::default();
    assert!(!audio.banks_changed_for_players(), "nothing reopened yet");
    audio.banks_generation += 1;
    assert!(audio.banks_changed_for_players(), "an FMOD reopen is reported");
    assert!(!audio.banks_changed_for_players(), "and only once");
    audio.wwise_generation += 1;
    assert!(audio.banks_changed_for_players(), "a Wwise reload is reported too");
}

/// A preview of bank audio is stamped with the banks' generation, so one
/// decoded before the banks were rebuilt (or their language changed) is not
/// played as the clip's audio afterwards; inline audio keeps its own stamp.
#[test]
fn a_bank_preview_is_stamped_with_the_banks_generation() {
    let mut audio = AudioState::default();
    let play = SoundAction::Play { id: Some(7), key: "leaf".to_owned(), label: "leaf".to_owned(), tags_root: None };
    let event = SoundAction::PlayEvent { event_name: "e".to_owned(), label: "e".to_owned(), tags_root: None };
    let (fmod, wwise) = (audio.preview_stamp(&play), audio.preview_stamp(&event));
    assert!(fmod.is_some() && wwise.is_some());
    assert_ne!(fmod, wwise, "the two kinds of banks are told apart");
    audio.banks_generation += 1;
    assert_ne!(audio.preview_stamp(&play), fmod, "rebuilt FMOD banks move the stamp");
    assert_eq!(audio.preview_stamp(&event), wwise);
    audio.wwise_generation += 1;
    assert_ne!(audio.preview_stamp(&event), wwise, "a Wwise reload moves the stamp");
    assert_eq!(audio.preview_stamp(&inline_pcm(10)), content_stamp(&inline_pcm(10)));
}

/// A sound some of whose chunks could not be decoded plays what did decode,
/// and the status line says how many chunks were left out. Needs an output
/// device, so it skips without one.
#[test]
fn a_partly_decoded_sound_says_how_many_chunks_were_skipped() {
    assert_eq!(skipped_chunks_note(0), None);
    assert_eq!(skipped_chunks_note(1).as_deref(), Some("1 chunk could not be decoded and was skipped"));
    assert_eq!(skipped_chunks_note(3).as_deref(), Some("3 chunks could not be decoded and were skipped"));
    on_the_audio_thread(|| {
        let mut audio = AudioState {
            output: true,
            ..Default::default()
        };
        if audio.ensure_engine().is_err() {
            eprintln!("skipping: no audio output device");
            return;
        }
        let AudioDone::Decoded { request, cache, label, owner, clip, preview, result, .. } = decoded(audio.play_request, None) else {
            unreachable!()
        };
        audio.jobs.running = 1;
        audio.apply_job(AudioDone::Decoded { request, cache, label, owner, clip, preview, skipped_chunks: 2, result });
        let status = audio.status.as_ref().expect("the play says so");
        assert_eq!(status.kind(), crate::app::StatusKind::Warning, "{}", status.text());
        assert!(status.text().ends_with("; 2 chunks could not be decoded and were skipped"), "{}", status.text());
    });
}
