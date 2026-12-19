//! Check the resolved recording, including requests that must stay silent.

use super::*;
use crate::app::audio::{AudioState, PreviewState, process_until_fmod_opened};
use crate::core::test_kits::{guarded_temp_dir, kit_tags};
use blam_tags::audio::{SoundBanks, banks::BankRole};

/// Compare the player's class names to the kit's actual internal flags.
/// Count a hit only if the manifest in the selected bank contains the ID.
#[test]
#[ignore = "read-only Halo 3, ODST and Reach sound census"]
fn player_and_export_agree_with_the_installed_class_tables_and_manifest_ids() {
    use blam_sim::sound::sound_classes::SoundClasses;

    for game in [GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach] {
        let root = kit_tags(game);
        let tags = crate::core::source::store::loose_tags(
            &root,
            game,
            crate::core::test_kits::definitions(),
        );
        let classes = SoundClasses::read(&tags);
        assert!(!classes.classes.is_empty(), "{:?}", classes.notes);
        let banks = SoundBanks::open_pc_language(&root, Some("english")).unwrap();
        let mut folders = vec![root.clone()];
        let (mut files, mut found, mut missing_bank, mut missing_id, mut wrong_names) =
            (0, 0, 0, 0, 0);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                let path = entry.path();
                if kind.is_dir() && !entry.file_name().eq_ignore_ascii_case("baboon_converted") {
                    folders.push(path);
                    continue;
                }
                if !kind.is_file()
                    || path
                        .extension()
                        .is_none_or(|ext| !ext.eq_ignore_ascii_case("sound"))
                {
                    continue;
                }
                let tag = TagFile::read(&path)
                    .unwrap_or_else(|error| panic!("{}: {error:?}", path.display()));
                let index = tag
                    .root()
                    .field("class")
                    .and_then(|field| field.enum_index())
                    .and_then(|i| u16::try_from(i).ok());
                let class = classes
                    .class(index)
                    .unwrap_or_else(|| panic!("{}: class {index:?}", path.display()));
                let role = BankRole::of_class(class.multilingual);
                assert_eq!(
                    sound_bank_role(&tag, Some(game)),
                    Some(role),
                    "{}",
                    path.display()
                );
                files += 1;
                let rel = sound_tag_rel(&path, &root).unwrap();
                let rows = sound_permutation_rows_for_game(&tag, None, Some(game));
                let source = RowSource {
                    h2: None,
                    language: None,
                    sound_rel: Some(&rel),
                    multi_pr: rows_span_multiple_pitch_ranges(&rows),
                };
                for row in &rows {
                    let Some(SoundAction::Play { sound, .. }) =
                        row_play_action(&tag, row, source, Some(&root))
                    else {
                        panic!("missing player row for {rel}");
                    };
                    let Some(ExtractSource::Bank(export)) =
                        row_extract_source(&tag, row, source, false, true)
                    else {
                        panic!("missing extraction row for {rel}");
                    };
                    assert_eq!(sound, export);
                    assert_eq!(sound.role, Some(role));
                    assert_eq!(
                        sound.language.as_deref(),
                        class.multilingual.then_some("english")
                    );
                    let exact = banks.resolve_by_id_in(sound.id.unwrap(), Some(role));
                    let actual = banks.resolve_for_audition(sound.id, &sound.key, sound.role);
                    assert_eq!(actual.ok(), exact, "{rel}, {}", sound.key);
                    if exact.is_some() {
                        found += 1;
                    } else {
                        if banks.has_role(role) {
                            missing_id += 1;
                        } else {
                            missing_bank += 1;
                        }
                        if !sound.key.is_empty() && banks.resolve(&sound.key).is_some() {
                            wrong_names += 1;
                        }
                    }
                }
            }
        }
        assert!(files > 0 && found > 0);
        eprintln!(
            "{game:?}: {files} sound tags, {found} exact matches, {missing_bank} without the required bank, \
            {missing_id} missing IDs, {wrong_names} rejected name substitutes"
        );
    }
}

#[test]
#[ignore = "read-only ODST and Reach FMOD kits; output is confined to scratch"]
fn missing_ids_never_play_or_extract_a_different_levels_recording() {
    for (game, path, leaf, expected, wrong) in [
        (
            GameId::Halo3Odst,
            "sound/levels/120_halo/for_int_big_quad/for_int_big_quad/loop",
            "for_int_big_quad_1",
            0x540d_2740,
            0x335f_5644, // 070_waste
        ),
        (
            GameId::HaloReach,
            "sound/levels/dlc/cex_hangemhigh/ca_heh_ext/details/quad_thunder",
            "quad_thunder1",
            0x053f_7a81,
            0xd660_3114, // main_menu/omaha
        ),
    ] {
        let root = kit_tags(game);
        let file = root.join(path).with_extension("sound");
        let tag = TagFile::read(&file).expect("read the missing-ID fixture");
        let rel = sound_tag_rel(&file, &root).unwrap();
        let rows = sound_permutation_rows_for_game(&tag, None, Some(game));
        let row = rows.iter().find(|r| r.name_raw == leaf).unwrap();
        let source = RowSource {
            h2: None,
            language: Some("french"),
            sound_rel: Some(&rel),
            multi_pr: rows_span_multiple_pitch_ranges(&rows),
        };
        let action = row_play_action(&tag, row, source, Some(&root)).unwrap();
        let SoundAction::Play { sound, .. } = &action else {
            panic!("expected a bank-backed row")
        };
        assert_eq!(sound.id, Some(expected));
        assert_eq!(sound.role, Some(BankRole::Shared));
        assert_eq!(sound.language, None);
        let banks = SoundBanks::open_pc(&root).unwrap();
        assert_eq!(banks.resolve_by_id(expected), None);
        let substitute = banks
            .resolve(leaf)
            .expect("legacy lookup would have played the wrong sample");
        assert_eq!(
            Some(substitute),
            banks.resolve_by_id_in(wrong, Some(BankRole::Shared))
        );
        eprintln!(
            "{game:?} {leaf}: 0x{expected:08x} absent; rejected 0x{wrong:08x}, subsound {}",
            substitute.1
        );

        let ctx = egui::Context::default();
        let mut audio = AudioState::default();
        let owner = SoundOwner {
            kit: crate::app::kits::kit::KitId(1),
            key: rel.clone(),
        };
        let request = |preview| SoundRequest {
            owner: Some(owner.clone()),
            clip: Some(leaf.to_owned()),
            preview,
            action: action.clone(),
        };
        audio.pending.push_back(request(true));
        process_until_fmod_opened(&mut audio);
        audio.pending.push_back(request(true));
        audio.process(&ctx);
        audio.wait_for_audio_jobs();
        let error = format!("ID 0x{expected:08x}");
        assert!(matches!(&audio.preview_for(&owner).unwrap().state,
            PreviewState::Failed(reason) if reason.contains(&error)));
        audio.pending.push_back(request(false));
        process_until_fmod_opened(&mut audio);
        audio.wait_for_audio_jobs();
        assert!(audio.playback(Some(&owner)).is_none());
        assert!(audio.status_text().unwrap().contains(&error));

        // Preflight has to check every dependency before writing even the
        // first unrelated, valid item. Both destinations are under scratch.
        let scratch = guarded_temp_dir("wrong-bank-preflight");
        let bank = row_extract_source(&tag, row, source, false, true).unwrap();
        assert!(matches!(&bank, ExtractSource::Bank(target) if target == sound));
        let items = vec![
            ExtractItem {
                out_path: scratch.join("first.ogg"),
                source: ExtractSource::Raw(vec![1, 2, 3]),
            },
            ExtractItem {
                out_path: scratch.join("missing.wav"),
                source: bank,
            },
        ];
        audio.run_extract(sound_extract_request(items, Some(&root), leaf.into()), &ctx);
        audio.wait_for_audio_jobs();
        assert!(
            audio.status_text().is_some_and(|status| {
                status.starts_with("Extraction cancelled") && status.contains(&error)
            }),
            "{:?}",
            audio.status
        );
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
    }
}

#[test]
#[ignore = "read-only Halo 4 English Wwise kit; WAVs are written to scratch"]
fn external_voice_exports_match_the_exact_authored_recordings() {
    use blam_audio::wwise::WwisePackages;
    use blam_sim::sound::sound_media::wwise_package_dir;
    use blam_tags::audio::wwise::wem::decode_wem;

    let game = GameId::Halo4;
    let root = kit_tags(game);
    let tag = TagFile::read(
        root.join("sound/dialog/combat/masterchief/default/09_involuntary/ass_grabbed.sound"),
    )
    .unwrap();
    let scratch = guarded_temp_dir("external-voice-export");
    let language = Some("english(us)");
    let items = referenced_sound_extract_items(&tag, Some(game), scratch.path(), None, language);
    let mut checks = Vec::new();
    for (variant, expected_id, frames) in [(0, 3_999_326_682, 20_072), (2, 3_815_374_908, 21_792)] {
        let item = items
            .iter()
            .find(|item| {
                matches!(&item.source,
            ExtractSource::ExternalEvent { binding, .. } if binding.variant == variant)
            })
            .unwrap();
        let ExtractSource::ExternalEvent {
            binding,
            name,
            language: selected,
        } = &item.source
        else {
            unreachable!()
        };
        assert_eq!(name, "play_euv61_masterchief3d");
        assert_eq!(selected.as_deref(), language);
        assert_eq!(binding.file_id, expected_id);
        checks.push((item.out_path.clone(), expected_id, frames));
    }
    assert!(
        items
            .iter()
            .all(|item| item.out_path.parent() == Some(scratch.path()))
    );
    let count = items.len();
    let mut audio = AudioState::default();
    audio.run_extract(
        sound_extract_request(items, Some(&root), "ass_grabbed".into()),
        &egui::Context::default(),
    );
    audio.wait_for_audio_jobs();
    assert_eq!(
        std::fs::read_dir(scratch.path()).unwrap().count(),
        count,
        "{:?}",
        audio.status
    );
    let packages = WwisePackages::open(&wwise_package_dir(&root), language).unwrap();
    for (path, id, frames) in checks {
        let bytes = packages.read_external(id).unwrap();
        let pcm = decode_wem(&bytes).unwrap();
        assert_eq!((pcm.sample_rate, pcm.frame_count()), (48_000, frames));
        let wav = std::fs::read(path).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav[22..24], pcm.channels.to_le_bytes());
        assert_eq!(wav[24..28], pcm.sample_rate.to_le_bytes());
        assert_eq!(wav.len(), 44 + pcm.samples.len() * 2);
        assert!(
            wav[44..]
                .iter()
                .copied()
                .eq(pcm.samples.iter().flat_map(|s| s.to_le_bytes()))
        );
        eprintln!("{id}.wem: {frames} frames at 48 kHz, exported PCM matches");
    }
    // The same bank directories contain English. With an explicitly
    // absent locale the output must not be silently filled from it.
    let missing = scratch.join("not-installed");
    let mut items = referenced_sound_extract_items(
        &tag,
        Some(game),
        &missing,
        None,
        Some("absent-test-locale"),
    );
    items.truncate(1);
    items.push(ExtractItem {
        out_path: missing.join("ordinary.wav"),
        source: ExtractSource::Event {
            name: "play_m30_a_60_sfx".into(),
            language: Some("absent-test-locale".into()),
        },
    });
    assert_eq!(items.len(), 2);
    audio.run_extract(
        sound_extract_request(items, Some(&root), "missing locale".into()),
        &egui::Context::default(),
    );
    audio.wait_for_audio_jobs();
    assert!(!missing.exists());
    assert!(audio.status_text().is_some_and(
        |status| status.starts_with("extracted 0/2") && status.contains("absent-test-locale")
    ));
}
