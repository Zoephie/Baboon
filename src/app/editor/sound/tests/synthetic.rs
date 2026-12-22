use super::*;
use super::support::run;
use blam_sim::sound::sound_media::MediaSource;

/// A Halo CE permutation with no samples has no audio, and is not
/// listed as an FMOD bank row the kit has no bank for.
#[test]
fn a_ce_permutation_without_samples_is_not_a_bank_row() {
    let tag = ce_sound(2, 0);
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    assert!(rows.is_empty(), "{} rows", rows.len());
}

/// A sound with hundreds of permutations lists, and so extracts, every
/// one of them.
#[test]
fn every_permutation_is_a_row_however_many_there_are() {
    let tag = ce_sound(401, 1);
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    assert_eq!(rows.len(), 401);
}

/// Two pitch ranges are two, whatever their names: the subsound id's
/// folder follows the tag's range count, and same-named ranges hid it.
#[test]
fn pitch_ranges_are_counted_by_range_not_by_name() {
    let row = |pr_index: usize, pitch_range_count: usize| SoundPermRow {
        pitch_range: "default".to_owned(),
        name: format!("perm_{pr_index}"),
        pitch_range_raw: "default".to_owned(),
        name_raw: format!("perm_{pr_index}"),
        pitch_range_count,
        pr_index,
        perm_index: 0,
        kind: RowKind::Bank(None),
        gain_db: None,
        skip_fraction: None,
        inline_bytes: 0,
    };
    assert!(rows_span_multiple_pitch_ranges(&[row(0, 2), row(1, 2)]));
    assert!(!rows_span_multiple_pitch_ranges(&[row(0, 1), row(0, 1)]));
    assert!(!rows_span_multiple_pitch_ranges(&[]));
}

/// The tag's pitch-range count decides the subsound id's folder, not the
/// ranges rows came from: a second range with no permutations gives no rows,
/// but the engine (halo3_sapien `sub_140600800`) still folds the name in.
#[test]
fn a_second_pitch_range_without_permutations_still_counts() {
    let mut tag = ce_sound(1, 16);
    {
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut("pitch ranges").expect("pitch ranges");
        field.as_block_mut().expect("pitch ranges is a block").add_element();
    }
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo3));
    assert_eq!(rows.len(), 1, "the empty range gives no row");
    assert!(rows_span_multiple_pitch_ranges(&rows));
}

/// An unnamed pitch range and an unnamed permutation hash as empty names
/// (`sound\x\\`), never as their `pitch range 0` / `#0` labels.
#[test]
fn the_subsound_id_hashes_raw_names_not_labels() {
    let row = SoundPermRow {
        pitch_range: "pitch range 0".to_owned(),
        name: "#0".to_owned(),
        pitch_range_raw: String::new(),
        name_raw: String::new(),
        pitch_range_count: 2,
        pr_index: 0,
        perm_index: 0,
        kind: RowKind::Bank(None),
        gain_db: None,
        skip_fraction: None,
        inline_bytes: 0,
    };
    let id = row_bank_id(Some("sound\\x"), true, &row);
    assert_eq!(id, Some(blam_tags::audio::fmod_bank_subsound_id_hash("sound\\x", Some(""), "")));
    assert_ne!(id, Some(blam_tags::audio::fmod_bank_subsound_id_hash("sound\\x", Some("pitch range 0"), "#0")));
    // One range: an unnamed one still folds (as an empty component); only
    // `|default|` stays out.
    let single = SoundPermRow { pitch_range_count: 1, name_raw: "p".to_owned(), ..row };
    assert_eq!(
        row_bank_id(Some("sound\\x"), false, &single),
        Some(blam_tags::audio::fmod_bank_subsound_id_hash("sound\\x", Some(""), "p"))
    );
    let default = SoundPermRow { pitch_range_raw: "|default|".to_owned(), ..single };
    assert_eq!(
        row_bank_id(Some("sound\\x"), false, &default),
        Some(blam_tags::audio::fmod_bank_subsound_id_hash("sound\\x", None, "p"))
    );
}

/// Every permutation of an inline CE sound is a row that plays its own
/// samples, in tag order, at the tag's format.
#[test]
fn a_ce_sound_lists_each_inline_permutation() {
    let tag = ce_sound(3, SAMPLE_RATE);
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    assert_eq!(rows.len(), 3);
    for (index, row) in rows.iter().enumerate() {
        // A Halo CE permutation's `name` is a 32-character `string`, not a
        // string id; the row carries it. (Rows used to be named by index,
        // `#0`, `#1`…, and extraction wrote `#0.wav`.)
        assert_eq!(row.name, format!("perm_{index}"));
        assert_eq!((row.pr_index, row.perm_index), (0, index));
        assert_eq!(row.inline_bytes, SAMPLE_RATE * 2);
        match row.kind {
            RowKind::InlinePermutation {
                codec: Some(InlineCodec::Pcm { big_endian }),
                channels,
                sample_rate,
                ..
            } => {
                // CE's plain `none` compression is little-endian PCM.
                assert!(!big_endian);
                assert_eq!((channels, sample_rate), (1, SAMPLE_RATE as u32));
            }
            _ => panic!("{index}: not an inline permutation"),
        }
    }
    assert!(!rows_span_multiple_pitch_ranges(&rows));
    assert!(is_default_pitch_range(&rows[0].pitch_range));

    // The second permutation plays its own bytes.
    let recordings = recordings_in(&kit_of(GameId::HaloCe, &tag), &sound_named(THING), None);
    let start = row_start(&rows[1], from_tag(&recordings)).unwrap();
    assert_eq!(start.label, rows[1].name, "labelled as its row");
    let (in_tag, codec, channels, sample_rate) = tag_samples(&start.source);
    assert_eq!(codec, InlineCodec::Pcm { big_endian: false });
    assert_eq!((channels, sample_rate), (1, SAMPLE_RATE as u32));
    let read = in_tag.read().unwrap();
    assert_eq!(read.bytes, samples(1, SAMPLE_RATE));
    assert_eq!(read.pieces, [SAMPLE_RATE * 2]);
}

/// While a worker finds the recordings no row has anything to play yet, and
/// one it could not find says why.
#[test]
fn a_row_waits_for_its_recording_or_says_why_there_is_none() {
    let tag = ce_sound(1, 16);
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    assert!(row_start(&rows[0], from_tag(&Recordings::Loading)).is_none());
    let failed = Recordings::Failed(std::sync::Arc::from("the disk is gone"));
    let start = row_start(&rows[0], from_tag(&failed)).unwrap();
    assert_eq!(decoded(&start.source).unwrap_err(), "the disk is gone");
}

/// The same permutations under a Halo 3-family game are bank rows: their
/// `samples` are placeholders there, whatever they hold.
#[test]
fn a_bank_game_reads_every_row_as_a_bank_subsound() {
    let tag = ce_sound(2, 16);
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo3));
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| matches!(row.kind, RowKind::Bank(_))));
    let source = from_banks(&rows, Path::new("/kit/tags"), THING, None);
    let start = row_start(&rows[0], source).unwrap();
    assert_eq!(start.label, rows[0].name);
    let MediaSource::Fmod { subsound_id, key, allow_name_fallback, .. } = &planned(&start.source).media.source else {
        panic!("a bank row plays from the banks");
    };
    // Keyed by the row's name.
    assert_eq!(**key, *rows[0].name);
    // The fixture's pitch range is unnamed: it folds in as an empty component,
    // not as its `pitch range 0` label.
    let id = blam_tags::audio::fmod_bank_subsound_id_hash(THING, Some(""), "perm_0");
    assert_eq!(*subsound_id, Some(id));
    assert!(!allow_name_fallback, "another tag's sound of the same name is another sound");
}

/// Extraction lays a lone default pitch range out flat, one WAV per
/// permutation, decoding the inline PCM.
#[test]
fn ce_extraction_writes_one_wav_per_permutation_flat() {
    let tag = ce_sound(2, 32);
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    let kit = kit_of(GameId::HaloCe, &tag);
    let recordings = recordings_in(&kit, &sound_named(THING), None);
    let base = Path::new("data/sound/test");
    let items = build_extract_items(&rows, from_tag(&recordings), base, true);
    // One `<permutation name>.wav` per row, flat under `base`.
    let paths: Vec<_> = items.iter().map(|item| item.out_path.clone()).collect();
    let expected = vec![base.join("perm_0.wav"), base.join("perm_1.wav")];
    assert_eq!(paths, expected);
    for (index, item) in items.iter().enumerate() {
        let ExtractSource::Clip(clip) = &item.source else {
            panic!("PCM is decoded even with raw passthrough on");
        };
        let (in_tag, _, channels, sample_rate) = tag_samples(clip);
        assert_eq!(in_tag.read().unwrap().bytes, samples(index, 32));
        assert_eq!((channels, sample_rate), (1, SAMPLE_RATE as u32));
    }

    // From the browser: the same layout, under the kit's data folder.
    let root = crate::core::test_kits::unique_temp_path("sound-synthetic");
    let layout = KitLayout {
        root: root.clone(),
        tags: root.join("tags"),
        data: root.join("data"),
    };
    let items = browser_sound_extract_items(&kit, &sound_named(THING), &layout, None, true).unwrap();
    let paths: Vec<_> = items.iter().map(|item| item.out_path.clone()).collect();
    let expected: Vec<_> = rows
        .iter()
        .map(|row| root.join("data/sound/test/thing").join(format!("{}.wav", row.name)))
        .collect();
    assert_eq!(paths, expected);
}

/// A Halo CE sound has one stream in no language: a language picked
/// for some other sound does not send its single-language extract into
/// `data_<language>\`.
#[test]
fn a_ce_sound_extracts_under_data_whatever_language_is_picked() {
    let tag = ce_sound(1, 32);
    let root = crate::core::test_kits::unique_temp_path("sound-synthetic-language");
    let layout = KitLayout {
        root: root.clone(),
        tags: root.join("tags"),
        data: root.join("data"),
    };
    let kit = kit_of(GameId::HaloCe, &tag);
    let items = browser_sound_extract_items(&kit, &sound_named(THING), &layout, Some("german"), false).unwrap();
    assert!(!items.is_empty());
    assert!(items.iter().all(|item| item.out_path.starts_with(root.join("data"))), "{:?}",
        items.iter().map(|item| &item.out_path).collect::<Vec<_>>());
}

/// The player titles itself with the permutation count, lists each clip's
/// length from its inline samples, asks for the selected clip's waveform,
/// and plays the selected clip's own bytes.
#[test]
fn the_ce_player_previews_and_plays_the_selected_permutation() {
    let tag = ce_sound(3, SAMPLE_RATE);
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    let (painted, queued) = run(&tag, &[]);
    for expected in [
        "Sound Player",
        "(3)",
        // The clip's length, read from its inline samples before any decode.
        "0:00.000 / 0:01.000",
        "pcm \u{b7} mono \u{b7} 22.05 kHz",
        "Extract All",
    ] {
        assert!(
            painted.iter().any(|text| text == expected),
            "{expected}: {painted:?}"
        );
    }
    assert!(
        painted.iter().any(|text| *text == rows[0].name),
        "the first clip is selected: {painted:?}"
    );
    let previews: Vec<&SoundRequest> = queued.iter().filter(|request| request.preview).collect();
    assert!(!previews.is_empty(), "no waveform preview was requested");
    assert!(previews.iter().all(|request| request.clip.as_deref() == Some("0:0:")));
    assert!(
        queued.iter().all(|request| request.preview),
        "drawing alone played something"
    );

    // In the header "▶" is Play, then Next after Stop.
    let (_, queued) = run(&tag, &[("\u{25B6}", 0)]);
    let play = queued
        .iter()
        .find(|request| !request.preview)
        .expect("Play queued nothing");
    assert_eq!(play.clip.as_deref(), Some("0:0:"));
    let SoundAction::Play { source, label } = &play.action else {
        panic!("the button plays the clip");
    };
    assert_eq!(tag_samples(source).0.read().unwrap().bytes, samples(0, SAMPLE_RATE));
    assert_eq!(*label, rows[0].name);

    // Next selects the second permutation (and plays nothing while stopped).
    let (painted, queued) = run(&tag, &[("\u{25B6}", 1)]);
    assert!(painted.iter().any(|text| *text == rows[1].name), "{painted:?}");
    // The selection notice cancels any late Play. It is the only action
    // other than waveform requests allowed while the player is stopped.
    let mut actions = queued.iter().filter(|request| !request.preview);
    let selection = actions.next().expect("Next did not notify the audio worker");
    assert!(matches!(selection.action, SoundAction::SelectClip));
    assert_eq!(selection.clip.as_deref(), Some("0:1:"));
    assert!(actions.next().is_none(), "Next also queued playback");
    let second = queued.iter()
        .find(|request| request.preview && request.clip.as_deref() == Some("0:1:"))
        .expect("no preview of the second permutation");
    assert_eq!(second.owner, selection.owner);
    let SoundAction::Play { source, label } = &second.action else {
        panic!("the new waveform is of the selected clip");
    };
    assert_eq!(tag_samples(source).0.read().unwrap().bytes, samples(1, SAMPLE_RATE));
    assert_eq!(*label, rows[1].name);
}

/// A looping sound lists the sounds its tracks and detail sounds reference,
/// one clip each, under the part that plays it — the first selected.
#[test]
fn a_header_count_over_capped_rows_says_it_covers_only_those_rows() {
    assert_eq!(partial_count(1200, "sounds", Some((600, "vocalizations"))), "1200 sounds in the first 600 vocalizations");
    assert_eq!(partial_count(12, "references", None), "12 references");
}

#[test]
fn a_track_named_like_a_detail_sound_stays_under_its_own_name() {
    let mut tag = h3_tag("sound_looping");
    add_element(&mut tag, "tracks");
    set_field(&mut tag, "tracks[0]/name", "detail wind");
    set_field(&mut tag, "tracks[0]/in", "sound\\test\\loop_in.sound");
    let refs = sound_looping_refs(&tag);
    assert_eq!(refs[0].player_group(), "detail wind");
    assert_eq!(refs[0].part, "in");
}

#[test]
fn a_looping_sound_lists_its_component_sounds() {
    let mut tag = h3_tag("sound_looping");
    add_element(&mut tag, "tracks");
    set_field(&mut tag, "tracks[0]/name", "ambience");
    set_field(&mut tag, "tracks[0]/in", "sound\\test\\loop_in.sound");
    set_field(&mut tag, "tracks[0]/loop", "sound\\test\\loop.sound");
    add_element(&mut tag, "detail sounds");
    set_field(&mut tag, "detail sounds[0]/sound", "sound\\test\\chirp.sound");
    let refs = sound_looping_refs(&tag);
    let labels: Vec<(String, &str)> = refs
        .iter()
        .map(|component| (component.label(), component.path.as_str()))
        .collect();
    assert_eq!(
        labels,
        [
            ("ambience \u{b7} in".to_owned(), "sound\\test\\loop_in"),
            ("ambience \u{b7} loop".to_owned(), "sound\\test\\loop"),
            ("detail 0 \u{b7} sound".to_owned(), "sound\\test\\chirp"),
        ]
    );
    let (painted, queued) = run_drawing("halo3_mcc", &[], &|ui, edit| {
        draw_sound_looping_player(ui, &tag, edit)
    });
    for expected in [
        "Sound Looping Player",
        "(3)",
        "ambience \u{25B8} in \u{b7} loop_in",
        // Its length is unknown until the referenced tag is decoded.
        "0:00.000 / -:--.---",
        // The footer: what it plays, the selected one, extracting them.
        "3 sounds",
        "loop_in",
        "Extract All",
        "Extract loop_in",
    ] {
        assert!(
            painted.iter().any(|text| text == expected),
            "{expected}: {painted:?}"
        );
    }
    assert!(
        queued.iter().all(|request| request.preview),
        "drawing alone played something"
    );
}

/// A dialogue tag's overview counts its vocalizations and the sounds they
/// reference, and a CE dialogue (no vocalization block) says where to edit.
#[test]
fn a_dialogue_overview_counts_its_vocalizations() {
    let mut tag = h3_tag("dialogue");
    for (index, (name, sound)) in [("hail", "sound\\dialog\\hail"), ("pain", "")]
        .into_iter()
        .enumerate()
    {
        add_element(&mut tag, "vocalizations");
        set_field(&mut tag, &format!("vocalizations[{index}]/vocalization"), name);
        if !sound.is_empty() {
            set_field(
                &mut tag,
                &format!("vocalizations[{index}]/sound"),
                &format!("{sound}.sound"),
            );
        }
    }
    let (painted, _) = run_drawing("halo3_mcc", &[], &|ui, edit| {
        draw_dialogue_summary(ui, &tag, edit)
    });
    assert!(
        painted
            .iter()
            .any(|text| text.starts_with("Vocalizations (2")),
        "{painted:?}"
    );
    // One vocalization references a sound and one doesn't.
    assert!(
        painted
            .iter()
            .any(|text| text == "Dialogue Overview (2 vocalizations, 1 sounds)"),
        "{painted:?}"
    );

    let classic = new_tag_for("haloce_mcc", "dialogue");
    let (painted, _) = run_drawing("haloce_mcc", &[], &|ui, edit| {
        draw_dialogue_summary(ui, &classic, edit)
    });
    assert!(
        painted
            .iter()
            .any(|text| text.starts_with("Classic Halo CE dialogue")),
        "{painted:?}"
    );
}

/// A material effects tag lists each material's effect and sound, skipping
/// the deprecated "old materials" block.
#[test]
fn a_material_effects_overview_lists_material_rows() {
    let mut tag = h3_tag("material_effects");
    add_element(&mut tag, "effects");
    add_element(&mut tag, "effects[0]/sounds");
    set_field(&mut tag, "effects[0]/sounds[0]/material name", "metal");
    set_field(
        &mut tag,
        "effects[0]/sounds[0]/tag (effect or sound)",
        "sound\\materials\\metal_hit.sound",
    );
    add_element(&mut tag, "effects[0]/old materials (DO NOT USE)");
    set_field(
        &mut tag,
        "effects[0]/old materials (DO NOT USE)[0]/material name",
        "deprecated_stone",
    );
    let (painted, _) = run_drawing("halo3_mcc", &[], &|ui, edit| {
        draw_material_effects_summary(ui, &tag, edit)
    });
    assert!(painted.iter().any(|text| text == "metal"), "{painted:?}");
    assert!(
        !painted.iter().any(|text| text == "deprecated_stone"),
        "{painted:?}"
    );
}

/// The sound classes overview counts the classes the tag defines.
#[test]
fn a_sound_classes_overview_counts_its_classes() {
    let mut tag = h3_tag("sound_classes");
    for _ in 0..3 {
        add_element(&mut tag, "sound classes");
    }
    let (painted, _) = run_drawing("halo3_mcc", &[], &|ui, edit| {
        draw_sound_classes_summary(ui, &tag, edit)
    });
    assert!(
        painted
            .iter()
            .any(|text| text == "Sound Classes Overview (3)"),
        "{painted:?}"
    );
}
