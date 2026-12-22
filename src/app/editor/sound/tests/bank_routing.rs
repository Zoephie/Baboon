//! Check the resolved recording, including requests that must stay silent.

use super::*;
use crate::core::test_kits::{guarded_temp_dir, kit_tags};
use blam_sim::sound::sound_media::{MediaRef, MediaSource, PlannedMedia};
use blam_sim::tag_files::test_kits::kit;
use blam_tags::audio::{SoundBanks, banks::BankRole};

/// Compare the player's class names to the kit's actual internal flags.
/// Count a hit only if the manifest in the selected bank contains the ID.
#[test]
#[ignore = "read-only Halo 3, ODST and Reach sound census"]
fn player_and_export_agree_with_the_installed_class_tables_and_manifest_ids() {
    use blam_sim::sound::sound_classes::SoundTables;

    for game in [GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach] {
        let Some(kit) = kit(game) else {
            continue;
        };
        let root = kit_tags(game);
        let tables = kit.tags().runtime::<SoundTables>((b"matg", r"globals\globals"), &false).unwrap();
        let classes = &tables.classes;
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
                let source = from_banks(&rows, &root, &rel, None);
                for row in &rows {
                    let played = row_clip(row, source).unwrap();
                    let Some(ExtractSource::Clip(export)) = row_extract_source(row, source, false, true) else {
                        panic!("missing extraction row for {rel}");
                    };
                    let sound = planned(&played);
                    assert_eq!(sound, planned(&export));
                    assert_eq!(sound.localized, Some(class.multilingual));
                    let MediaSource::Fmod { subsound_id, key, language, allow_name_fallback, .. } = &sound.media.source
                    else {
                        panic!("{rel} is not in the banks");
                    };
                    assert_eq!(language.as_deref(), class.multilingual.then_some("english"));
                    assert!(!allow_name_fallback, "{rel}, {key}");
                    let exact = banks.resolve_by_id_in(subsound_id.unwrap(), Some(role));
                    if exact.is_some() {
                        found += 1;
                    } else {
                        if banks.has_role(role) {
                            missing_id += 1;
                        } else {
                            missing_bank += 1;
                        }
                        if !key.is_empty() && banks.resolve(key).is_some() {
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
        if !file.exists() {
            eprintln!("skip {game:?}: {} missing", file.display());
            continue;
        }
        let tag = TagFile::read(&file).expect("read the missing-ID fixture");
        let rel = sound_tag_rel(&file, &root).unwrap();
        let rows = sound_permutation_rows_for_game(&tag, None, Some(game));
        let row = rows.iter().find(|r| r.name_raw == leaf).unwrap();
        let source = from_banks(&rows, &root, &rel, Some("french"));
        let clip = row_clip(row, source).unwrap();
        let sound = planned(&clip);
        let MediaSource::Fmod { subsound_id, language, .. } = &sound.media.source else {
            panic!("expected a bank-backed row")
        };
        assert_eq!(*subsound_id, Some(expected));
        assert_eq!(sound.localized, Some(false));
        assert_eq!(*language, None);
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

        let why = decoded(&clip).expect_err("another level's recording would play");
        assert!(why.contains(leaf), "{why}");

        // Every recording is looked up before even the first, unrelated and
        // valid item is written.
        let scratch = guarded_temp_dir("wrong-bank");
        let tone = MediaRef::synthetic("tone", 480, 1, 48_000, 440.0);
        let tone = PlannedMedia { media: std::sync::Arc::new(tone), localized: None };
        let status = extracted(vec![
            ExtractItem {
                out_path: scratch.join("first.wav"),
                source: ExtractSource::Clip(ClipSource::Media(tone)),
            },
            ExtractItem {
                out_path: scratch.join("missing.wav"),
                source: row_extract_source(row, source, false, true).unwrap(),
            },
        ]);
        assert!(
            status.text().starts_with("Extraction cancelled") && status.text().contains(&format!("0x{expected:08x}")),
            "{status:?}"
        );
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
    }
}

#[test]
#[ignore = "read-only Halo 4 English Wwise kit; WAVs are written to scratch"]
fn external_voice_exports_match_the_exact_authored_recordings() {
    let game = GameId::Halo4;
    let Some(kit) = kit(game) else {
        return;
    };
    let root = kit_tags(game);
    let sound = sound_named(r"sound\dialog\combat\masterchief\default\09_involuntary\ass_grabbed");
    let scratch = guarded_temp_dir("external-voice-export");
    let language = "english(us)";
    let items = sound_extract_items(&kit, &sound, Some(&root), Languages::Chosen(Some(language)), |_, _| {
        Some(scratch.path().to_path_buf())
    })
    .unwrap();
    let mut checks = Vec::new();
    for (variant, expected_id, frames) in [(0, 3_999_326_682, 20_072), (2, 3_815_374_908, 21_792)] {
        let (item, event, voice, selected) = items
            .iter()
            .find_map(|item| {
                let ExtractSource::Clip(clip) = &item.source else {
                    return None;
                };
                let MediaSource::WwiseEvent { event, external: Some(voice), language, .. } =
                    &planned(clip).media.source
                else {
                    return None;
                };
                (voice.variant == variant).then_some((item, event, voice, language))
            })
            .unwrap();
        assert_eq!(&**event, "play_euv61_masterchief3d");
        assert_eq!(selected.as_deref(), Some(language));
        assert_eq!(voice.file_id, expected_id);
        checks.push((item.out_path.clone(), expected_id, frames));
    }
    assert!(items.iter().all(|item| item.out_path.parent() == Some(scratch.path())));
    let count = items.len();
    let status = extracted(items);
    assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), count, "{status:?}");
    for (path, id, frames) in checks {
        let (channels, rate, samples) = read_wav(&path);
        assert_eq!((rate, samples.len() / usize::from(channels)), (48_000, frames), "{id}.wem");
        assert!(samples.iter().any(|sample| *sample != 0), "{id}.wem is silent");
    }

    // The same bank directories contain English. With an explicitly
    // absent locale the output must not be silently filled from it.
    let missing = scratch.join("not-installed");
    let absent = Some("absent-test-locale");
    let mut items = sound_extract_items(&kit, &sound, Some(&root), Languages::Chosen(absent), |_, _| {
        Some(missing.clone())
    })
    .unwrap();
    items.truncate(1);
    let place = ClipPlace { kit: Some(&kit), tags_root: Some(&root), language: absent };
    items.push(ExtractItem {
        out_path: missing.join("ordinary.wav"),
        source: ExtractSource::Clip(place.event("play_m30_a_60_sfx", None)),
    });
    assert_eq!(items.len(), 2);
    let status = extracted(items);
    assert!(!missing.exists());
    assert!(status.text().starts_with("extracted 0/2"), "{status:?}");
}
