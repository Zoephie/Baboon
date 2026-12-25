use super::*;
use blam_sim::sound::sound_media::MediaSource;
use blam_sim::tag_files::test_kits;
use blam_tags::audio::banks::BankRole;

// Editor unit and fixture tests.

/// Whether any of `samples` is loud enough to hear.
fn is_audible(samples: &[i16]) -> bool {
    samples.iter().any(|sample| sample.unsigned_abs() > 64)
}

/// The extract-layout default-range detector matches the tool's `|default|`
/// rule plus our synthesized placeholder for unnamed ranges.
#[test]
fn default_pitch_range_detection() {
    assert!(is_default_pitch_range(""));
    assert!(is_default_pitch_range("|default|"));
    assert!(is_default_pitch_range("default"));
    assert!(is_default_pitch_range("pitch range 0"));
    assert!(is_default_pitch_range("pitch range 12"));
    assert!(!is_default_pitch_range("close"));
    assert!(!is_default_pitch_range("pitch range x"));
}

/// An FMOD game's default language extracts to `data\`, and a sound whose
/// permutations live in the shared `sfx.fsb` has no language to extract for at
/// all, whatever the picker says.
#[test]
fn a_sound_extracts_where_its_own_language_rules_put_it() {
    let layout = KitLayout::from_tags_folder(Path::new("/h3ek/tags")).unwrap();
    // The folder a Halo 3 sound of `class` extracts to, the language of the
    // bank it is read from, and whether that is the language's own bank.
    let extract = |class: &str, language: &str| {
        let mut tag = new_tag_for("halo3_mcc", "sound");
        set_field(&mut tag, "class", class);
        add_element(&mut tag, "pitch ranges");
        add_element(&mut tag, "pitch ranges[0]/permutations");
        let kit = kit_of(GameId::Halo3, &tag);
        let items = browser_sound_extract_items(&kit, &sound_named(THING), &layout, Some(language), false).unwrap();
        let [item] = &items[..] else {
            panic!("one permutation is one file, not {}", items.len());
        };
        let ExtractSource::Clip(clip) = &item.source else {
            panic!("FMOD audio is decoded");
        };
        let sound = planned(clip);
        let MediaSource::Fmod { language, .. } = &sound.media.source else {
            panic!("not in the banks: {:?}", sound.media.source);
        };
        (item.out_path.parent().unwrap().to_path_buf(), language.as_deref().map(str::to_owned), sound.localized)
    };
    let data = PathBuf::from("/h3ek/data/sound/test/thing");

    // English is the default language: read from its own bank, written to
    // `data\`, not to a `data_english\` no tool reads back.
    assert_eq!(extract("mission_dialog", "english"), (data.clone(), Some("english".to_owned()), Some(true)));
    // A language that is not the default keeps its folder.
    assert_eq!(
        extract("mission_dialog", "japanese"),
        (PathBuf::from("/h3ek/data_japanese/sound/test/thing"), Some("japanese".to_owned()), Some(true)),
    );
    // A sound of a class that is not multilingual is all in `sfx.fsb`: no bank
    // language to ask for, and so nothing to name a folder after either.
    assert_eq!(extract("projectile_impact", "japanese"), (data, None, Some(false)));
}

/// A Halo 2 sound plays the chosen language only when it has it, else
/// English, and its files follow what plays: the shared picker can hold
/// another game's language.
#[test]
fn a_halo2_sound_without_the_language_extracts_as_english() {
    let Some(kit) = test_kits::kit(GameId::Halo2) else {
        return;
    };
    let layout = KitLayout::from_tags_folder(&crate::core::test_kits::h2ek_tags()).unwrap();
    let sound = sound_named(r"sound\dialog\combat\elite_dogmatic\01_alert\seefoe");
    let read = kit.tags().raw(&sound).expect("the Halo 2 sound");
    let h2 = h2_sound_for_game(&read.tag, Some(GameId::Halo2)).expect("a Halo 2 sound reads as one");
    assert!(!h2.has_language("polish"), "the sound has Polish, so this tests nothing");
    let items = browser_sound_extract_items(&kit, &sound, &layout, Some("polish"), false).unwrap();
    assert!(!items.is_empty());
    for item in &items {
        assert!(item.out_path.starts_with(&layout.data), "{}", item.out_path.display());
        let ExtractSource::Clip(clip) = &item.source else {
            panic!("Halo 2 audio is decoded");
        };
        assert_eq!(tag_samples(clip).0.language.as_deref(), Some("english"));
    }
}

/// Whether a sound has languages follows its class, as the tool's FMOD
/// language export does, never its folder: a dialogue class outside
/// `sound\dialog\` is localized, and a weapon class inside it is not.
/// The classes are matched by name, so ODST's `arg` (where Halo 3 has
/// `mission_unused0`) and Reach's `multiplayer_dialog` count in their own
/// games only.
#[test]
fn a_sounds_languages_follow_its_class_not_its_path() {
    let sound_as = |game: &str, class: &str| {
        let mut tag = new_tag_for(game, "sound");
        set_field(&mut tag, "class", class);
        tag
    };
    let h3 = Some(GameId::Halo3);
    assert!(!sound_audio_is_shared(&sound_as("halo3_mcc", "unit_dialog"), h3));
    assert!(!sound_audio_is_shared(&sound_as("halo3_mcc", "cinematic_dialog"), h3));
    assert!(sound_audio_is_shared(&sound_as("halo3_mcc", "weapon_fire"), h3));
    let odst = Some(GameId::Halo3Odst);
    assert!(!sound_audio_is_shared(&sound_as("halo3odst_mcc", "arg"), odst));
    assert!(sound_audio_is_shared(&sound_as("halo3odst_mcc", "ui"), odst));
    let reach = Some(GameId::HaloReach);
    assert!(!sound_audio_is_shared(&sound_as("haloreach_mcc", "multiplayer_dialog"), reach));
    assert!(sound_audio_is_shared(&sound_as("haloreach_mcc", "equipment_effect"), reach));
}

#[test]
fn fmod_language_picker_lists_the_catalog_and_disables_missing_banks() {
    let root = std::env::temp_dir().join(format!(
        "baboon-fmod-language-picker-{}",
        std::process::id()
    ));
    let tags = root.join("tags");
    let banks = root.join("fmod/pc");
    std::fs::create_dir_all(&tags).unwrap();
    std::fs::create_dir_all(&banks).unwrap();
    std::fs::write(banks.join("english.fsb"), []).unwrap();
    std::fs::write(banks.join("french.fsb"), []).unwrap();

    let mut sinks = EditSinks::default();
    let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
    edit.game = Some(GameId::Halo3);
    edit.tags_root = Some(&tags);
    // The picker answers from egui's per-context memory, so it needs a context.
    let ctx = crate::app::loose_fixture::ctx();
    await_sound_languages(&ctx, edit.game, &tags);
    let choices = language_choices(&ctx, &edit, None);

    assert_eq!(choices.len(), FMOD_LANGUAGES.len());
    assert_eq!(choices.iter().filter(|choice| choice.available).count(), 2);
    assert!(choices.iter().all(|choice| choice.label != "default"));
    let japanese = choices
        .iter()
        .find(|choice| choice.label == "Japanese")
        .unwrap();
    assert!(!japanese.available);
    assert!(japanese
        .unavailable_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("japanese.fsb")));
    let _ = std::fs::remove_dir_all(root);
}

/// Campaign Evolved extraction end-to-end (skip-if-absent): find a sound
/// tag's Wwise media, write every one as the player's Extract All does, and
/// validate the WAVs that land on disk.
///
/// Run with:
///   BABOON_CE_PAKS=/path/to/Meteorite/Content/Paks cargo test ce_extract -- --ignored --nocapture
#[test]
#[ignore = "requires a Campaign Evolved install; set BABOON_CE_PAKS"]
fn ce_extract_writes_a_valid_wav() {
    use crate::core::source::ce_audio::resolve_sound_binding;

    let Some(loaded) = crate::core::test_kits::mount_ce_paks() else {
        return;
    };
    let sounds = CeSounds::of(&loaded.source).expect("a Campaign Evolved source");
    let path = r"sound\scripted\vo_scr_m02halo\m02_00040_cortana";
    let binding =
        resolve_sound_binding(&sounds, "/Game/Tags/sound/scripted/vo_scr_m02halo/m02_00040_cortana-sound");
    assert!(!binding.is_empty(), "no media resolved");
    let shown = binding.language_to_show(None);
    let rows = binding.media_for_language(&shown).len();
    assert!(rows > 0);

    let dir = crate::core::test_kits::guarded_temp_dir("ce-extract");
    let items: Vec<ExtractItem> = (0..rows)
        .map(|row| ExtractItem {
            out_path: dir.join(format!("{row}.wav")),
            source: ExtractSource::Clip(ClipSource::CampaignEvolved {
                sounds: sounds.clone(),
                tag: sound_named(path),
                language: Some(std::sync::Arc::from(shown.as_str())),
                row,
            }),
        })
        .collect();
    let status = extracted(items);
    for row in 0..rows {
        let (_, rate, samples) = read_wav(&dir.join(format!("{row}.wav")));
        assert!(is_audible(&samples), "row {row} decoded to silence: {status:?}");
        println!("row {row}: {} samples at {rate} Hz", samples.len());
    }
}

/// End-to-end validation of the sound-player glue against real H3 files
/// (skip-if-absent): extract permutation names exactly as `draw_sound_player`
/// does, then resolve each against the FMOD banks and decode.
#[test]
#[ignore]
fn sound_player_permutations_resolve_and_decode() {
    use blam_tags::audio::SoundBanks;
    // Overridable so the same check runs against any game's tags + banks.
    let root = crate::core::test_kits::env_or_kit_tags("SND_TAGS_ROOT", "halo3_mcc");
    let rel = std::env::var("SND_TAG")
        .unwrap_or_else(|_| "sound/visual_fx/ambient_vehicle_destroyed_large.sound".to_owned());
    let tags_root = std::path::Path::new(&root);
    let tag_path = tags_root.join(&rel);
    if !tag_path.exists() {
        eprintln!("skip: no H3 tags at {}", tag_path.display());
        return;
    }
    let tag = blam_tags::TagFile::read(&tag_path).expect("read sound tag");
    let root = tag.root();
    let pitch_ranges = root.block_containing("pitch range").expect("pitch ranges block");
    let mut names = Vec::new();
    for pr_index in 0..pitch_ranges.len() {
        let pitch_range = pitch_ranges.element(pr_index).unwrap();
        let permutations =
            pitch_range.block_containing("permutation").expect("permutations block");
        for perm_index in 0..permutations.len() {
            let perm = permutations.element(perm_index).unwrap();
            if let Some(name) = perm.field_ci("name").map(|f| f.name())
                .and_then(|full| perm.read_string_id(full))
                .filter(|n| !n.is_empty())
            {
                names.push(name);
            }
        }
    }
    assert!(!names.is_empty(), "extracted no permutation names");

    let banks = SoundBanks::open_pc(tags_root).expect("open FMOD banks");
    let mut resolved = 0usize;
    for name in &names {
        if let Some((bank_index, sub_index)) = banks.resolve(name) {
            let pcm = banks.decode(bank_index, sub_index).unwrap();
            assert!(pcm.frame_count() > 0, "'{name}' decoded to nothing");
            resolved += 1;
        }
    }
    eprintln!(
        "permutations: {} extracted, {} resolved+decoded",
        names.len(),
        resolved
    );
    assert!(resolved > 0, "no permutation names resolved in the bank");
}

/// End-to-end validation of the Halo 4 Wwise glue (skip-if-absent): read a
/// real `.sound` tag, take its events as its page does, and write what each
/// one plays from the game's `.pck` packages.
#[test]
#[ignore]
fn h4_event_resolves_and_decodes() {
    let tags_root = crate::core::test_kits::env_or_kit_tags("H4_TAGS_ROOT", "halo4_mcc");
    let rel = std::env::var("H4_SND_TAG")
        .unwrap_or_else(|_| "sound/ui/m30_a_60_sfx.sound".to_owned());
    let tag_path = tags_root.join(&rel);
    if !tag_path.exists() {
        eprintln!("skip: no H4 tags at {}", tag_path.display());
        return;
    }
    let tag = blam_tags::TagFile::read(&tag_path).expect("read H4 sound tag");
    let events = wwise_auditions(&tag, Some(GameId::Halo4));
    assert!(!events.is_empty(), "no event names on the H4 sound tag");

    let dir = crate::core::test_kits::guarded_temp_dir("h4-event");
    let place = ClipPlace { kit: None, tags_root: Some(&tags_root), language: None };
    let items: Vec<ExtractItem> =
        events.iter().filter_map(|event| event.extract_item(dir.path(), place)).collect();
    assert_eq!(items.len(), events.len(), "an event has nothing to play");
    let files: Vec<PathBuf> = items.iter().map(|item| item.out_path.clone()).collect();
    let status = extracted(items);
    for file in files {
        assert!(file.exists(), "{status:?}");
        let (channels, rate, samples) = read_wav(&file);
        assert!(!samples.is_empty(), "{} decoded to nothing", file.display());
        eprintln!("  {} -> {channels}ch {rate}Hz {} samples", file.display(), samples.len());
    }
}

/// Coverage audit (skip-if-absent): walk *every* `.sound` tag under a game's
/// tags tree, compute each permutation's `fmod bank subsound id hash` exactly
/// as the sound player does, and check it resolves in the FMOD banks. Reports
/// ID coverage and, for misses, whether a legacy name lookup would have
/// found *anything*. A same-name match can be another level's recording.
/// `bank_routing` checks the actual requests against the class-selected banks.
#[test]
#[ignore]
fn fmod_id_resolves_every_permutation() {
    use blam_tags::audio::{SoundBanks, fmod_bank_subsound_id_hash, fmod_pitch_range_folder};

    let root = crate::core::test_kits::env_or_kit_tags("SND_TAGS_ROOT", "haloreach_mcc");
    let tags_root = std::path::Path::new(&root);
    if !tags_root.exists() {
        eprintln!("skip: no tags at {}", tags_root.display());
        return;
    }
    let language = std::env::var("SND_LANGUAGE").ok();
    let banks = SoundBanks::open_pc_language(tags_root, language.as_deref())
        .expect("open FMOD banks");

    // Recursively collect every .sound tag.
    let mut sound_tags = Vec::new();
    let mut stack = vec![tags_root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e == "sound") {
                sound_tags.push(p);
            }
        }
    }
    eprintln!(
        "scanning {} .sound tags under {} for {:?}",
        sound_tags.len(), root.display(), language
    );

    let (mut perms, mut by_id, mut by_name, mut id_miss_name_hit, mut absent, mut no_pr) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut hash_gaps: Vec<String> = Vec::new();

    for tag_path in &sound_tags {
        let Ok(tag) = blam_tags::TagFile::read(tag_path) else {
            continue;
        };
        let tag_root = tag.root();
        let Some(pitch_ranges) = tag_root.block_containing("pitch range") else {
            no_pr += 1;
            continue;
        };
        // Tag rel path (backslash, no extension) — the hash input's tag part.
        let rel = crate::core::tag_path::relative_tag_path(
            &tag_path.strip_prefix(tags_root).unwrap_or(tag_path).with_extension(""),
        );
        let multi_pr = pitch_ranges.len() > 1;
        for pr_index in 0..pitch_ranges.len() {
            let Some(pr) = pitch_ranges.element(pr_index) else {
                continue;
            };
            let pr_name = pr.field_ci("name").map(|f| f.name())
                .and_then(|full| pr.read_string_id(full))
                .unwrap_or_default();
            let folder = fmod_pitch_range_folder(&pr_name, multi_pr);
            let Some(permutations) = pr.block_containing("permutation") else {
                continue;
            };
            for perm_index in 0..permutations.len() {
                let Some(perm) = permutations.element(perm_index) else {
                    continue;
                };
                let Some(name) = perm.field_ci("name").map(|f| f.name())
                    .and_then(|full| perm.read_string_id(full))
                    .filter(|n| !n.is_empty())
                else {
                    continue;
                };
                perms += 1;
                let id = fmod_bank_subsound_id_hash(&rel, folder, &name);
                let id_hit = banks.resolve_by_id(id).is_some();
                let name_hit = banks.resolve(&name).is_some();
                if id_hit {
                    by_id += 1;
                }
                if name_hit {
                    by_name += 1;
                }
                if !id_hit {
                    if name_hit {
                        id_miss_name_hit += 1;
                        if hash_gaps.len() < 30 {
                            hash_gaps
                                .push(format!("{rel}\\{}#{perm_index} :: {name}", pr_name));
                        }
                    } else {
                        absent += 1;
                    }
                }
            }
        }
    }

    eprintln!("permutations: {perms}");
    eprintln!(
        "  resolved by id  : {by_id} ({:.2}%)",
        100.0 * by_id as f64 / perms.max(1) as f64
    );
    eprintln!("  resolved by name: {by_name} (legacy, ambiguous)");
    eprintln!("  id-miss, name-hit (unverified substitute): {id_miss_name_hit}");
    eprintln!("  id-miss, name-miss (subsound absent from bank): {absent}");
    eprintln!("  tags without a pitch-range block (Wwise/classic): {no_pr}");
    if !hash_gaps.is_empty() {
        eprintln!("  sample rejected name matches:");
        for g in &hash_gaps {
            eprintln!("    {g}");
        }
    }
}

/// Classic Halo CE inline audio (skip-if-absent): the first row of a classic
/// `.sound` tag plays the Ogg Vorbis stream its permutation holds.
#[test]
#[ignore]
fn ce_inline_permutation_extracts_and_decodes() {
    let Some(kit) = test_kits::kit(GameId::HaloCe) else {
        return;
    };
    let sound = sound_named(r"sound\sinomatixx_music\b40_extraction_music");
    let tag = kit.tags().raw(&sound).expect("read CE sound tag");
    let rows = sound_permutation_rows(&tag.tag, None);
    let recordings = recordings_in(&kit, &sound, None);
    let clip = row_clip(&rows[0], from_tag(&recordings)).unwrap();
    let (samples, codec, ..) = tag_samples(&clip);
    assert_eq!(codec, InlineCodec::OggVorbis);
    let bytes = samples.read().unwrap().bytes;
    assert!(bytes.starts_with(b"OggS"), "CE samples should be an Ogg stream");
    let decoded = decoded(&clip).expect("decode CE ogg");
    eprintln!(
        "CE inline: {} bytes -> {} frames {}ch {}Hz",
        bytes.len(),
        decoded.frames,
        decoded.channels,
        decoded.sample_rate
    );
    assert!(decoded.frames > 0);
}

/// Classic Halo CE Xbox-ADPCM weapon sound (skip-if-absent). CE `.sound`
/// tags aren't always Ogg: weapon and effect sounds are frequently
/// `format = xbox adpcm`, which has no `OggS` header, and reading them as Ogg
/// failed with `ogg header: NoCapturePatternFound`. The codec must come from
/// the tag's `format` field.
#[test]
#[ignore]
fn ce_inline_xbox_adpcm_extracts_and_decodes() {
    let Some(kit) = test_kits::kit(GameId::HaloCe) else {
        return;
    };
    let sound = sound_named(r"sound\sfx\weapons\sniper rifle\fire");
    let tag = kit.tags().raw(&sound).expect("read CE sound tag");

    // The tag reports Xbox-ADPCM, mono, 22050 Hz, and so does the page's row.
    let rows = sound_permutation_rows(&tag.tag, None);
    assert!(matches!(
        rows.first().map(|r| &r.kind),
        Some(RowKind::InlinePermutation {
            codec: Some(InlineCodec::XboxAdpcm),
            channels: 1,
            sample_rate: 22_050,
            ..
        })
    ));

    // What the row plays is read the same way, and carries no Ogg stream.
    let recordings = recordings_in(&kit, &sound, None);
    let clip = row_clip(&rows[0], from_tag(&recordings)).unwrap();
    let (samples, codec, channels, sample_rate) = tag_samples(&clip);
    assert_eq!((codec, channels, sample_rate), (InlineCodec::XboxAdpcm, 1, 22_050));
    let bytes = samples.read().unwrap().bytes;
    assert!(!bytes.starts_with(b"OggS"), "adpcm stream, not Ogg");
    let decoded = decoded(&clip).expect("decode CE xbox adpcm");
    eprintln!("CE xbox-adpcm: {} bytes -> {} frames", bytes.len(), decoded.frames);
    assert!(decoded.frames > 0);
}

/// End-to-end extraction (skip-if-absent): read a real CE `.sound`, build the
/// same rows the player builds, and write both WAV (decoded) and raw `.ogg`
/// (passthrough), validating each output.
#[test]
#[ignore]
fn ce_extract_writes_wav_and_raw_ogg() {
    let Some(kit) = test_kits::kit(GameId::HaloCe) else {
        return;
    };
    let sound = sound_named(r"sound\sinomatixx_music\b40_extraction_music");
    let tag = kit.tags().raw(&sound).expect("read CE sound tag");
    let rows = sound_permutation_rows(&tag.tag, None);
    assert!(!rows.is_empty(), "CE tag should have permutations");
    let recordings = recordings_in(&kit, &sound, None);
    let source = from_tag(&recordings);
    let dir = crate::core::test_kits::guarded_temp_dir("ce-extract");
    let name = sanitize_component(&rows[0].name);

    // Decoded WAV.
    let status = extracted(build_extract_items(&rows, source, dir.path(), false));
    let (_, _, samples) = read_wav(&dir.join(format!("{name}.wav")));
    assert!(!samples.is_empty(), "wav should carry samples: {status:?}");

    // Raw .ogg passthrough should be byte-identical to the inline samples.
    let status = extracted(build_extract_items(&rows, source, dir.path(), true));
    let ogg = std::fs::read(dir.join(format!("{name}.ogg")))
        .unwrap_or_else(|error| panic!("no ogg written: {error}, {status:?}"));
    assert!(ogg.starts_with(b"OggS"), "raw passthrough should be an Ogg");
    let clip = row_clip(&rows[0], source).unwrap();
    let inline = tag_samples(&clip).0.read().unwrap().bytes;
    assert_eq!(ogg, inline, "raw passthrough must be verbatim tag bytes");
}

/// Whole-tag H3/Reach bank extraction end-to-end (skip-if-absent): resolve,
/// decode and write every permutation. `SND_TAGS_ROOT`/`SND_TAG` override for
/// Reach/ODST.
#[test]
#[ignore]
fn bank_extract_writes_wav() {
    let tags_root = crate::core::test_kits::env_or_kit_tags("SND_TAGS_ROOT", "halo3_mcc");
    let rel = std::env::var("SND_TAG")
        .unwrap_or_else(|_| "sound/visual_fx/ambient_vehicle_destroyed_large.sound".to_owned());
    let tag_path = tags_root.join(&rel);
    if !tag_path.exists() {
        eprintln!("skip: no bank tags at {}", tag_path.display());
        return;
    }
    let tag = blam_tags::TagFile::read(&tag_path).expect("read sound tag");
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo3));
    assert!(!rows.is_empty());
    let sound_rel = sound_tag_rel(&tag_path, &tags_root).unwrap();
    let dir = crate::core::test_kits::guarded_temp_dir("bank-extract");
    let source = from_banks(&rows, &tags_root, &sound_rel, None);
    let status = extracted(build_extract_items(&rows, source, dir.path(), false));
    let written = walkdir(dir.path());
    assert!(!written.is_empty(), "wrote no bank WAVs: {status:?}");
    for file in written {
        read_wav(&file);
    }
}

/// Per-language bank plumbing (skip-if-absent): the FMOD languages are
/// discovered from the `.fsb` names, and opening a specific language + the
/// shared sfx bank still resolves an SFX permutation (language bank first,
/// sfx fallback). Proves `open_pc_language` doesn't break default resolution.
#[test]
#[ignore]
fn fmod_language_selection_resolves() {
    use blam_tags::audio::SoundBanks;
    let tags_root = std::path::Path::new(crate::core::test_kits::tag_path("halo3_mcc", ""));
    if !tags_root.join("../fmod/pc/sfx.fsb").exists() {
        eprintln!("skip: no H3 fmod banks");
        return;
    }
    let langs = SoundBanks::available_languages(tags_root);

    eprintln!("H3 languages: {langs:?}");
    assert!(
        langs.iter().any(|l| l == "french"),
        "expected localized .fsb languages, got {langs:?}"
    );
    assert!(!langs.iter().any(|l| l == "sfx"), "sfx must be excluded");
    // Open a specific language + sfx; an SFX permutation still resolves.
    let banks =
        SoundBanks::open_pc_language(tags_root, Some("french")).expect("open french+sfx");
    let tag = blam_tags::TagFile::read(
        tags_root.join("sound/visual_fx/ambient_vehicle_destroyed_large.sound"),
    )
    .expect("read sfx sound tag");
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo3));
    let resolved = rows
        .iter()
        .filter(|r| banks.resolve(&r.name).is_some())
        .count();
    assert!(resolved > 0, "no permutations resolved in french+sfx banks");
}

/// The row classification, the ID and the clip of the sound-player button,
/// against the subsound the banks have under that ID.
#[test]
#[ignore = "read-only Halo 3 FMOD kit; set BLAM_TEST_H3EK"]
fn h3_sound_player_clip_is_the_subsound_of_its_id() {
    let tags_root = crate::core::test_kits::h3ek_tags();
    let path = tags_root.join("sound/visual_fx/ambient_vehicle_destroyed_large.sound");
    if !path.exists() {
        crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &path);
        return;
    }
    let tag = TagFile::read(&path).expect("read H3 sound tag");
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo3));
    assert!(!rows.is_empty(), "sound tag has no permutations");
    assert!(
        rows.iter().all(|row| matches!(row.kind, RowKind::Bank(Some(BankRole::Shared)))),
        "H3 permutations must be bank-backed"
    );
    let rel = sound_tag_rel(&path, &tags_root).expect("tag-relative path");
    let start = row_start(&rows[0], from_banks(&rows, &tags_root, &rel, None)).expect("a bank row plays");
    let MediaSource::Fmod { subsound_id, .. } = &planned(&start.source).media.source else {
        panic!("H3 row is not in the banks");
    };
    let banks = blam_tags::audio::SoundBanks::open_pc(&tags_root).expect("open H3 banks");
    let (bank_index, sub_index) = banks.resolve_by_id_in(
        subsound_id.expect("a path-backed sound must have an ID"),
        Some(BankRole::Shared),
    ).expect("resolve the exact H3 SFX subsound");
    let pcm = banks.decode(bank_index, sub_index).expect("decode H3 player row");
    assert!(is_audible(&pcm.samples), "resolved H3 player row decoded to silence");
    let clip = decoded(&start.source).expect("the player's clip decodes");
    assert_eq!(clip.frames, pcm.frame_count() as u64);
    assert_eq!(clip.samples.len(), pcm.samples.len());
    let chunk_samples = 128 * 1024 / size_of::<i16>();
    for (index, expected) in pcm.samples.chunks(chunk_samples).enumerate() {
        let start = index * chunk_samples;
        let actual = clip.samples.read(start..start + expected.len());
        assert!(actual.as_ref() == expected, "different PCM reached the player at sample {start}");
    }
}

#[test]
#[ignore]
fn h3_extraction_writes_non_silent_pcm() {
    let tags_root = crate::core::test_kits::h3ek_tags();
    let path = tags_root.join("sound/dialog/combat/brute1/23_idle/peeing.sound");
    if !path.exists() {
        eprintln!("skip: set BLAM_TEST_H3EK");
        return;
    }
    let tag = TagFile::read(&path).expect("read H3 sound tag");
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo3));
    assert!(!rows.is_empty(), "the sound has no permutations, so this tests nothing");
    let sound_rel = sound_tag_rel(&path, &tags_root).unwrap();
    let out = crate::core::test_kits::guarded_temp_dir("h3-extract");
    let source = from_banks(&rows, &tags_root, &sound_rel, None);
    let items = build_extract_items(&rows, source, out.path(), false);
    let total = items.len();
    let status = extracted(items);
    // Every item written: an extraction that wrote nothing passed the
    // loop below without looking at a sample.
    assert_eq!(walkdir(out.path()).len(), total, "{status:?}");
    for wav in walkdir(out.path()) {
        let (_, _, samples) = read_wav(&wav);
        assert!(samples.iter().any(|sample| *sample != 0), "silent WAV: {} ({status:?})", wav.display());
    }
}

#[test]
#[ignore]
fn h3_all_language_extraction_reads_the_explicit_english_bank() {
    let Some(kit) = test_kits::kit(GameId::Halo3) else {
        return;
    };
    let tags_root = crate::core::test_kits::h3ek_tags();
    let layout = KitLayout::from_tags_folder(&tags_root).expect("kit layout");
    // The bank language of an item, and whether that is the language's own bank.
    let bank_of = |item: &ExtractItem| {
        let ExtractSource::Clip(clip) = &item.source else {
            panic!("FMOD audio is decoded");
        };
        let sound = planned(clip);
        let MediaSource::Fmod { language, .. } = &sound.media.source else {
            panic!("not in the banks: {:?}", sound.media.source);
        };
        (language.as_deref().map(str::to_owned), sound.localized)
    };
    let line = sound_named(r"sound\dialog\combat\brute1\23_idle\peeing");
    let mut items = browser_sound_extract_items(&kit, &line, &layout, None, true).unwrap();
    let mut item_languages: Vec<String> = items
        .iter()
        .map(|item| {
            let (language, localized) = bank_of(item);
            assert_eq!(localized, Some(true));
            language.expect("a line is asked for in a language")
        })
        .collect();
    assert_eq!(item_languages[0], "english", "the default language is first");
    item_languages.sort();
    item_languages.dedup();
    assert_eq!(
        item_languages,
        blam_tags::audio::SoundBanks::available_languages(&tags_root),
        "all-languages extraction must follow installed .fsb files"
    );

    let effect = sound_named(r"sound\visual_fx\ambient_vehicle_destroyed_large");
    let sfx_items = browser_sound_extract_items(&kit, &effect, &layout, Some("french"), true).unwrap();
    assert!(!sfx_items.is_empty());
    assert!(sfx_items.iter().all(|item| bank_of(item) == (None, Some(false))));
    assert!(sfx_items.iter().all(|item| item.out_path.starts_with(&layout.data)));

    let out = crate::core::test_kits::guarded_temp_dir("h3-all-languages");
    for (index, item) in items.iter_mut().enumerate() {
        item.out_path = out.join(format!("{index}.wav"));
    }
    let total = items.len();
    let status = extracted(items);
    assert_eq!(walkdir(out.path()).len(), total, "{status:?}");
    assert!(status.text().starts_with(&format!("extracted {total}/{total}")), "{status:?}");
}

/// Recursively collect files under `dir` (small test helper).
fn walkdir(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walkdir(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn sound_classes_summary_reads_modern_and_classic_layouts() {
    // Modern (Reach): scalar distances nested under "distance parameters".
    let mut tag = new_tag_for("haloreach_mcc", "sound_classes");
    add_block_element(&mut tag, "sound classes").unwrap();
    let classes = tag
        .root()
        .field("sound classes")
        .and_then(|field| field.as_block())
        .unwrap();
    let element = classes.element(0).unwrap();
    assert!(
        element.descend("distance parameters").is_some(),
        "Reach nests distances under `distance parameters`"
    );
    assert_ne!(
        sound_class_distance_row(&element).near,
        "—",
        "Reach `minimum distance` field name should resolve"
    );

    // Classic (H3): `distance bounds` real_bounds directly on the entry.
    let mut tag = new_tag_for("halo3_mcc", "sound_classes");
    add_block_element(&mut tag, "sound classes").unwrap();
    let classes = tag
        .root()
        .field("sound classes")
        .and_then(|field| field.as_block())
        .unwrap();
    let element = classes.element(0).unwrap();
    assert!(
        element.descend("distance parameters").is_none(),
        "H3 has no `distance parameters` struct"
    );

    assert!(
        element.field("distance bounds").is_some(),
        "H3 keeps `distance bounds` directly on the entry"
    );
    assert_ne!(sound_class_distance_row(&element).near, "—");
}

#[test]
fn material_effects_summary_walks_effects_and_materials_cross_game() {
    // CE: effect → `materials` block with `effect` + `sound` tag references.
    let mut tag = new_tag_for("haloce_mcc", "material_effects");
    add_block_element(&mut tag, "effects").unwrap();
    add_block_element(&mut tag, "effects[0]/materials").unwrap();
    let materials = tag
        .root()
        .field_path("effects[0]/materials")
        .and_then(|field| field.as_block())
        .unwrap();
    let material = materials.element(0).unwrap();
    assert!(material.field_ci("effect").is_some());
    assert!(material.field_ci("sound").is_some());

    // Modern (H3): effect → `sounds` block; materials use a `tag (effect or
    // sound)` reference and a `material name` string_id.
    let mut tag = new_tag_for("halo3_mcc", "material_effects");
    add_block_element(&mut tag, "effects").unwrap();
    let effects = tag
        .root()
        .field("effects")
        .and_then(|field| field.as_block())
        .unwrap();
    let effect = effects.element(0).unwrap();
    let labels: Vec<String> = block_fields(&effect)
        .into_iter()
        .map(|(label, _)| label.to_ascii_lowercase())
        .collect();
    assert!(
        labels.iter().any(|label| label.contains("sound")),
        "modern effect has a `sounds` material sub-block"
    );
    assert!(
        labels.iter().any(|label| label.contains("old")),
        "modern effect still declares the deprecated `old materials` block"
    );
    add_block_element(&mut tag, "effects[0]/sounds").unwrap();
    let sounds = tag
        .root()
        .field_path("effects[0]/sounds")
        .and_then(|field| field.as_block())
        .unwrap();
    let material = sounds.element(0).unwrap();
    assert!(
        material
            .field_names()
            .any(|name| name.contains("tag (effect or sound)")),
        "modern material carries a `tag (effect or sound)` reference"
    );
    assert!(
        material.field_containing("material name").is_some(),
        "modern material carries a `material name` field"
    );
}

#[test]
fn dialogue_summary_detects_direct_vs_nested_and_classic() {
    // Classic CE: no vocalizations block (flat per-context fields).
    let tag = new_tag_for("haloce_mcc", "dialogue");
    assert!(
        tag.root().block_containing("vocali").is_none(),
        "CE has no vocalizations block"
    );

    // H3/ODST: `sound` reference directly on the vocalization.
    let mut tag = new_tag_for("halo3_mcc", "dialogue");
    add_block_element(&mut tag, "vocalizations").unwrap();
    let vocals = tag
        .root()
        .field("vocalizations")
        .and_then(|field| field.as_block())
        .unwrap();
    let vocal = vocals.element(0).unwrap();
    assert!(
        vocal.field_ci("sound").is_some(),
        "H3 keeps `sound` directly on the vocalization"
    );
    assert!(
        vocal.block_containing("stimul").is_none(),
        "H3 has no stimuli sub-block"
    );

    // Reach/H4/H2A: `sound` nested under a per-vocalization `stimuli` block.
    let mut tag = new_tag_for("haloreach_mcc", "dialogue");
    add_block_element(&mut tag, "vocalizations").unwrap();
    let vocals = tag
        .root()
        .field("vocalizations")
        .and_then(|field| field.as_block())
        .unwrap();
    let vocal = vocals.element(0).unwrap();
    assert!(
        vocal.block_containing("stimul").is_some(),
        "Reach nests sounds under a `stimuli` block"
    );
    assert!(
        vocal.field_ci("sound").is_none(),
        "Reach vocalization has no direct `sound` field"
    );
}
