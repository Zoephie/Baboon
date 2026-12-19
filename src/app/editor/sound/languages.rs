//! Sound languages: the H2 and FMOD tables, installed languages and the language each source reads.

use super::*;

/// Halo 2's languages in schema order (`sound.json`'s `language` enum), for the
/// dialogue and looping players, which can't know what their referenced sounds
/// carry until one is loaded.
pub(super) const H2_LANGUAGES: [&str; 9] = [
    "english",
    "japanese",
    "german",
    "french",
    "spanish",
    "italian",
    "korean",
    "chinese",
    "portuguese",
];

/// Halo 3-family language catalog from the engine's sound schema. The first
/// value is the FMOD bank stem; the second is the user-facing name.
pub(in crate::app::editor) const FMOD_LANGUAGES: [(&str, &str); 12] = [
    ("english", "English"),
    ("japanese", "Japanese"),
    ("german", "German"),
    ("french", "French"),
    ("spanish", "Spanish"),
    ("mexican", "Mexican Spanish"),
    ("italian", "Italian"),
    ("korean", "Korean"),
    ("chinese-traditional", "Chinese (Traditional)"),
    ("chinese-simplified", "Chinese (Simplified)"),
    ("portuguese", "Portuguese"),
    ("polish", "Polish"),
];

/// A language the picker offers: the value kept in the shared audio state
/// (`None` = the source's default) and its label.
pub(in crate::app::editor) struct LanguageChoice {
    pub(in crate::app::editor) value: Option<String>,
    pub(in crate::app::editor) label: String,
    pub(in crate::app::editor) available: bool,
    pub(in crate::app::editor) unavailable_reason: Option<String>,
}

/// Localized languages available for the current source. Halo 2 carries its
/// languages in the tag (`h2`), English being the default; Wwise `.pck`
/// subdirs for H4/H2A and FMOD `.fsb` banks for the rest, behind a separate
/// "default". Empty ⇒ single-language.
/// Which languages have banks installed beside `tags_root`, re-scanned at most
/// once a second rather than once a frame.
///
/// Both players ask this every frame -- `language_choices` to build the picker,
/// `draw_sound_errors` to decide whether to warn -- and a scan is `read_dir` over
/// `<game>/fmod/pc`, or for Halo 4 and Halo 2 Anniversary one `read_dir` plus one
/// per subfolder. While a sound plays that is 60-plus directory walks a second, on
/// a tree that on Windows is often a network or spinning drive; the answer changes
/// when a kit is installed or a bank is copied in, which is a slower clock than a
/// frame by three orders of magnitude. The same question is therefore asked once,
/// through the rate limit the shell already uses for this shape of probe
/// (`recheck_cached`), and the two callers read the same list -- so the picker and
/// the warning cannot disagree about what is installed either.
pub(in crate::app) fn installed_sound_languages(
    ctx: &egui::Context,
    game: Option<GameId>,
    tags_root: &std::path::Path,
) -> Vec<String> {
    crate::app::ui_kit::file_cache::recheck_cached(ctx, ("sound_languages", game, tags_root), || {
        match game {
            Some(GameId::Halo4) | Some(GameId::Halo2Amp) => {
                blam_tags::audio::WwiseBanks::available_languages(tags_root)
            }
            _ => blam_tags::audio::SoundBanks::available_languages(tags_root),
        }
    })
}

/// Whether this game's sound languages are installed as bank files at all.
///
/// Campaign Evolved and Halo 2 name their languages inside the tag, so a directory
/// scan has nothing to report for them -- and the browser's extract menus must not be
/// gated on a count that would always read zero.
pub(in crate::app) fn sound_languages_are_bank_installed(game: Option<GameId>) -> bool {
    matches!(
        game,
        Some(GameId::Halo3)
            | Some(GameId::Halo3Odst)
            | Some(GameId::HaloReach)
            | Some(GameId::Halo4)
            | Some(GameId::Halo2Amp)
    )
}

pub(in crate::app::editor) fn language_choices(
    ctx: &egui::Context,
    edit: &FieldEditContext<'_>,
    h2: Option<&H2Sound>,
) -> Vec<LanguageChoice> {
    let h2_choices = |languages: &mut dyn Iterator<Item = &str>| -> Vec<LanguageChoice> {
        languages
            .map(|language| LanguageChoice {
                value: (!language.eq_ignore_ascii_case(H2_DEFAULT_LANGUAGE))
                    .then(|| language.to_owned()),
                label: language_label(language),
                available: true,
                unavailable_reason: None,
            })
            .collect()
    };
    if let Some(h2) = h2 {
        return if h2.languages.len() > 1 {
            h2_choices(&mut h2.languages.iter().map(String::as_str))
        } else {
            Vec::new()
        };
    }
    if edit.game == Some(GameId::Halo2) && edit.sound.ce.is_none() {
        return h2_choices(&mut H2_LANGUAGES.iter().copied());
    }
    let available_choices = |languages: Vec<String>| -> Vec<LanguageChoice> {
        languages
            .into_iter()
            .map(|language| LanguageChoice {
                label: language.clone(),
                value: Some(language),
                available: true,
                unavailable_reason: None,
            })
            .collect()
    };
    // Campaign Evolved has no `tags_root` (its tags live in containers) and its
    // languages aren't discoverable from a bank directory — they're named by
    // the event's own cooked data, so take them from the resolved binding.
    // `SFX` is the non-localized bucket, not a language, so it isn't offered.
    if let Some(binding) = edit.sound.ce {
        let langs: Vec<String> = binding
            .languages()
            .into_iter()
            .filter(|l| !l.eq_ignore_ascii_case("SFX"))
            .collect();
        if !langs.is_empty() {
            return available_choices(langs);
        }
    }
    let Some(root) = edit.tags_root else {
        return Vec::new();
    };
    if matches!(
        edit.game,
        Some(GameId::Halo3) | Some(GameId::Halo3Odst) | Some(GameId::HaloReach)
    ) {
        let installed = installed_sound_languages(ctx, edit.game, root);
        let bank_dir = root.parent().unwrap_or(root).join("fmod").join("pc");
        return FMOD_LANGUAGES
            .iter()
            .map(|(bank, label)| {
                let installed_name = installed
                    .iter()
                    .find(|candidate| candidate.eq_ignore_ascii_case(bank));
                let available = installed_name.is_some();
                LanguageChoice {
                    value: Some(installed_name.map_or_else(|| (*bank).to_owned(), Clone::clone)),
                    label: (*label).to_owned(),
                    available,
                    unavailable_reason: (!available).then(|| {
                        format!(
                            "Unavailable — {} is not installed",
                            bank_dir.join(format!("{bank}.fsb")).display()
                        )
                    }),
                }
            })
            .collect();
    }
    available_choices(installed_sound_languages(ctx, edit.game, root))
}

/// A Halo CE sound, or a Halo 2 one without Halo 2's language table: one
/// inline stream, in no language, so it always extracts under `data\`.
pub(super) fn is_unlocalized_classic(game: Option<GameId>, has_h2_table: bool) -> bool {
    !has_h2_table && matches!(game, Some(GameId::HaloCe | GameId::Halo2))
}

pub(super) fn is_fmod_language_game(game: Option<GameId>) -> bool {
    matches!(
        game,
        Some(GameId::Halo3) | Some(GameId::Halo3Odst) | Some(GameId::HaloReach)
    )
}

/// Which FMOD bank supplies this sound. The tool
/// decides by the sound's class, not its path: Halo 3's tool asserts
/// `sound_class_default_get(sound->class_index)->is_multilingual()` (0x140f9c5b0)
/// before its FMOD language export, and Ares `sound/sound_classes.inl:85-90`
/// reads that from the class's `internal flags` (`multilingual`). The classes
/// with the flag are those of each kit's shipped
/// `sound\sound_classes.sound_classes`; they are matched by the sound's own
/// `class` option name, which its game's definition resolves.
pub(super) fn sound_bank_role(sound: &TagFile, game: Option<GameId>) -> Option<blam_tags::audio::banks::BankRole> {
    let classes: &[&str] = match game {
        Some(GameId::Halo3) => &[
            "unit_dialog",
            "mission_unused0",
            "cortana_mission",
            "cortana_gravemind_channel",
            "mission_dialog",
            "cinematic_dialog",
            "multilingual_test",
        ],
        // ODST's class 44 is `arg` where Halo 3's is `mission_unused0`; its
        // kit flags it multilingual all the same.
        Some(GameId::Halo3Odst) => &[
            "unit_dialog",
            "arg",
            "cortana_mission",
            "cortana_gravemind_channel",
            "mission_dialog",
            "cinematic_dialog",
            "multilingual_test",
        ],
        Some(GameId::HaloReach) => &[
            "unit_dialog",
            "mission_dialog",
            "cinematic_dialog",
            "multiplayer_dialog",
        ],
        _ => return None,
    };
    let root = sound.root();
    let class = root.read_enum_option("class")?;
    let multilingual = classes.iter().any(|name| class.eq_ignore_ascii_case(name));
    Some(blam_tags::audio::banks::BankRole::of_class(multilingual))
}

pub(super) fn is_default_external_language(language: &str) -> bool {
    language.eq_ignore_ascii_case("english") || language.eq_ignore_ascii_case("english(us)")
}

/// The `data\` root name a Halo 2 language extracts under: English is the
/// default (`data\`), the rest `data_<language>\`.
pub(super) fn h2_data_language(language: &str) -> Option<&str> {
    (!language.eq_ignore_ascii_case(H2_DEFAULT_LANGUAGE)).then_some(language)
}

/// The `data\` sub-folder a language's extracts belong in, as the `Option`
/// `reimport_base_dir_lang` takes: `None` is `data\` itself.
///
/// English is each layout's default language -- Halo 2's `H2_DEFAULT_LANGUAGE`, the
/// FMOD games' `english` / `english(us)` in the bank list -- and the default means
/// no sub-folder. Returning the name instead writes a `data_english\\` that no kit
/// has and no `tool.exe` reads back.
pub(super) fn extract_data_language(is_h2: bool, language: Option<&str>) -> Option<&str> {
    let language = language?;
    if is_h2 {
        h2_data_language(language)
    } else if is_default_external_language(language) {
        None
    } else {
        Some(language)
    }
}

/// What the language picker means for a *referenced* sound: which bank its streams
/// live in, and which `data\` sub-folder it is extracted beside.
///
/// Neither is the picker's string, and the two referenced-sound paths -- a dialogue
/// row's down arrow, and the looping player's Extract / Extract All -- passed it to
/// both. FMOD choices are always `Some` (`language_choices`), so extracting an H3,
/// ODST or Reach sound asked for `data_english\\`; the main player and the browser
/// were the only callers that mapped the default language to `None`, and these two
/// paths had never gone through that logic. A sound whose permutations all come from
/// the shared `sfx.fsb` has no localized stream either, which is why the main player
/// forces the language away for those; the referenced paths did not, so they looked
/// for the event in `sfx_japanese.fsb` and named the output folder after a language
/// the sound does not have (the audit's WP07c-01).
///
/// A Halo 2 sound plays the chosen language only when it has it, else English
/// (`language_for`), and its files follow what plays: before, playback fell back
/// to English while the extract went to `data_<language>`.
pub(super) fn referenced_sound_languages<'a>(
    sound: &TagFile,
    game: Option<GameId>,
    language: Option<&'a str>,
) -> (Option<&'a str>, Option<&'a str>) {
    let h2 = h2_sound_for_game(sound, game);
    let language = if sound_audio_is_shared(sound, game) {
        None
    } else {
        language_for(h2.as_ref(), language)
    };
    (language, extract_data_language(h2.is_some(), language))
}
