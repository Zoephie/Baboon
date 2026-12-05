use super::*;

#[test]
fn only_a_block_named_old_is_skipped_as_deprecated() {
    assert!(is_deprecated_old_block("old materials (DO NOT USE)"));
    assert!(is_deprecated_old_block("Old Materials"));
    assert!(!is_deprecated_old_block("threshold materials"));
    assert!(!is_deprecated_old_block("sounds"));
}

#[test]
fn a_typed_percentage_must_be_a_finite_non_negative_number() {
    assert_eq!(parse_percent("150%"), Some(1.5));
    assert_eq!(parse_percent(" 50 "), Some(0.5));
    assert_eq!(parse_percent("nan"), None);
    assert_eq!(parse_percent("-20"), None);
    assert_eq!(parse_percent("inf"), None);
}

/// A loose tag's status line names the tag, not its whole key.
#[test]
fn an_extract_status_names_the_tag_rather_than_its_key() {
    assert_eq!(tag_key_name("file:/kit/tags/sound/loop/x.sound_looping"), "x");
    assert_eq!(tag_key_name(r"cache:sound\loop\x"), "x");
}

#[test]
fn a_field_is_found_by_its_clean_name_whatever_the_markup_and_letter_case() {
    assert!(clean_name_contains("Pitch Ranges:range#the pitch bands", "pitch range"));
    assert!(clean_name_contains("PERMUTATIONS*", "permutations"));
    // Markup after the name is not part of it.
    assert!(!clean_name_contains("gain:dB#permutation volume", "permutation"));
    assert!(!clean_name_contains("flags", "pitch"));
}

/// English spelled as `None` by one game and `"english"` by another, or
/// in another letter case, is the same language: no pane re-commits it.
#[test]
fn english_spelled_two_ways_is_not_recommitted_as_a_fallback() {
    assert!(!fallback_language_differs(None, Some("english")));
    assert!(!fallback_language_differs(Some("english"), None));
    assert!(!fallback_language_differs(Some("English"), Some("english")));
    assert!(fallback_language_differs(Some("french"), None));
    assert!(fallback_language_differs(None, Some("german")));
}

/// The installed-language list is a per-second question, not a per-frame one,
/// and both callers read the same cached answer (WP07c-02).
#[test]
fn the_installed_language_scan_is_reasked_on_a_clock_rather_than_a_frame() {
    /// One headless frame at `time`, returning what `ask` answered inside it.
    /// The cache lives in the context's memory, so the test drives several
    /// frames through one context and lets `time` move between them.
    fn frame_at(
        ctx: &egui::Context,
        time: f64,
        ask: impl Fn(&egui::Ui) -> Vec<String> + Send + Sync + 'static,
    ) -> Vec<String> {
        let cell = std::sync::Arc::new(std::sync::Mutex::new(None));
        let out = cell.clone();
        crate::app::run_ui_test(
            ctx,
            crate::app::loose_fixture::screen(Vec::new(), time),
            move |ui| *out.lock().unwrap() = Some(ask(ui)),
        );
        cell.lock().unwrap().take().expect("the frame ran")
    }

    let base = crate::core::test_kits::unique_temp_dir("sound-language-scan");
    let kit = base.join("H3EK");
    let root = kit.join("tags");
    std::fs::create_dir_all(root.join("sound")).unwrap();
    let bank_dir = kit.join("fmod").join("pc");
    std::fs::create_dir_all(&bank_dir).unwrap();

    let ctx = crate::app::loose_fixture::ctx();
    let scan = |time: f64| {
        let root = root.clone();
        frame_at(&ctx, time, move |ui| {
            installed_sound_languages(ui.ctx(), Some(GameId::Halo3), &root)
        })
    };

    assert!(scan(0.0).is_empty(), "no banks, nothing installed");
    std::fs::write(bank_dir.join("english.fsb"), []).unwrap();

    // A frame inside the recheck window does not go back to the disk, so the
    // bank that appeared is not seen yet. Re-reading the directory on every
    // frame is exactly what this change is about: two players, several panes,
    // sixty times a second, on a tree that is often a network drive.
    let second = scan(0.25);
    assert!(
        second.is_empty(),
        "the second frame rescanned the bank directory: {second:?}"
    );
    // Past the window the question is asked again, and answers.
    assert_eq!(scan(2.0), vec!["english".to_owned()]);
    let _ = std::fs::remove_dir_all(&base);
}

use blam_tags::TagFieldData;
use crate::app::audio::{InlineCodec, SoundAction, SoundOwner, SoundRequest, SoundRequests};
use std::collections::VecDeque;

// Editor unit and fixture tests.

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
/// all. Both rules already governed the main player and the browser; the two
/// referenced-sound paths were reading the picker's string directly.
#[test]
fn a_referenced_sound_extracts_where_its_own_language_rules_put_it() {
    let mut halo3 = TagFile::new(
        crate::core::test_kits::definitions().join("halo3_mcc/sound.json"),
    )
    .unwrap();
    let effect = TagFile::new(
        crate::core::test_kits::definitions().join("halo3_mcc/sound.json"),
    )
    .unwrap();
    set_field(&mut halo3, "class", "mission_dialog");
    let english = Some("english");
    let (bank, folder) = referenced_sound_languages(
        &halo3,
        Some(GameId::Halo3),
        english,
    );
    assert_eq!(bank, english, "a dialogue sound is localized: read English's bank");
    assert_eq!(
        folder, None,
        "and English is the default language, so its files go under `data\\`, not \
         `data_english\\`"
    );

    // The same rules decide a real path, end to end -- and the second half is
    // what passing the picker's string used to produce.
    let layout = KitLayout::from_tags_folder(std::path::Path::new("/h3ek/tags")).unwrap();
    let abs = std::path::Path::new("/h3ek/tags/sound/dialog/scn_ambush.sound");
    assert_eq!(
        reimport_base_dir_lang(&layout, abs, folder),
        Some(std::path::PathBuf::from("/h3ek/data/sound/dialog/scn_ambush")),
        "an H3 dialogue extract with the default language lands in `data\\`"
    );
    assert_eq!(
        reimport_base_dir_lang(&layout, abs, english),
        Some(std::path::PathBuf::from("/h3ek/data_english/sound/dialog/scn_ambush")),
        "the folder the referenced paths were writing"
    );

    // A language that is not the default keeps its folder.
    assert_eq!(
        referenced_sound_languages(
            &halo3,
            Some(GameId::Halo3),
            Some("japanese"),
        ),
        (Some("japanese"), Some("japanese")),
    );

    // And a sound of a class that is not multilingual (a new tag's first,
    // `projectile_impact`) is all in `sfx.fsb`: no bank language to ask
    // for, and so nothing to name a folder after either.
    assert_eq!(
        referenced_sound_languages(
            &effect,
            Some(GameId::Halo3),
            Some("japanese"),
        ),
        (None, None),
        "the main player forces the language away for shared-bank audio, and the \
         referenced paths did not"
    );

    // A Halo 2 sound plays the chosen language only when it has it, else
    // English -- and its files follow what plays. The shared picker can hold
    // another game's language; a Halo 2 sound without it used to play English
    // and extract into that language's folder.
    let rel = "sound/dialog/combat/elite_dogmatic/01_alert/seefoe.sound";
    let path = crate::core::test_kits::h2ek_tags().join(rel);
    if !path.exists() {
        eprintln!("skip the Halo 2 half: set BLAM_TEST_H2EK to a Halo 2 kit's tags ({})", path.display());
        return;
    }
    let halo2 = crate::core::source::read_tag_at_path(
        &path,
        Some(GameId::Halo2),
        Some(crate::core::test_kits::definitions()),
        u32::from_be_bytes(*b"snd!"),
    )
    .expect("the Halo 2 sound");
    let h2 = h2_sound_for_game(&halo2, Some(GameId::Halo2)).expect("a Halo 2 sound reads as one");
    assert!(!h2.has_language("polish"), "the sound has Polish, so this tests nothing");
    assert_eq!(
        referenced_sound_languages(&halo2, Some(GameId::Halo2), Some("polish")),
        (None, None),
        "a Halo 2 sound without Polish is extracted into Polish's folder"
    );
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
    // The picker answers from egui's per-context memory, so it needs a context;
    // outside a frame the cached scan is simply asked once.
    let ctx = crate::app::loose_fixture::ctx();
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

/// Campaign Evolved extraction end-to-end (skip-if-absent): resolve a
/// sound tag's Wwise media exactly as the player does, run it through
/// `AudioState::run_extract`, and validate the WAV that lands on disk.
///
/// Run with:
///   CE_PAKS=/path/to/Meteorite/Content/Paks cargo test ce_extract -- --ignored --nocapture
#[test]
#[ignore = "requires a Campaign Evolved install; set CE_PAKS"]
fn ce_extract_writes_a_valid_wav() {
    use crate::app::audio::AudioState;
    use crate::app::export::sound_extract::{ExtractItem, ExtractRequest, ExtractSource};
    use crate::core::source::ce_audio::{CeSoundMedia, resolve_sound_binding};
    use crate::core::source::{ContainerPackageIndex, MountedContainer, container_package_name};
    use blam_tags::iostore::{IoStoreArchive, usmap::Usmap};
    use std::path::PathBuf;
    use std::sync::Arc;

    let Ok(root) = std::env::var("CE_PAKS") else {
        eprintln!("skip: CE_PAKS not set");
        return;
    };
    let root = PathBuf::from(root);
    if !root.exists() {
        eprintln!("skip: no Campaign Evolved paks at {}", root.display());
        return;
    }

    let mut utocs: Vec<PathBuf> = std::fs::read_dir(&root)
        .expect("read paks dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("utoc"))
        })
        .filter(|p| {
            !p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("global.utoc"))
        })
        .collect();
    utocs.sort();

    let mut containers = Vec::new();
    let mut packages = ContainerPackageIndex::default();
    for utoc in utocs {
        let Ok(archive) = IoStoreArchive::open(&utoc) else {
            continue;
        };
        let idx = containers.len();
        for e in archive.entries() {
            if let Some(pkg) = container_package_name(&e.path) {
                packages.insert(pkg, idx, e.path.clone());
            }
        }
        containers.push(MountedContainer {
            utoc_path: utoc.clone(),
            chunk_label: utoc.file_stem().unwrap().to_string_lossy().into_owned(),
            // Nothing on this path layers shipped against modded — it mounts
            // everything to resolve one lookup.
            is_mod: false,
            archive: Arc::new(archive),
        });
    }

    let usmap = Usmap::meteorite().expect("bundled usmap");
    let binding = resolve_sound_binding(
        &containers,
        &packages,
        &usmap,
        "/Game/Tags/sound/scripted/vo_scr_m02halo/m02_00040_cortana-sound",
        None,
    );
    assert!(!binding.is_empty(), "no media resolved");

    let shown = binding.language_to_show(None);
    let media: Vec<CeSoundMedia> = binding
        .media_for_language(&shown)
        .into_iter()
        .cloned()
        .collect();
    assert!(!media.is_empty());

    let dir = std::env::temp_dir().join(format!("baboon_ce_extract_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let items: Vec<ExtractItem> = media
        .iter()
        .map(|m| ExtractItem {
            out_path: dir.join(format!("{}.wav", sanitize_component(&m.display_name()))),
            source: ExtractSource::CeMedia {
                paks_root: root.clone(),
                media: Box::new(m.clone()),
            },
        })
        .collect();
    let expected: Vec<PathBuf> = items.iter().map(|i| i.out_path.clone()).collect();

    let mut audio = AudioState::default();
    audio.run_extract(
        ExtractRequest {
            skipped: 0,
            items,
            tags_root: None,
            label: "ce extract test".to_owned(),
        },
        &egui::Context::default(),
    );
    audio.wait_for_audio_jobs();

    for path in &expected {
        let bytes = std::fs::read(path)
            .unwrap_or_else(|e| panic!("{} not written: {e}", path.display()));
        assert!(bytes.len() > 44, "{} is header-only", path.display());
        assert_eq!(&bytes[0..4], b"RIFF", "{} is not a RIFF", path.display());
        assert_eq!(&bytes[8..12], b"WAVE", "{} is not a WAVE", path.display());
        // Real audio, not a buffer of zeroes.
        let loud = bytes[44..]
            .as_chunks::<2>().0.iter()
            .any(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 64);
        assert!(loud, "{} decoded to silence", path.display());
        println!("wrote {} ({} bytes)", path.display(), bytes.len());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// End-to-end validation of the sound-player glue against real H3 files
/// (skip-if-absent): extract permutation names exactly as `draw_sound_player`
/// does, then resolve each against the FMOD banks and decode — the same path
/// `AudioState::process` takes on a Play click.
#[test]
#[ignore]
fn sound_player_permutations_resolve_and_decode() {
    use blam_tags::audio::{SoundBanks, decode_subsound};
    // Overridable so the same check runs against any game's tags + banks.
    let root = std::env::var("SND_TAGS_ROOT")
        .unwrap_or_else(|_| crate::core::test_kits::tag_path("halo3_mcc", "").to_owned());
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
    let pitch_ranges = find_block_field(&root, "pitch range").expect("pitch ranges block");
    let mut names = Vec::new();
    for pr_index in 0..pitch_ranges.len() {
        let pitch_range = pitch_ranges.element(pr_index).unwrap();
        let permutations =
            find_block_field(&pitch_range, "permutation").expect("permutations block");
        for perm_index in 0..permutations.len() {
            let perm = permutations.element(perm_index).unwrap();
            if let Some(name) = find_full_field_name(&perm, "name")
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
            let bank = banks.bank(bank_index);
            let sub = &bank.subsounds[sub_index];
            let data = bank.read_subsound_data(sub_index).unwrap();
            let pcm =
                decode_subsound(&data, sub.channels, sub.frequency, sub.setup_hash, sub.num_samples)
                    .unwrap();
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
/// real `.sound` tag, extract its event name exactly as `draw_sound_player`
/// does, then resolve+decode it against the game's `.pck` banks — the same
/// path `AudioState::process` takes on a PlayEvent click.
#[test]
#[ignore]
fn h4_event_resolves_and_decodes() {
    use blam_tags::audio::WwiseBanks;
    let root = std::env::var("H4_TAGS_ROOT")
        .unwrap_or_else(|_| crate::core::test_kits::tag_path("halo4_mcc", "").to_owned());
    let rel = std::env::var("H4_SND_TAG")
        .unwrap_or_else(|_| "sound/ui/m30_a_60_sfx.sound".to_owned());
    let tags_root = std::path::Path::new(&root);

    let tag_path = tags_root.join(&rel);
    if !tag_path.exists() {
        eprintln!("skip: no H4 tags at {}", tag_path.display());
        return;
    }
    let tag = blam_tags::TagFile::read(&tag_path).expect("read H4 sound tag");
    let events = h4_event_names(&tag);
    assert!(!events.is_empty(), "no event names on the H4 sound tag");
    eprintln!("events: {events:?}");

    let banks = WwiseBanks::open_pc(tags_root).expect("open Wwise banks");
    let mut resolved = 0usize;
    for (_label, name) in &events {
        let pcm = banks.resolve(name).expect("resolve event");
        assert!(pcm.frame_count() > 0, "'{name}' decoded to nothing");
        eprintln!(
            "  {name} -> {}ch {}Hz {} frames",
            pcm.channels,
            pcm.sample_rate,
            pcm.frame_count()
        );
        resolved += 1;
    }
    assert!(resolved > 0);
}

/// Coverage audit (skip-if-absent): walk *every* `.sound` tag under a game's
/// tags tree, compute each permutation's `fmod bank subsound id hash` exactly
/// as the sound player does, and check it resolves in the FMOD banks. Reports
/// id-coverage and, for id-misses, whether the legacy name lookup would have
/// found *anything* — so a miss is attributed to a genuinely absent subsound
/// vs. a hash/reconstruction gap. Run with:
///   SND_TAGS_ROOT=/path/to/haloreach_mcc/tags \
///     cargo test fmod_id_resolves_every_permutation -- --ignored --nocapture
#[test]
#[ignore]
fn fmod_id_resolves_every_permutation() {
    use blam_tags::audio::{SoundBanks, fmod_bank_subsound_id_hash, fmod_pitch_range_folder};

    let root = std::env::var("SND_TAGS_ROOT")
        .unwrap_or_else(|_| crate::core::test_kits::tag_path("haloreach_mcc", "").to_owned());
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
        sound_tags.len(), root, language
    );

    let (mut perms, mut by_id, mut by_name, mut id_miss_name_hit, mut absent, mut no_pr) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut hash_gaps: Vec<String> = Vec::new();

    for tag_path in &sound_tags {
        let Ok(tag) = blam_tags::TagFile::read(tag_path) else {
            continue;
        };
        let tag_root = tag.root();
        let Some(pitch_ranges) = find_block_field(&tag_root, "pitch range") else {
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
            let pr_name = find_full_field_name(&pr, "name")
                .and_then(|full| pr.read_string_id(full))
                .unwrap_or_default();
            let folder = fmod_pitch_range_folder(&pr_name, multi_pr);
            let Some(permutations) = find_block_field(&pr, "permutation") else {
                continue;
            };
            for perm_index in 0..permutations.len() {
                let Some(perm) = permutations.element(perm_index) else {
                    continue;
                };
                let Some(name) = find_full_field_name(&perm, "name")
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
    eprintln!("  id-miss, name-hit (potential hash gap): {id_miss_name_hit}");
    eprintln!("  id-miss, name-miss (subsound absent from bank): {absent}");
    eprintln!("  tags without a pitch-range block (Wwise/classic): {no_pr}");
    if !hash_gaps.is_empty() {
        eprintln!("  sample hash gaps:");
        for g in &hash_gaps {
            eprintln!("    {g}");
        }
    }
}

/// Classic Halo CE inline audio (skip-if-absent): read the classic `.sound`
/// tag, extract the permutation's inline `samples` exactly as the player
/// does, and decode the Ogg Vorbis — the path `AudioState` takes for a
/// `PlayInline` action.
#[test]
#[ignore]
fn ce_inline_permutation_extracts_and_decodes() {
    use blam_tags::audio::decode_ogg_vorbis;
    let defs = crate::core::test_kits::definitions();
    let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(
        "haloce_mcc",
        "sound/sinomatixx_music/b40_extraction_music.sound",
    ));
    if !tag_path.exists() || !defs.exists() {
        eprintln!("skip: no CE tag/defs");
        return;
    }
    let group = u32::from_be_bytes(*b"snd!");
    let tag = crate::core::source::read_tag_at_path(tag_path, Some(GameId::HaloCe), Some(defs), group)
        .expect("read CE sound tag");
    let bytes = inline_permutation_chain(&tag, 0, 0).expect("inline samples present").0;
    assert!(
        bytes.starts_with(b"OggS"),
        "CE samples should be an Ogg stream"
    );
    let pcm = decode_ogg_vorbis(&bytes).expect("decode CE ogg");
    eprintln!(
        "CE inline: {} bytes -> {} frames {}ch {}Hz",
        bytes.len(),
        pcm.frame_count(),
        pcm.channels,
        pcm.sample_rate
    );
    assert!(pcm.frame_count() > 0);
}

/// Classic Halo CE Xbox-ADPCM weapon sound (skip-if-absent). CE `.sound`
/// tags aren't always Ogg — weapon/effect sounds are frequently
/// `format = xbox adpcm`, which has no `OggS` header. Regression for the
/// `ogg header: NoCapturePatternFound` failure: the codec must come from the
/// tag's `format` field, and the row must decode via the ADPCM path.
#[test]
#[ignore]
fn ce_inline_xbox_adpcm_extracts_and_decodes() {
    use super::audio::InlineCodec;
    let defs = crate::core::test_kits::definitions();
    let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(
        "haloce_mcc",
        "sound/sfx/weapons/sniper rifle/fire.sound",
    ));
    if !tag_path.exists() || !defs.exists() {
        eprintln!("skip: no CE tag/defs");
        return;
    }
    let group = u32::from_be_bytes(*b"snd!");

    let tag = crate::core::source::read_tag_at_path(tag_path, Some(GameId::HaloCe), Some(defs), group)
        .expect("read CE sound tag");

    // The tag reports Xbox-ADPCM, mono, 22050 Hz — and carries no Ogg stream.
    let root = tag.root();
    let perm = find_block_field(&root, "pitch range")
        .and_then(|ranges| ranges.element(0))
        .and_then(|range| find_block_field(&range, "permutation"))
        .and_then(|perms| perms.element(0))
        .expect("first permutation");
    let (codec, channels, sample_rate) = permutation_inline_params(&root, &perm);
    assert!(
        matches!(codec, InlineCodec::XboxAdpcm),
        "sniper fire.sound is xbox adpcm, got {codec:?}"
    );
    assert_eq!((channels, sample_rate), (1, 22_050));

    // The player's row must inherit that codec (not assume Ogg).
    let rows = sound_permutation_rows(&tag, None);
    assert!(matches!(
        rows.first().map(|r| &r.kind),
        Some(RowKind::InlinePermutation {
            codec: InlineCodec::XboxAdpcm,
            ..
        })
    ));

    let bytes = inline_permutation_chain(&tag, 0, 0).expect("inline samples present").0;
    assert!(!bytes.starts_with(b"OggS"), "adpcm stream, not Ogg");
    let pcm = super::audio::decode_inline(codec, &bytes, channels, sample_rate)
        .expect("decode CE xbox adpcm");
    eprintln!(
        "CE xbox-adpcm: {} bytes -> {} frames {}ch {}Hz",
        bytes.len(),
        pcm.frame_count(),
        pcm.channels,
        pcm.sample_rate
    );
    assert!(pcm.frame_count() > 0);
}

/// End-to-end extraction (skip-if-absent): read a real CE `.sound`, build
/// the same rows the player builds, and run the actual
/// `AudioState::run_extract` for both WAV (decoded) and raw `.ogg`
/// (passthrough), validating each output.
#[test]
#[ignore]
fn ce_extract_writes_wav_and_raw_ogg() {
    let defs = crate::core::test_kits::definitions();
    let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(
        "haloce_mcc",
        "sound/sinomatixx_music/b40_extraction_music.sound",
    ));
    if !tag_path.exists() || !defs.exists() {
        eprintln!("skip: no CE tag/defs");
        return;
    }
    let group = u32::from_be_bytes(*b"snd!");
    let tag = crate::core::source::read_tag_at_path(tag_path, Some(GameId::HaloCe), Some(defs), group)
        .expect("read CE sound tag");
    let rows = sound_permutation_rows(&tag, None);
    assert!(!rows.is_empty(), "CE tag should have permutations");

    // Decoded WAV.
    let wav_dir = std::env::temp_dir().join("baboon_ce_extract_wav");
    let _ = std::fs::remove_dir_all(&wav_dir);

    let items = build_extract_items(&tag, &rows, RowSource { h2: None, language: None, sound_rel: None, multi_pr: false }, &wav_dir, false);
    let mut audio = super::audio::AudioState::default();
    audio.run_extract(
        ExtractRequest {
            skipped: 0,
            items,
            tags_root: None,
            label: "ce".to_owned(),
        },
        &egui::Context::default(),
    );
    audio.wait_for_audio_jobs();
    let wav = std::fs::read(wav_dir.join(format!("{}.wav", sanitize_component(&rows[0].name))))
        .expect("wav written");
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    assert!(wav.len() > 44, "wav should carry samples");

    // Raw .ogg passthrough should be byte-identical to the inline samples.
    let ogg_dir = std::env::temp_dir().join("baboon_ce_extract_ogg");
    let _ = std::fs::remove_dir_all(&ogg_dir);
    let items = build_extract_items(&tag, &rows, RowSource { h2: None, language: None, sound_rel: None, multi_pr: false }, &ogg_dir, true);
    audio.run_extract(
        ExtractRequest {
            skipped: 0,
            items,
            tags_root: None,
            label: "ce".to_owned(),
        },
        &egui::Context::default(),
    );
    audio.wait_for_audio_jobs();
    let ogg = std::fs::read(ogg_dir.join(format!("{}.ogg", sanitize_component(&rows[0].name))))
        .expect("ogg written");
    assert!(ogg.starts_with(b"OggS"), "raw passthrough should be an Ogg");
    let inline =
        inline_permutation_chain(&tag, rows[0].pr_index, rows[0].perm_index).unwrap().0;
    assert_eq!(ogg, inline, "raw passthrough must be verbatim tag bytes");

    let _ = std::fs::remove_dir_all(&wav_dir);

    let _ = std::fs::remove_dir_all(&ogg_dir);
}

/// Whole-tag H3/Reach bank extraction end-to-end (skip-if-absent): run the
/// real `run_extract` Bank path (resolve subsound → decode → WAV) for every
/// permutation. `SND_TAGS_ROOT`/`SND_TAG` override for Reach/ODST.
#[test]
#[ignore]
fn bank_extract_writes_wav() {
    let root = std::env::var("SND_TAGS_ROOT")
        .unwrap_or_else(|_| crate::core::test_kits::tag_path("halo3_mcc", "").to_owned());
    let rel = std::env::var("SND_TAG")
        .unwrap_or_else(|_| "sound/visual_fx/ambient_vehicle_destroyed_large.sound".to_owned());
    let tags_root = std::path::Path::new(&root);
    let tag_path = tags_root.join(&rel);
    if !tag_path.exists() {
        eprintln!("skip: no bank tags at {}", tag_path.display());
        return;
    }
    let tag = blam_tags::TagFile::read(&tag_path).expect("read sound tag");
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo3));
    assert!(!rows.is_empty());
    let dir = std::env::temp_dir().join("baboon_bank_extract");
    let _ = std::fs::remove_dir_all(&dir);
    let items = build_extract_items(&tag, &rows, RowSource { h2: None, language: None, sound_rel: None, multi_pr: false }, &dir, false);
    let mut audio = super::audio::AudioState::default();
    audio.run_extract(
        ExtractRequest {
            skipped: 0,
            items,
            tags_root: Some(tags_root.to_path_buf()),
            label: "bank".to_owned(),
        },
        &egui::Context::default(),
    );
    audio.wait_for_audio_jobs();
    let mut found = 0usize;
    for entry in walkdir(&dir) {
        let bytes = std::fs::read(&entry).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        found += 1;
    }
    assert!(found > 0, "wrote no bank WAVs");
    let _ = std::fs::remove_dir_all(&dir);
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

/// Exercise the same row classification, ID construction, queued action,
/// bank resolution, and async decode used by the sound-player button.
#[test]
#[ignore]
fn h3_sound_player_action_reaches_playback() {
    let tags_root = crate::core::test_kits::h3ek_tags();
    let path = tags_root.join("sound/visual_fx/ambient_vehicle_destroyed_large.sound");
    if !path.exists() {
        eprintln!("skip: set BLAM_TEST_H3EK");
        return;
    }
    let tag = TagFile::read(&path).expect("read H3 sound tag");
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo3));
    assert!(!rows.is_empty(), "sound tag has no permutations");
    assert!(
        rows.iter().all(|row| matches!(row.kind, RowKind::Bank)),
        "H3 permutations must be bank-backed"
    );
    let rel = sound_tag_rel(&path, &tags_root).expect("tag-relative path");
    let source = RowSource {
        h2: None,
        language: None,
        sound_rel: Some(&rel),
        multi_pr: rows_span_multiple_pitch_ranges(&rows),
    };
    let play = row_play_action(&tag, &rows[0], source, Some(&tags_root))
        .expect("play action for H3 row");
    let super::audio::SoundAction::Play { id, key, .. } = &play else {
        panic!("H3 row did not create an FMOD play action");
    };
    let banks = blam_tags::audio::SoundBanks::open_pc(&tags_root).expect("open H3 banks");
    let (bank_index, sub_index) = id
        .and_then(|id| banks.resolve_by_id(id))
        .or_else(|| banks.resolve(key))
        .expect("resolve H3 player row");
    let bank = banks.bank(bank_index);
    let sub = &bank.subsounds[sub_index];
    let data = bank.read_subsound_data(sub_index).expect("read H3 subsound");
    let pcm = blam_tags::audio::decode_subsound(
        &data,
        sub.channels,
        sub.frequency,
        sub.setup_hash,
        sub.num_samples,
    )
    .expect("decode H3 player row");
    let peak = pcm
        .samples
        .iter()
        .map(|sample| sample.unsigned_abs())
        .max()
        .unwrap_or(0);
    assert!(peak > 64, "resolved H3 player row decoded to silence");
    let duration = pcm.duration_secs();
    let mut audio = super::audio::AudioState::default();
    audio.pending.push_back(play.into());
    audio.process(&egui::Context::default());
    audio.wait_for_audio_jobs();
    assert!(
        audio.status.as_deref().is_some_and(|status| status.starts_with('\u{25B6}')),
        "normal player path did not reach playback: {:?}",
        audio.status
    );
    // Keep the ignored manual/integration test's output stream alive long
    // enough for the device to render the queued voice.
    std::thread::sleep(std::time::Duration::from_secs_f32(
        duration.clamp(0.25, 10.0) + 0.5,
    ));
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
    let out = std::env::temp_dir().join(format!(
        "baboon-h3-extract-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&out);
    let source = RowSource {
        h2: None,
        language: None,
        sound_rel: Some(&sound_rel),
        multi_pr: rows_span_multiple_pitch_ranges(&rows),
    };
    let items = build_extract_items(&tag, &rows, source, &out, false);
    let total = items.len();
    let mut audio = super::audio::AudioState::default();
    audio.run_extract(
        ExtractRequest {
            skipped: 0,
            items,
            tags_root: Some(tags_root),
            label: "H3 non-silent regression".to_owned(),
        },
        &egui::Context::default(),
    );
    audio.wait_for_audio_jobs();
    // Every item written: an extraction that wrote nothing passed the
    // loop below without looking at a sample.
    assert_eq!(walkdir(&out).len(), total, "{:?}", audio.status);
    for wav in walkdir(&out) {
        let bytes = std::fs::read(&wav).unwrap();
        assert!(bytes.len() > 44, "empty WAV: {}", wav.display());
        assert!(
            bytes[44..].as_chunks::<2>().0.iter().any(|sample| *sample != [0, 0]),
            "silent WAV: {} ({:?})",
            wav.display(),
            audio.status
        );
    }
    let _ = std::fs::remove_dir_all(out);
}

#[test]
#[ignore]
fn h3_all_language_extraction_reads_the_explicit_english_bank() {
    use crate::app::export::sound_extract::ExtractSource;

    let tags_root = crate::core::test_kits::h3ek_tags();
    let path = tags_root.join("sound/dialog/combat/brute1/23_idle/peeing.sound");
    if !path.exists() {
        eprintln!("skip: set BLAM_TEST_H3EK");
        return;
    }
    let tag = TagFile::read(&path).expect("read H3 sound tag");
    let layout = KitLayout::from_tags_folder(&tags_root).expect("kit layout");
    let mut items = browser_sound_extract_items(
        &tag,
        &path,
        &layout,
        Some(GameId::Halo3),
        None,
        true,
    );
    assert!(items.iter().any(|item| matches!(
        &item.source,
        ExtractSource::Bank { language: Some(language), .. }
            if language.eq_ignore_ascii_case("english")
    )));
    assert!(!items.iter().any(|item| matches!(
        item.source,
        ExtractSource::Bank { language: None, .. }
    )));
    let mut item_languages = items
        .iter()
        .filter_map(|item| match &item.source {
            ExtractSource::Bank { language, .. } => language.clone(),
            _ => None,
        })
        .collect::<Vec<_>>();
    item_languages.sort();
    item_languages.dedup();
    assert_eq!(
        item_languages,
        blam_tags::audio::SoundBanks::available_languages(&tags_root),
        "all-languages extraction must follow installed .fsb files"
    );

    let sfx_path = tags_root.join("sound/visual_fx/ambient_vehicle_destroyed_large.sound");
    let sfx_tag = TagFile::read(&sfx_path).expect("read shared H3 sound tag");
    let sfx_items = browser_sound_extract_items(
        &sfx_tag,
        &sfx_path,
        &layout,
        Some(GameId::Halo3),
        Some("french"),
        true,
    );
    assert!(!sfx_items.is_empty());
    assert!(sfx_items.iter().all(|item| matches!(
        item.source,
        ExtractSource::Bank { language: None, .. }
    )));
    assert!(sfx_items.iter().all(|item| item.out_path.starts_with(
        tags_root.parent().unwrap().join("data")
    )));

    let out = std::env::temp_dir().join(format!(
        "baboon-h3-all-languages-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&out);
    for (index, item) in items.iter_mut().enumerate() {
        item.out_path = out.join(format!("{index}.wav"));
    }
    let total = items.len();
    let mut audio = super::audio::AudioState::default();
    audio.run_extract(
        ExtractRequest {
            skipped: 0,
            items,
            tags_root: Some(tags_root),
            label: "H3 all-languages regression".to_owned(),
        },
        &egui::Context::default(),
    );
    audio.wait_for_audio_jobs();
    assert_eq!(walkdir(&out).len(), total, "{:?}", audio.status);
    assert!(
        audio.status.as_deref().is_some_and(|status| status
            .starts_with(&format!("extracted {total}/{total}"))),
        "{:?}",
        audio.status
    );
    let _ = std::fs::remove_dir_all(out);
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
    assert!(find_full_field_name(&material, "effect").is_some());
    assert!(find_full_field_name(&material, "sound").is_some());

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
        find_field_name_containing(&material, "material name").is_some(),
        "modern material carries a `material name` field"
    );
}

#[test]
fn dialogue_summary_detects_direct_vs_nested_and_classic() {
    // Classic CE: no vocalizations block (flat per-context fields).
    let tag = new_tag_for("haloce_mcc", "dialogue");
    assert!(
        find_block_field(&tag.root(), "vocali").is_none(),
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
        find_full_field_name(&vocal, "sound").is_some(),
        "H3 keeps `sound` directly on the vocalization"
    );
    assert!(
        find_block_field(&vocal, "stimul").is_none(),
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
        find_block_field(&vocal, "stimul").is_some(),
        "Reach nests sounds under a `stimuli` block"
    );
    assert!(
        find_full_field_name(&vocal, "sound").is_none(),
        "Reach vocalization has no direct `sound` field"
    );
}

// The sound player and its row model over synthetic tags.
//
// Characterization, with no kit: a Halo CE sound carries its audio inline,
// so a tag built from the definitions with a few permutations of 16-bit PCM
// is a complete sound — the rows, the play actions, the extraction layout
// and the player all work from it alone.

const SAMPLE_RATE: usize = 22_050;

fn new_tag_for(game: &str, group: &str) -> TagFile {
    TagFile::new(
        crate::core::bundled::locate_definitions_root()
            .join(game)
            .join(format!("{group}.json")),
    )
    .unwrap_or_else(|error| panic!("{game}/{group}.json: {error:?}"))
}

/// The 16-bit sample bytes of permutation `index`: a ramp, so every
/// permutation's bytes differ.
fn samples(index: usize, frames: usize) -> Vec<u8> {
    (0..frames)
        .flat_map(|frame| ((frame as i16).wrapping_mul(7).wrapping_add(index as i16)).to_be_bytes())
        .collect()
}

/// A Halo CE sound: one pitch range of `permutations` permutations, each
/// `frames` frames of inline mono PCM, named `perm_{index}`.
fn ce_sound(permutations: usize, frames: usize) -> TagFile {
    let mut tag = new_tag_for("haloce_mcc", "sound");
    let mut root = tag.root_mut();
    let mut field = root.field_path_mut("pitch ranges").expect("pitch ranges");
    let mut ranges = field.as_block_mut().expect("pitch ranges is a block");
    ranges.add_element();
    let mut range = ranges.element_mut(0).expect("the pitch range");
    let mut field = range.field_path_mut("permutations").expect("permutations");
    let mut block = field.as_block_mut().expect("permutations is a block");
    for index in 0..permutations {
        block.add_element();
        let mut permutation = block.element_mut(index).expect("the permutation");
        permutation
            .field_path_mut("name")
            .expect("permutation name")
            .set(TagFieldData::String(format!("perm_{index}")))
            .expect("set the permutation name");
        permutation
            .field_path_mut("samples")
            .expect("permutation samples")
            .set(TagFieldData::Data(samples(index, frames)))
            .expect("set the samples");
    }
    tag
}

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
/// folder follows the range count, and same-named ranges hid it.
#[test]
fn pitch_ranges_are_counted_by_range_not_by_name() {
    let row = |pr_index: usize| SoundPermRow {
        pitch_range: "default".to_owned(),
        name: format!("perm_{pr_index}"),
        pr_index,
        perm_index: 0,
        kind: RowKind::Bank,
        gain_db: None,
        skip_fraction: None,
        inline_bytes: 0,
    };
    assert!(rows_span_multiple_pitch_ranges(&[row(0), row(1)]));
    assert!(!rows_span_multiple_pitch_ranges(&[row(0), row(0)]));
    assert!(!rows_span_multiple_pitch_ranges(&[]));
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
                codec: InlineCodec::Pcm { big_endian },
                channels,
                sample_rate,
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
    let source = RowSource {
        h2: None,
        language: None,
        sound_rel: None,
        multi_pr: false,
    };
    match row_play_action(&tag, &rows[1], source, None) {
        Some(SoundAction::PlayInline {
            bytes,
            channels,
            sample_rate,
            chunk_offsets,
            label,
            ..
        }) => {
            assert_eq!(bytes, samples(1, SAMPLE_RATE));
            assert_eq!((channels, sample_rate), (1, SAMPLE_RATE as u32));
            assert!(chunk_offsets.is_empty());
            assert_eq!(label, rows[1].name, "labelled as its row");
        }
        _ => panic!("an inline row plays its samples"),
    }
}

/// The same permutations under a Halo 3-family game are bank rows: their
/// `samples` are placeholders there, whatever they hold.
#[test]
fn a_bank_game_reads_every_row_as_a_bank_subsound() {
    let tag = ce_sound(2, 16);
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo3));
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| matches!(row.kind, RowKind::Bank)));
    let source = RowSource {
        h2: None,
        language: None,
        sound_rel: Some("sound\\test\\thing"),
        multi_pr: false,
    };
    match row_play_action(&tag, &rows[0], source, None) {
        Some(SoundAction::Play { id, key, label, .. }) => {
            // Keyed by the row's name.
            assert_eq!(key, rows[0].name);
            assert_eq!(label, rows[0].name);
            assert_eq!(
                id,
                Some(blam_tags::audio::fmod_bank_subsound_id_hash(
                    "sound\\test\\thing",
                    blam_tags::audio::fmod_pitch_range_folder(&rows[0].pitch_range, false),
                    &rows[0].name,
                ))
            );
        }
        _ => panic!("a bank row plays from the banks"),
    }
}

/// Extraction lays a lone default pitch range out flat, one WAV per
/// permutation, decoding the inline PCM.
#[test]
fn ce_extraction_writes_one_wav_per_permutation_flat() {
    let tag = ce_sound(2, 32);
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    let source = RowSource {
        h2: None,
        language: None,
        sound_rel: None,
        multi_pr: false,
    };
    let base = std::path::Path::new("data/sound/test");
    let items = build_extract_items(&tag, &rows, source, base, true);
    // One `<permutation name>.wav` per row, flat under `base`.
    let paths: Vec<_> = items.iter().map(|item| item.out_path.clone()).collect();
    let expected = vec![base.join("perm_0.wav"), base.join("perm_1.wav")];
    assert_eq!(paths, expected);
    for (index, item) in items.iter().enumerate() {
        match &item.source {
            ExtractSource::Inline {
                bytes,
                channels,
                sample_rate,
                ..
            } => {
                assert_eq!(*bytes, samples(index, 32));
                assert_eq!((*channels, *sample_rate), (1, SAMPLE_RATE as u32));
            }
            _ => panic!("PCM is decoded even with raw passthrough on"),
        }
    }

    // From the browser: the same layout, under the kit's data folder.
    let root = std::env::temp_dir().join("baboon-sound-synthetic");
    let layout = KitLayout {
        root: root.clone(),
        tags: root.join("tags"),
        data: root.join("data"),
    };
    let items = browser_sound_extract_items(
        &tag,
        &root.join("tags/sound/test/thing.sound"),
        &layout,
        Some(GameId::HaloCe),
        None,
        true,
    );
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
    let root = std::env::temp_dir().join("baboon-sound-synthetic-language");
    let layout = KitLayout {
        root: root.clone(),
        tags: root.join("tags"),
        data: root.join("data"),
    };
    let items = browser_sound_extract_items(
        &tag,
        &root.join("tags/sound/test/thing.sound"),
        &layout,
        Some(GameId::HaloCe),
        Some("german"),
        false,
    );
    assert!(!items.is_empty());
    assert!(items.iter().all(|item| item.out_path.starts_with(root.join("data"))), "{:?}",
        items.iter().map(|item| &item.out_path).collect::<Vec<_>>());
}

/// Draw the CE sound player for a few frames; see [`run_drawing`].
fn run(tag: &TagFile, clicks: &[(&str, usize)]) -> (Vec<String>, VecDeque<SoundRequest>) {
    run_drawing("haloce_mcc", clicks, &|ui, edit| draw_sound_player(ui, tag, edit))
}

/// Draw `draw` for a few frames as `game`, clicking each of `clicks` (the
/// `nth` painted text starting with `text`, top to bottom) in turn; what the
/// last frame painted and every sound request queued.
fn run_drawing(
    game: &'static str,
    clicks: &[(&str, usize)],
    draw: &dyn Fn(&mut Ui, &mut FieldEditContext<'_>),
) -> (Vec<String>, VecDeque<SoundRequest>) {
    let ctx = egui::Context::default();
    let mut queued = VecDeque::new();
    let mut time = 0.0;
    let mut frame = |events: Vec<egui::Event>, queued: &mut VecDeque<SoundRequest>| {
        time += 1.0 / 60.0;
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 900.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mut sinks = EditSinks::default();
                    let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
                    edit.game = GameId::from_id(game);
                    edit.sound_play_request = SoundRequests::new(
                        queued,
                        Some(SoundOwner {
                            kit: crate::app::kits::kit::KitId(1),
                            key: "test".to_owned(),
                        }),
                    );
                    draw(ui, &mut edit);
                });
            },
        );
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.text().to_owned(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
                _ => None,
            })
            .chain(super::player::take_button_marks(&ctx))
            .collect::<Vec<_>>()
    };
    frame(Vec::new(), &mut queued);
    let mut texts = frame(Vec::new(), &mut queued);
    for &(text, nth) in clicks {
        let mut found: Vec<egui::Rect> = texts
            .iter()
            .filter(|(shown, _)| shown.starts_with(text))
            .map(|(_, rect)| *rect)
            .collect();
        found.sort_by(|a, b| {
            a.top()
                .total_cmp(&b.top())
                .then(a.left().total_cmp(&b.left()))
        });
        let pos = found
            .get(nth)
            .unwrap_or_else(|| panic!("no {nth}th {text:?} in {texts:?}"))
            .center();
        for step in 1..=3 {
            let t = step as f32 / 3.0;
            let from = pos - egui::vec2(30.0, 30.0);
            frame(vec![egui::Event::PointerMoved(from + (pos - from) * t)], &mut queued);
        }
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![button(true)], &mut queued);
        frame(vec![button(false)], &mut queued);
        texts = frame(Vec::new(), &mut queued);
    }
    (texts.into_iter().map(|(text, _)| text).collect(), queued)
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
    match &play.action {
        SoundAction::PlayInline { bytes, label, .. } => {
            assert_eq!(*bytes, samples(0, SAMPLE_RATE));
            assert_eq!(*label, rows[0].name);
        }
        _ => panic!("an inline CE permutation plays inline"),
    }

    // Next selects the second permutation (and plays nothing while stopped).
    let (painted, queued) = run(&tag, &[("\u{25B6}", 1)]);
    assert!(painted.iter().any(|text| *text == rows[1].name), "{painted:?}");
    assert!(queued.iter().all(|request| request.preview));
    assert!(queued.iter().any(|request| request.clip.as_deref() == Some("0:1:")));
}

fn h3_tag(group: &str) -> TagFile {
    new_tag_for("halo3_mcc", group)
}

fn add_element(tag: &mut TagFile, path: &str) {
    let mut root = tag.root_mut();
    let mut field = root
        .field_path_mut(path)
        .unwrap_or_else(|| panic!("{path} resolves"));
    field
        .as_block_mut()
        .unwrap_or_else(|| panic!("{path} is a block"))
        .add_element();
}

fn set_field(tag: &mut TagFile, path: &str, input: &str) {
    crate::core::document::apply::apply_field_edit(tag, path, input)
        .unwrap_or_else(|error| panic!("{path} = {input}: {error}"));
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
    let (painted, _) = run_drawing("halo3_mcc", &[], &|ui, _| {
        draw_sound_classes_summary(ui, &tag)
    });
    assert!(
        painted
            .iter()
            .any(|text| text == "Sound Classes Overview (3)"),
        "{painted:?}"
    );
}

/// One Halo CE permutation's inline Ogg, decoded the way the player does.
fn ce_inline_ogg_frames(rel: &str, permutation: usize) -> Option<usize> {
    let path = crate::core::test_kits::hceek_tags().join(rel);
    if !path.exists() {
        eprintln!("skip: set BLAM_TEST_HCEEK to a Halo CE kit's tags ({})", path.display());
        return None;
    }
    let defs = crate::core::test_kits::definitions();
    let tag = crate::core::source::read_tag_at_path(&path, Some(GameId::HaloCe), Some(defs), u32::from_be_bytes(*b"snd!"))
        .expect("read the CE sound");
    let root = tag.root();
    let ranges = root.field_path("pitch ranges").and_then(|f| f.as_block()).unwrap();
    let range = ranges.element(0).unwrap();
    let permutations = range.field("permutations").and_then(|f| f.as_block()).unwrap();
    let bytes = permutations.element(permutation).unwrap().field("samples").and_then(|f| f.as_data()).unwrap().to_vec();
    let pcm = super::audio::decode_inline(super::audio::InlineCodec::OggVorbis, &bytes, 2, 44_100)
        .expect("the permutation decodes");
    Some(pcm.frame_count())
}

/// A Halo CE Ogg permutation plays for the length its stream states:
/// `bat1_ww`'s seventh piece decoded 448 frames of padding past it, a fade
/// to silence that clicked where the next piece continues the music. The
/// lengths are ffmpeg's decode of the same bytes.
#[test]
fn a_ce_ogg_permutation_plays_for_its_stated_length() {
    if let Some(frames) = ce_inline_ogg_frames("sound/music/battle1_themes/bat1_ww.sound", 6) {
        assert_eq!(frames, 232_960);
    }
}

/// The one Halo CE permutation the Rust Vorbis decoder panics on still
/// plays, through libvorbis, at ffmpeg's length.
#[test]
fn the_ce_ogg_permutation_lewton_cannot_read_still_plays() {
    if let Some(frames) = ce_inline_ogg_frames("sound/music/spooky1/in.sound", 1) {
        assert_eq!(frames, 232_960);
    }
}

/// Every FMOD subsound decodes to the length its bank's header gives. The
/// stream is padded to a whole packet, and nearly every Halo 3 subsound
/// ran up to 1,024 frames long.
#[test]
fn h3_subsounds_decode_to_their_header_length() {
    let bank_path = crate::core::test_kits::h3ek_tags().join("../fmod/pc/sfx.fsb");
    if !bank_path.exists() {
        eprintln!("skip: no Halo 3 FMOD bank at {}", bank_path.display());
        return;
    }
    let bank = blam_tags::audio::fsb5::Fsb5::open(&bank_path).unwrap();
    let step = (bank.subsounds.len() / 200).max(1);
    let mut checked = 0;
    for index in (0..bank.subsounds.len()).step_by(step) {
        let sub = &bank.subsounds[index];
        let data = bank.read_subsound_data(index).unwrap();
        let pcm = blam_tags::audio::decode_subsound(&data, sub.channels, sub.frequency, sub.setup_hash, sub.num_samples)
            .unwrap_or_else(|error| panic!("subsound {index}: {error}"));
        assert_eq!(pcm.frame_count(), sub.num_samples as usize, "subsound {index} ({})", sub.name);
        checked += 1;
    }
    assert!(checked >= 100, "only {checked} subsounds checked");
}

/// A Halo CE sound stored as a chain is one row, whose audio is every
/// piece, end to end: here the pitch range's one actual permutation
/// continues into the other two.
#[test]
fn a_chained_ce_sound_is_one_row_playing_every_piece() {
    let mut tag = ce_sound(3, SAMPLE_RATE);
    {
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut("pitch ranges[0]/actual permutation count").unwrap();
        field.set(TagFieldData::ShortInteger(1)).unwrap();
        for (index, next) in [(0, 1i16), (1, 2), (2, -1)] {
            let mut field = root
                .field_path_mut(&format!("pitch ranges[0]/permutations[{index}]/next permutation index"))
                .unwrap();
            field.set(TagFieldData::ShortInteger(next)).unwrap();
        }
    }

    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    assert_eq!(rows.len(), 1, "the chained pieces are not rows of their own");
    assert_eq!(rows[0].name, "perm_0");

    let (bytes, offsets) = inline_permutation_chain(&tag, 0, 0).unwrap();
    let piece = SAMPLE_RATE * 2;
    assert_eq!(offsets, vec![0, piece, 2 * piece]);
    assert_eq!(bytes.len(), 3 * piece);
    let RowKind::InlinePermutation { codec, channels, sample_rate } = rows[0].kind else {
        panic!("not an inline permutation");
    };
    let pcm = super::audio::decode_inline_chunked(codec, &bytes, &offsets, channels, sample_rate).unwrap();
    assert_eq!(pcm.frame_count(), 3 * SAMPLE_RATE, "all three pieces play");
    // The length shown is the whole chain's, not the head piece's.
    assert_eq!(rows[0].inline_bytes, 3 * piece);
    let source = RowSource { h2: None, language: None, sound_rel: None, multi_pr: false };
    let (duration, _) = row_duration(&rows[0], source);
    assert!(duration.is_some_and(|secs| (secs - 3.0).abs() < 1e-6), "{duration:?}");
}

/// Halo CE's own chained music: `anfast.sound` is one track in 18 pieces,
/// and was listed as 18 rows, each playing its own fragment.
#[test]
fn a_chained_ce_music_track_plays_whole() {
    let path = crate::core::test_kits::hceek_tags().join("sound/music/anfast/anfast.sound");
    if !path.exists() {
        eprintln!("skip: set BLAM_TEST_HCEEK to a Halo CE kit's tags ({})", path.display());
        return;
    }
    let defs = crate::core::test_kits::definitions();
    let tag = crate::core::source::read_tag_at_path(&path, Some(GameId::HaloCe), Some(defs), u32::from_be_bytes(*b"snd!"))
        .unwrap();
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    assert_eq!(rows.len(), 1);
    let (bytes, offsets) = inline_permutation_chain(&tag, rows[0].pr_index, rows[0].perm_index).unwrap();
    assert_eq!(offsets.len(), 18, "every piece of the track");
    let RowKind::InlinePermutation { codec, channels, sample_rate } = rows[0].kind else {
        panic!("not an inline permutation");
    };
    let whole = super::audio::decode_inline_chunked(codec, &bytes, &offsets, channels, sample_rate).unwrap();
    let mut ends = offsets;
    ends.push(bytes.len());
    let pieces: usize = ends
        .windows(2)
        .map(|span| super::audio::decode_inline(codec, &bytes[span[0]..span[1]], channels, sample_rate).unwrap().frame_count())
        .sum();
    assert_eq!(whole.frame_count(), pieces);
    assert!(whole.frame_count() > 18 * 200_000, "{} frames", whole.frame_count());
}
