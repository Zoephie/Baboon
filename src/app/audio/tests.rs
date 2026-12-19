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
            source: ExtractSource::Bank(FmodSubsound::new(Some(123), "test".into(), Some(BankRole::Shared), None)),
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
pub(in crate::app) fn process_until_fmod_opened(audio: &mut AudioState) {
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
            sound: FmodSubsound::new(Some(123), "test".into(), Some(BankRole::Shared), None),
            label: "test".to_owned(),
            tags_root: Some(tags),
        }]),
        ..Default::default()
    };
    let spawned = crate::app::shell::worker::workers_spawned_on_this_thread();
    audio.process(&egui::Context::default());
    assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), spawned + 1, "the open went to a worker");
    assert!(audio.fmod_deferred.is_some(), "the play waits for its banks");
    assert_eq!(audio.status_text(), Some("loading sound banks\u{2026}"));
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
            sound: FmodSubsound::new(Some(123), "test".into(), Some(BankRole::Shared), None),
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
            sound: FmodSubsound::new(Some(123), "test".into(), Some(BankRole::Shared), None),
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
        sound: FmodSubsound::new(Some(123), "test".into(), Some(BankRole::Shared), None),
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
        sound: FmodSubsound::new(Some(123), "test".into(), Some(BankRole::Shared), None),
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

/// A failed bank open has to reach every preview that was waiting on it.
/// A new Play must retry the open even if no preview has read that error yet.
#[test]
fn stopping_a_failed_fmod_open_does_not_spend_the_next_play_on_its_error() {
    let (root, request, _) = missing_bank_fixture("stop-and-retry-fmod");
    let tags = request.tags_root.unwrap();
    let a = owner(1, "file:a.sound");
    let request = |action| SoundRequest {
        owner: Some(a.clone()), clip: Some("intro".into()), preview: false, action,
    };
    let play = || SoundAction::Play {
        sound: FmodSubsound::new(None, "intro".into(), Some(BankRole::Shared), None),
        label: "intro".into(), tags_root: Some(tags.clone()),
    };
    let ctx = egui::Context::default();
    for same_frame in [false, true] {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut audio = AudioState {
            fmod_loading: Some(FmodLoad { key: (tags.clone(), None), rx }),
            ..Default::default()
        };
        audio.pending.push_back(request(play()));
        audio.process(&ctx);
        tx.send(Err("canceled open".to_owned())).unwrap();
        audio.pending.push_back(request(SoundAction::Stop));
        if same_frame {
            audio.pending.push_back(request(play()));
        }
        audio.process(&ctx);
        assert_eq!(audio.status_text(), Some("stopped"));
        assert!(audio.fmod_deferred.is_none());
        assert_eq!(audio.fmod_loading.is_some(), same_frame);
        if !same_frame {
            audio.pending.push_back(request(play()));
        }
        let spawned = crate::app::shell::worker::workers_spawned_on_this_thread();
        process_until_fmod_opened(&mut audio);
        assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), spawned + 1);
        let actual = root.join("fmod").join("pc").display().to_string();
        assert!(audio.status_text().is_some_and(|reason| reason.contains(&actual)));
        assert!(audio.status_is_for(&a));
        for tab in [a.clone(), owner(1, "file:b.sound")] {
            audio.pending.push_back(preview_of(&tab, "intro", play()));
            audio.process(&ctx);
            assert!(matches!(&audio.preview_for(&tab).unwrap().state, PreviewState::Failed(reason) if reason.contains(&actual)));
            assert!(audio.fmod_loading.is_none());
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn another_tabs_language_fallback_cannot_retarget_a_deferred_fmod_play() {
    let ctx = egui::Context::default();
    let a = owner(1, "file:a.sound");
    let b = owner(2, "file:b.sound");
    let root = PathBuf::from("/kit/tags");
    for changer in [&a, &b] {
        let (tx, rx) = std::sync::mpsc::channel();
        let french = Some("french".to_owned());
        let mut audio = AudioState {
            fmod_loading: Some(FmodLoad { key: (root.clone(), french.clone()), rx }),
            language: french.clone(),
            ..Default::default()
        };
        audio.pending.push_back(SoundRequest {
            owner: Some(a.clone()), clip: Some("0:0:french".into()), preview: false,
            action: SoundAction::Play {
                sound: FmodSubsound::new(Some(2), "voice".into(), Some(BankRole::Localized), Some("french")),
                label: "voice".into(), tags_root: Some(root.clone()),
            },
        });
        audio.process(&ctx);
        audio.pending.push_back(SoundRequest {
            owner: Some(changer.clone()), clip: None, preview: false,
            action: SoundAction::SetLanguage(None),
        });
        audio.process(&ctx);
        if changer == &a {
            assert!(audio.fmod_deferred.is_none());
            assert!(audio.status.is_none());
        } else {
            let play = audio.fmod_deferred.as_ref().unwrap();
            assert_eq!(play.owner.as_ref(), Some(&a));
            assert_eq!(play.clip.as_deref(), Some("0:0:french"));
            assert_eq!(play.sound.language, french);
        }
        tx.send(Err("missing French fixture".into())).unwrap();
        audio.process(&ctx);
        assert!(audio.fmod_loading.is_none(), "the request started an English worker");
        assert!(audio.fmod_deferred.is_none());
        if changer == &a {
            assert!(audio.status.is_none());
        } else {
            assert!(audio.status_text().unwrap().contains("missing French fixture"));
            assert!(audio.status_is_for(&a));
        }
    }
}

#[test]
#[ignore = "read-only Halo 3 FMOD banks; set BLAM_TEST_H3EK"]
fn repaired_fmod_banks_restore_failed_waveforms_even_without_output() {
    let tags = crate::core::test_kits::h3ek_tags();
    let banks = SoundBanks::open_pc(&tags).unwrap();
    let id = blam_tags::audio::fmod_bank_subsound_id_hash(
        r"sound\dialog\combat\grunt1\01_alert\seefoe_agg", None, "1",
    );
    assert_eq!(id, 0xe6b1_b686, "Grunt seefoe_agg, english.fsb.info row 10360");
    let (bank, sub) = banks.resolve_by_id_in(id, Some(BankRole::Localized)).expect("Grunt voice");
    let expected = banks.decode(bank, sub).unwrap().frame_count();
    assert!(expected > 1000);
    let action = SoundAction::Play {
        sound: FmodSubsound::new(Some(id), "1".into(), Some(BankRole::Localized), Some("english")),
        label: "retry".into(), tags_root: Some(tags.clone()),
    };
    let a = owner(1, "file:a.sound");
    let b = owner(1, "file:b.sound");
    let other = owner(2, "file:other.sound");
    let mut audio = AudioState {
        fmod_failed: Some(((tags, Some("english".into())), "old bank error".into())),
        ..Default::default()
    };
    let ctx = egui::Context::default();
    audio.fail_preview(other.clone(), "clip".into(), "unrelated".into());
    for tab in [&a, &b] {
        audio.pending.push_back(preview_of(tab, "clip", action.clone()));
        audio.process(&ctx);
        assert!(matches!(&audio.preview_for(tab).unwrap().state, PreviewState::Failed(reason) if reason.contains("old bank error")));
    }
    audio.pending.push_back(SoundRequest {
        owner: Some(a.clone()), clip: Some("clip".into()), preview: false, action: action.clone(),
    });
    process_until_fmod_opened(&mut audio);
    audio.wait_for_audio_jobs();
    assert!(audio.voice.is_none());
    assert_eq!(audio.status_text(), Some("no audio output device"));
    for tab in [&a, &b] {
        assert!(audio.preview_for(tab).is_none(), "a stale failure stops the player requesting the waveform");
        audio.pending.push_back(preview_of(tab, "clip", action.clone()));
        audio.process(&ctx);
        assert!(matches!(&audio.preview_for(tab).unwrap().state,
            PreviewState::Ready(waveform) if waveform.frames() as usize == expected));
    }
    assert_eq!(audio.status_text(), Some("no audio output device"));
    assert!(audio.status_is_for(&a));
    assert!(matches!(&audio.preview_for(&other).unwrap().state, PreviewState::Failed(reason) if reason == "unrelated"));
}

#[test]
#[ignore = "read-only Halo 3 English FMOD kit; set BLAM_TEST_H3EK"]
fn a_cached_sfx_only_set_cannot_mask_a_repaired_language_bank() {
    let tags = crate::core::test_kits::h3ek_tags();
    let role = Some(BankRole::Localized);
    let id = blam_tags::audio::fmod_bank_subsound_id_hash(
        r"sound\dialog\combat\grunt1\01_alert\seefoe_agg", None, "1",
    );
    let sound = FmodSubsound::new(Some(id), "1".into(), role, None);
    let key = (tags.clone(), sound.language.clone());
    assert_eq!(key.1.as_deref(), Some("english"));
    // The same shape as a successful open before english.fsb was added.
    let partial = SoundBanks::open_pc_language(&tags, Some("missing-test-language")).unwrap();
    assert!(partial.has_role(BankRole::Shared) && !partial.has_role(BankRole::Localized));
    let mut audio = AudioState::default();
    audio.bank_sets.insert(key.clone(), Arc::new(partial));
    let tab = owner(1, "file:seefoe_agg.sound");
    let action = SoundAction::Play { sound, label: "1".into(), tags_root: Some(tags) };
    let ctx = egui::Context::default();
    audio.pending.push_back(preview_of(&tab, "voice", action.clone()));
    audio.process(&ctx);
    assert!(matches!(&audio.preview_for(&tab).unwrap().state,
        PreviewState::Failed(reason) if reason.contains("localized bank unavailable")));
    assert!(audio.fmod_loading.is_none(), "a repaint must not retry a miss");
    let old = audio.banks_generation;
    audio.pending.push_back(SoundRequest {
        owner: Some(tab.clone()), clip: Some("voice".into()), preview: false, action: action.clone(),
    });
    process_until_fmod_opened(&mut audio);
    audio.wait_for_audio_jobs();
    assert_eq!(audio.status_text(), Some("no audio output device"));
    assert!(audio.banks_generation > old);
    let banks = &audio.bank_sets[&key];
    let (bank, sub) = banks.resolve_by_id_in(id, role).unwrap();
    assert_eq!(banks.role(bank), role);
    let other = banks.resolve("1").unwrap();
    assert_ne!(other, (bank, sub));
    assert!(banks.resolve_for_audition(None, "1", role).unwrap_err().contains("ambiguous"));
    let target = banks.decode(bank, sub).unwrap();
    assert!(target.samples != banks.decode(other.0, other.1).unwrap().samples);
    // Simulate a late result with the same numeric bank/subsound positions.
    audio.cache_decoded(Some(PcmKey::Bank { generation: old, bank, sub }), &pcm(3));
    audio.pending.push_back(preview_of(&tab, "voice", action));
    audio.process(&ctx);
    let PreviewState::Ready(waveform) = &audio.preview_for(&tab).unwrap().state else {
        panic!("the new recording should already be cached");
    };
    assert!(waveform.pcm().samples == target.samples);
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
        language: None,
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
        decoding_play: Some(DecodingPlay { source: PlaySource::Clip, language: None, request: 7, owner: Some(a.clone()), clip: None, label: "a".to_owned() }),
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

/// Use the same device thread as the other output tests, at zero volume.
pub(in crate::app) fn with_muted_test_output(test: impl FnOnce(&mut AudioState) + Send + 'static) {
    on_the_audio_thread(move || {
        let mut audio = AudioState { output: true, volume: Volume(0.0), ..Default::default() };
        test(&mut audio);
    });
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
            sound: FmodSubsound::new(None, "dth1".into(), None, None),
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

#[test]
fn identical_audio_errors_follow_the_latest_requesting_tab() {
    let a = owner(1, "file:same.sound");
    let b = owner(2, "file:same.sound");
    let mut audio = AudioState::default();
    for tab in [&a, &b] {
        audio.pending.push_back(SoundRequest {
            owner: Some(tab.clone()), clip: None, preview: false,
            action: SoundAction::Play {
                sound: FmodSubsound::new(None, "same".into(), None, None),
                label: "same".into(), tags_root: None,
            },
        });
        audio.process(&egui::Context::default());
        assert_eq!(audio.status_text(), Some("no source loaded"));
        assert_eq!(audio.status_is_for(&a), tab == &a);
        assert_eq!(audio.status_is_for(&b), tab == &b);
    }
    audio.follow_tabs(|open| open == &b);
    assert_eq!(audio.status_text(), Some("no source loaded"));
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

#[test]
fn selecting_another_clip_cancels_a_pending_fmod_play_before_the_bank_reply() {
    let root = PathBuf::from("/kit-a/tags");
    let a = owner(1, "file:music.sound_looping");
    let b = owner(2, "file:music.sound_looping");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut audio = AudioState {
        fmod_loading: Some(FmodLoad { key: (root.clone(), None), rx }),
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let request = |owner: &SoundOwner, clip: &str, action| SoundRequest {
        owner: Some(owner.clone()), clip: Some(clip.to_owned()), preview: false, action,
    };
    audio.pending.push_back(request(&a, "first", SoundAction::Play {
        sound: FmodSubsound::new(Some(7), "intro".into(), Some(BankRole::Shared), None),
        label: "intro".into(), tags_root: Some(root),
    }));
    audio.process(&ctx);
    for (owner, clip) in [(&b, "other"), (&a, "first")] {
        audio.pending.push_back(request(owner, clip, SoundAction::SelectClip));
        audio.process(&ctx);
        assert!(audio.fmod_deferred.is_some());
        assert_eq!(audio.status_text(), Some(BANK_LOADING_STATUS));
    }
    tx.send(Err("the old clip should not report this failure".to_owned())).unwrap();
    for clip in ["second", "first"] {
        audio.pending.push_back(request(&a, clip, SoundAction::SelectClip));
    }
    audio.process(&ctx);
    audio.process(&ctx);
    assert!(audio.fmod_deferred.is_none() && audio.fmod_loading.is_none());
    assert!(audio.fmod_failed.is_some(), "waiting previews can still report the bank failure");
    assert_eq!(audio.status_text(), None);
    assert!(audio.voice.is_none());
}

#[test]
fn a_late_clip_decode_cannot_play_after_a_round_trip_selection() {
    let ctx = egui::Context::default();
    let tab = owner(1, "file:a.sound");
    let mut audio = AudioState::default();
    let request = |clip: &str, action| SoundRequest {
        owner: Some(tab.clone()), clip: Some(clip.to_owned()), preview: false, action,
    };
    audio.pending.push_back(request("first", inline_pcm(50)));
    audio.process(&ctx);
    let stamp = audio.play_request;
    assert_eq!(audio.jobs.running, 1);
    for clip in ["second", "first"] {
        audio.pending.push_back(request(clip, SoundAction::SelectClip));
    }
    audio.process(&ctx);
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    assert_ne!(audio.play_request, stamp);
    assert_eq!(audio.status_text(), None, "the superseded decode attempted to open an output");
    assert!(audio.decoding_play.is_none() && audio.voice.is_none());
    // The same selection can still receive its decode.
    audio.pending.push_back(request("first", inline_pcm(50)));
    audio.pending.push_back(request("first", SoundAction::SelectClip));
    audio.process(&ctx);
    audio.process(&ctx);
    audio.wait_for_audio_jobs();
    assert_eq!(audio.status_text(), Some("no audio output device"));
}

#[test]
fn a_bank_preview_requires_the_same_subsound_source_and_language() {
    let tab = owner(1, "file:music.sound_looping");
    let mut audio = AudioState { request_owner: Some(tab.clone()), request_clip: Some("intro".into()), ..Default::default() };
    let play = |id, key: &str, root: &str| SoundAction::Play {
        sound: FmodSubsound::new(Some(id), key.into(), Some(BankRole::Shared), None),
        tags_root: Some(root.into()), label: "intro".into(),
    };
    let first = play(7, "intro", "/kit/tags");
    let original = pcm(50);
    let seed = |audio: &mut AudioState| {
        audio.preview_sources.insert(tab.clone(), audio.preview_source(&first).unwrap());
        audio.previews.insert(tab.clone(), Preview { clip: "intro".into(), state: PreviewState::Ready(original.clone()) });
    };
    let localized = |lang| SoundAction::Play {
        sound: FmodSubsound::new(Some(7), "intro".into(), Some(BankRole::Localized), lang),
        tags_root: Some("/kit/tags".into()), label: "intro".into(),
    };
    let SoundAction::Play { sound, .. } = localized(Some("english(us)")) else { unreachable!() };
    assert_eq!(sound.language.as_deref(), Some("english"), "Wwise spelling leaked into the FMOD filename");
    for other in [
        play(8, "intro", "/kit/tags"), play(7, "different", "/kit/tags"),
        play(7, "intro", "/other/tags"), localized(None), localized(Some("french")),
    ] {
        seed(&mut audio);
        assert!(Arc::ptr_eq(&audio.ready_preview(&first).unwrap(), &original));
        assert!(audio.ready_preview(&other).is_none());
        assert!(audio.preview_for(&tab).is_none());
    }
    seed(&mut audio);
    audio.pending.push_back(SoundAction::SetLanguage(Some("french".into())).into());
    audio.process(&egui::Context::default());
    assert!(audio.preview_for(&tab).is_none());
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
            sound: FmodSubsound::new(None, "k".into(), None, None),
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
    play_event_in(root, None)
}

fn play_event_in(root: &str, language: Option<&str>) -> SoundAction {
    SoundAction::PlayEvent {
        event_name: "event".to_owned(),
        language: language.map(str::to_owned),
        label: "event".to_owned(),
        tags_root: Some(PathBuf::from(root)),
    }
}

/// Tab B can commit its picker's fallback while tab A waits on a bank.
/// The worker and its reply still belong to A, including when the two tabs
/// have the same tag key in different kits.
#[test]
fn another_tabs_language_fallback_cannot_retarget_a_deferred_wwise_play() {
    let ctx = egui::Context::default();
    let a = owner(1, "file:a.sound");
    let root = "/kit-a/tags";
    for b in [owner(1, "file:b.sound"), owner(2, "file:a.sound")] {
        let (mut load, tx) = wwise_load(root, None);
        let french = Some("french(france)".to_owned());
        load.language.clone_from(&french);
        let mut audio = AudioState {
            language: french.clone(),
            wwise_loading: Some(load),
            ..Default::default()
        };
        let clip = "event:0:event:french(france)";
        audio.pending.push_back(SoundRequest {
            owner: Some(a.clone()),
            clip: Some(clip.to_owned()),
            preview: false,
            action: play_event_in(root, french.as_deref()),
        });
        audio.process(&ctx);
        let workers = crate::app::shell::worker::workers_spawned_on_this_thread();
        audio.pending.push_back(SoundRequest {
            owner: Some(b.clone()),
            clip: None,
            preview: false,
            action: SoundAction::SetLanguage(None),
        });
        audio.process(&ctx);
        assert_eq!(audio.language, None, "the fallback still updates the picker");
        let waiting = audio.wwise_deferred.as_ref().expect("A's play was lost");
        assert_eq!(waiting.owner.as_ref(), Some(&a));
        assert_eq!(waiting.clip.as_deref(), Some(clip));
        assert_eq!(waiting.language, french);
        let load = audio.wwise_loading.as_ref().expect("A's worker was dropped");
        assert_eq!(load.root, Path::new(root));
        assert_eq!(load.language, french, "B's fallback retargeted A's event");
        assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), workers);
        assert_eq!(audio.status_text(), Some(BANK_LOADING_STATUS));
        assert!(audio.status_is_for(&a) && !audio.status_is_for(&b));

        // On the next frame A may also have to display a fallback. A
        // passive redraw by the owner is not an explicit clip change.
        audio.pending.push_back(SoundRequest {
            owner: Some(a.clone()), clip: None, preview: false,
            action: SoundAction::FallbackLanguage(Some("german".to_owned())),
        });
        audio.process(&ctx);
        assert_eq!(audio.language.as_deref(), Some("german"));
        assert_eq!(audio.wwise_deferred.as_ref().unwrap().language, french);
        assert_eq!(audio.wwise_loading.as_ref().unwrap().language, french);
        assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), workers);

        tx.send(Err("French bank unavailable".to_owned())).expect("the original channel stays connected");
        audio.process(&ctx);
        assert!(audio.wwise_deferred.is_none() && audio.wwise_loading.is_none());
        assert_eq!(audio.wwise_failed.as_ref().unwrap().language, french);
        assert_eq!(audio.status_text(), Some("Wwise audio unavailable: French bank unavailable"));
        assert!(audio.status_is_for(&a) && !audio.status_is_for(&b));
    }
}

#[test]
fn the_owning_tab_changing_language_cancels_its_deferred_wwise_clip() {
    let a = owner(1, "file:a.sound");
    let root = "/kit-a/tags";
    let (load, tx) = wwise_load(root, None);
    let mut audio = AudioState { wwise_loading: Some(load), ..Default::default() };
    let ctx = egui::Context::default();
    audio.pending.push_back(SoundRequest {
        owner: Some(a.clone()), clip: Some("event:0:event:".to_owned()), preview: false, action: play_event(root),
    });
    audio.process(&ctx);
    assert!(audio.wwise_deferred.is_some());
    let workers = crate::app::shell::worker::workers_spawned_on_this_thread();
    tx.send(Err("old bank".to_owned())).unwrap();
    audio.pending.push_back(SoundRequest {
        owner: Some(owner(2, "file:b.sound")), clip: None, preview: false,
        action: SoundAction::FallbackLanguage(Some("french(france)".to_owned())),
    });
    audio.pending.push_back(SoundRequest {
        owner: Some(a), clip: None, preview: false,
        action: SoundAction::SetLanguage(Some("french(france)".to_owned())),
    });
    audio.process(&ctx);
    assert!(audio.wwise_deferred.is_some(), "the other tab's fallback canceled the request");
    assert_eq!(audio.language.as_deref(), Some("french(france)"));
    audio.process(&ctx);
    assert!(audio.wwise_deferred.is_none() && audio.wwise_loading.is_none());
    assert_eq!(audio.status_text(), None);
    assert_eq!(audio.jobs.running, 0);
    assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), workers);
}

#[test]
fn a_wwise_play_queued_behind_a_fallback_rejects_the_wrong_language_reply() {
    let ctx = egui::Context::default();
    let a = owner(1, "file:a.sound");
    let b = owner(1, "file:b.sound");
    let root = "/kit-a/tags";
    let french = Some("french(france)".to_owned());
    let mut audio = AudioState { language: french.clone(), ..Default::default() };
    audio.pending.push_back(SoundRequest {
        owner: Some(b), clip: None, preview: false, action: SoundAction::FallbackLanguage(None),
    });
    audio.pending.push_back(SoundRequest {
        owner: Some(a.clone()), clip: Some("event:0:event:french(france)".into()), preview: false,
        action: play_event_in(root, french.as_deref()),
    });
    audio.process(&ctx);
    audio.process(&ctx);
    assert_eq!(audio.language, None);
    assert_eq!(audio.wwise_loading.as_ref().unwrap().language, french);

    // Same kit and event, different index. Neither its answer nor its
    // failure may consume the play or overwrite the requesting tab's status.
    let (wrong, _tx) = wwise_load(root, Some(Err("wrong locale".into())));
    audio.wwise_loading = Some(wrong);
    audio.process(&ctx);
    let pending = audio.wwise_deferred.as_ref().unwrap();
    assert_eq!(pending.owner.as_ref(), Some(&a));
    assert_eq!(pending.language, french);
    assert_eq!(audio.wwise_loading.as_ref().unwrap().language, french);
    assert_eq!(audio.status_text(), Some(BANK_LOADING_STATUS));
    assert_eq!(audio.jobs.running, 0);
}

/// The same M10 event starts different stream files in the two packages.
/// Hold the French reply until an English fallback is already queued.
#[test]
#[ignore = "read-only Halo 4 English and French packages; set BLAM_TEST_H4EK"]
fn the_pending_wwise_play_decodes_its_original_french_recording_across_tabs() {
    use blam_audio::wwise::WwisePackages;
    use blam_sim::sound::sound_media::wwise_package_dir;
    use blam_tags::audio::wwise::wem::decode_wem;

    let root = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
    let event = "play_m10_servicerecord_00123";
    let french = "french(france)";
    let english = "english(us)";
    let recording = |locale: &str, id| {
        let packages = WwisePackages::open(&wwise_package_dir(&root), Some(locale)).unwrap();
        decode_wem(&packages.read_stream(id).unwrap()).unwrap()
    };
    let expected = recording(french, 1_002_998_614);
    let other = recording(english, 1_020_718_509);
    assert!(!expected.samples.is_empty() && !other.samples.is_empty());
    assert!(expected.samples != other.samples);
    let a = owner(1, "file:m10_servicerecord_00123.sound");
    let b = owner(2, "file:other.sound");
    let clip = format!("event:0:{event}:{french}");
    let (mut load, tx) = wwise_load(root.to_str().unwrap(), None);
    load.language = Some(french.into());
    let mut audio = AudioState {
        language: load.language.clone(), wwise_loading: Some(load), ..Default::default()
    };
    let ctx = egui::Context::default();
    audio.pending.push_back(SoundRequest {
        owner: Some(a.clone()), clip: Some(clip.clone()), preview: false,
        action: SoundAction::PlayEvent {
            tags_root: Some(root.clone()), language: Some(french.into()),
            event_name: event.into(), label: event.into(),
        },
    });
    audio.process(&ctx);
    assert!(audio.wwise_deferred.is_some());
    let switch = |language: &str| SoundRequest {
        owner: Some(b.clone()), clip: None, preview: false,
        action: SoundAction::SetLanguage(Some(language.to_owned())),
    };
    audio.pending.push_back(switch(english));
    tx.send(open_wwise_banks(&root, Some(french))).unwrap();
    audio.process(&ctx);
    assert_eq!(audio.language.as_deref(), Some(english));
    assert_eq!(audio.wwise_lang.as_deref(), Some(french));
    assert!(audio.wwise_deferred.is_none() && audio.wwise_loading.is_none());
    let done = audio.jobs.rx.recv_timeout(std::time::Duration::from_secs(30)).expect("French decode");
    let AudioDone::Decoded { owner, clip: played_clip, preview: false, result: Ok(wave), .. } = &done else {
        panic!("the ordinary event failed to decode");
    };
    assert_eq!(owner.as_ref(), Some(&a));
    assert_eq!(played_clip.as_deref(), Some(clip.as_str()));
    assert_eq!(wave.pcm().sample_rate, expected.sample_rate);
    assert_eq!(wave.pcm().channels, expected.channels);
    assert!(wave.pcm().samples == expected.samples, "the player did not decode the French WEM");
    assert!(wave.pcm().samples != other.samples);
    eprintln!("{event}: {} French frames match WEM 1002998614 exactly; English WEM 1020718509 has {} frames",
        expected.frame_count(), other.frame_count());

    // A second language change during the decode must neither cancel A's
    // play nor leak the French waveform into B's new cache generation.
    audio.pending.push_back(switch("german"));
    audio.process(&ctx);
    audio.apply_job(done);
    assert_eq!(audio.status_text(), Some("no audio output device"));
    assert!(audio.status_is_for(&a) && !audio.status_is_for(&b));
    assert!(audio.event_cache.get(&event.to_owned()).is_none());
}

#[test]
fn changing_clip_cancels_a_deferred_wwise_play_but_keeps_its_index() {
    let fixture = crate::core::test_kits::unique_temp_dir("deferred-wwise-selection");
    let root = fixture.join("tags");
    let packages = blam_sim::sound::sound_media::wwise_package_dir(&root);
    std::fs::create_dir_all(&packages).unwrap();
    // An AKPK v1 header with four empty tables.
    let mut package = b"AKPK".to_vec();
    for word in [36_u32, 1, 4, 4, 4, 4, 0, 0, 0, 0] {
        package.extend(word.to_le_bytes());
    }
    std::fs::write(packages.join("empty.pck"), package).unwrap();
    let banks = WwiseBanks::open_pc(&root).unwrap();
    std::fs::remove_dir_all(&fixture).unwrap();

    let a = owner(1, "file:a.sound");
    let b = owner(1, "file:b.sound");
    let failed = owner(1, "file:missing.sound");
    let (load, tx) = wwise_load(root.to_str().unwrap(), None);
    let mut audio = AudioState {
        wwise_failed: Some(WwiseFailure {
            root: root.clone(), language: None, error: "banks absent".into(),
        }),
        ..Default::default()
    };
    let ctx = egui::Context::default();
    audio.pending.push_back(preview_of(&failed, "clip", play_event(root.to_str().unwrap())));
    audio.process(&ctx);
    assert!(matches!(&audio.preview_for(&failed).unwrap().state, PreviewState::Failed(reason) if reason.contains("banks absent")));
    audio.wwise_loading = Some(load);
    audio.pending.push_back(SoundRequest {
        owner: Some(a.clone()),
        clip: Some("first".to_owned()),
        preview: false,
        action: play_event(root.to_str().unwrap()),
    });
    audio.process(&ctx);
    assert!(audio.wwise_deferred.is_some());
    assert_eq!(audio.status_text(), Some(BANK_LOADING_STATUS));

    audio
        .pending
        .push_back(preview_of(&b, "independent", inline_pcm(8)));
    audio.process(&ctx);
    audio.wait_for_audio_jobs();

    tx.send(Ok(banks)).unwrap();
    // A ready reply must not start the old play, even on a rapid round trip.
    for clip in ["second", "first"] {
        audio.pending.push_back(SoundRequest {
            owner: Some(a.clone()),
            clip: Some(clip.to_owned()),
            preview: false,
            action: SoundAction::SelectClip,
        });
    }
    audio.process(&ctx);
    audio.process(&ctx);
    assert!(audio.wwise_deferred.is_none() && audio.wwise_loading.is_none());
    assert_eq!(audio.jobs.running, 0, "the canceled play started a decode");
    assert_eq!(audio.status_text(), None);
    assert_eq!(audio.wwise_root.as_deref(), Some(root.as_path()));
    assert!(audio.wwise.is_some(), "the completed index was discarded");
    assert!(audio.preview_for(&failed).is_none(), "the old bank error blocks a new preview");
    assert!(matches!(
        audio.preview_for(&b).unwrap().state,
        PreviewState::Ready(_)
    ));
}

#[test]
fn unchanged_or_other_tab_selection_leaves_a_deferred_wwise_play_waiting() {
    let a = owner(1, "file:a.sound");
    let b = owner(1, "file:b.sound");
    let root = "/kit-a/tags";
    let (load, tx) = wwise_load(root, None);
    let mut audio = AudioState {
        wwise_loading: Some(load),
        ..Default::default()
    };
    let ctx = egui::Context::default();
    for owner in [&a, &b] {
        audio.pending.push_back(SoundRequest {
            owner: Some(owner.clone()),
            clip: Some("selected".to_owned()),
            preview: false,
            action: play_event(root),
        });
        audio.process(&ctx);
    }
    assert!(audio.status_is_for(&b) && !audio.status_is_for(&a));

    for (owner, clip) in [(&b, "selected"), (&a, "different")] {
        audio.pending.push_back(SoundRequest {
            owner: Some(owner.clone()),
            clip: Some(clip.to_owned()),
            preview: false,
            action: SoundAction::SelectClip,
        });
        audio.process(&ctx);
        assert!(audio.wwise_deferred.is_some());
    }
    tx.send(Err("missing test banks".to_owned())).unwrap();
    audio.process(&ctx);
    assert_eq!(
        audio.status_text(),
        Some("Wwise audio unavailable: missing test banks")
    );
    assert!(audio.status_is_for(&b) && !audio.status_is_for(&a));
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

#[test]
fn stop_then_play_in_one_frame_retries_a_completed_wwise_failure() {
    let root = crate::core::test_kits::unique_temp_dir("stop-and-retry-wwise");
    let tags = root.join("tags");
    let tags = tags.to_str().unwrap();
    let tab = owner(1, "file:a.sound");
    let (load, _tx) = wwise_load(tags, Some(Err("canceled load".into())));
    let mut audio = AudioState {
        wwise_loading: Some(load),
        wwise_deferred: Some(deferred_event("event", &tab, tags)),
        ..Default::default()
    };
    let ctx = egui::Context::default();
    for action in [SoundAction::Stop, play_event(tags)] {
        audio.pending.push_back(SoundRequest {
            owner: Some(tab.clone()), clip: Some("clip".into()), preview: false, action,
        });
    }
    audio.process(&ctx);
    assert_eq!(audio.status_text(), Some("stopped"));
    let spawned = crate::app::shell::worker::workers_spawned_on_this_thread();
    audio.process(&ctx);
    assert_eq!(crate::app::shell::worker::workers_spawned_on_this_thread(), spawned + 1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while audio.wwise_loading.is_some() {
        assert!(std::time::Instant::now() < deadline, "the Wwise index never answered");
        std::thread::sleep(std::time::Duration::from_millis(2));
        audio.process(&ctx);
    }
    assert!(audio.status_text().is_some_and(|reason| {
        reason.starts_with("Wwise audio unavailable:") && !reason.contains("canceled load")
    }));
    assert!(audio.status_is_for(&tab));
    std::fs::remove_dir_all(root).unwrap();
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
            sound: FmodSubsound::new(None, "k".into(), None, None),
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

/// A global request for an event without a selected clip can follow the
/// language change. A preview by itself needs no replacement worker.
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
    let (mut load, _tx) = wwise_load("/kit-a/tags", None);
    load.language.clone_from(&audio.language);
    audio.wwise_loading = Some(load);
    let mut event = deferred_event("event", &a, "/kit-a/tags");
    event.language.clone_from(&audio.language);
    audio.wwise_deferred = Some(event);
    audio.pending.push_back(SoundAction::SetLanguage(None).into());
    audio.process(&egui::Context::default());
    let load = audio.wwise_loading.as_ref().expect("the waiting play's banks reload");
    assert_eq!((load.root.as_path(), load.language.as_deref()), (Path::new("/kit-a/tags"), None));
    assert!(audio.wwise_deferred.is_some());
    assert_eq!(audio.wwise_deferred.as_ref().unwrap().language, None);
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
    let play = SoundAction::Play {
        sound: FmodSubsound::new(Some(7), "leaf".into(), None, None),
        label: "leaf".to_owned(), tags_root: None,
    };
    let event = SoundAction::PlayEvent { event_name: "e".to_owned(), language: None, label: "e".to_owned(), tags_root: None };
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
