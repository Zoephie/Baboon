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

/// What a kit's scan for installed languages has found. Kept between frames.
#[derive(Default)]
struct LanguageScan {
    /// The last answer; `None` until the first.
    languages: Option<Vec<String>>,
    /// When the last scan was asked for, by egui's clock.
    asked_at: Option<f64>,
    /// The scan under way.
    answer: Option<mpsc::Receiver<Vec<String>>>,
}

/// How long an answer stands, in seconds.
const LANGUAGES_STAND: f64 = 1.0;

impl LanguageScan {
    fn take_answer(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(answer) = &self.answer else {
            return;
        };
        match answer.try_recv() {
            Ok(languages) => {
                self.languages = Some(languages);
                self.answer = None;
            }
            Err(TryRecvError::Empty) => {}
            // The worker is gone without an answer: the last one stands, and
            // the clock asks again.
            Err(TryRecvError::Disconnected) => self.answer = None,
        }
    }
}

/// The scan's place between frames, one per kit.
fn language_scan(ctx: &egui::Context, game: Option<GameId>, tags_root: &Path) -> Arc<Mutex<LanguageScan>> {
    let id = egui::Id::unique(("sound_languages", game, tags_root));
    ctx.data_mut(|data| Arc::clone(data.get_temp_mut_or_default::<Arc<Mutex<LanguageScan>>>(id)))
}

/// Which languages have banks installed beside `tags_root`, asked again at
/// most once a second rather than once a frame, on a worker: a scan is
/// `read_dir` over `<game>/fmod/pc`, or for Halo 4 and Halo 2 Anniversary one
/// `read_dir` plus one per subfolder, on a tree that on Windows is often a
/// network or spinning drive. The answer changes when a kit is installed or a
/// bank is copied in; until a scan is done, the last one stands.
///
/// Both players ask this every frame, `language_choices` to build the picker
/// and `draw_sound_errors` to decide whether to warn, and read the same list,
/// so the picker and the warning cannot disagree about what is installed. While
/// nothing is known yet, that is every FMOD language there is, so that no
/// choice is replaced and no missing bank is reported on a guess. A Wwise kit's
/// languages have names of its own, so there it is empty.
pub(in crate::app) fn installed_sound_languages(
    ctx: &egui::Context,
    game: Option<GameId>,
    tags_root: &Path,
) -> Vec<String> {
    scanned_sound_languages(ctx, game, tags_root).unwrap_or_else(|| {
        if is_fmod_language_game(game) {
            FMOD_LANGUAGES.iter().map(|(bank, _)| (*bank).to_owned()).collect()
        } else {
            Vec::new()
        }
    })
}

/// The last completed scan, or `None` while the first result is pending.
pub(in crate::app) fn scanned_sound_languages(
    ctx: &egui::Context,
    game: Option<GameId>,
    tags_root: &Path,
) -> Option<Vec<String>> {
    let scan = language_scan(ctx, game, tags_root);
    let mut scan = scan.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    scan.take_answer();
    let now = ctx.input(|input| input.time);
    let due = scan.asked_at.is_none_or(|asked_at| now - asked_at >= LANGUAGES_STAND);
    if due && scan.answer.is_none() {
        let (answers, answer) = mpsc::channel();
        let root = tags_root.to_path_buf();
        // A scan that panics finds nothing, as one of a missing folder.
        spawn_worker(&answers, ctx, move || scan_sound_languages(game, &root), |_| Vec::new());
        scan.asked_at = Some(now);
        scan.answer = Some(answer);
    }
    scan.languages.clone()
}

/// The languages with banks beside `tags_root`. Reads folders: workers only.
pub(super) fn scan_sound_languages(game: Option<GameId>, tags_root: &Path) -> Vec<String> {
    match game {
        Some(GameId::Halo4 | GameId::Halo2Amp) => blam_tags::audio::wwise_languages(tags_root),
        Some(
            GameId::HaloCe
            | GameId::Halo2
            | GameId::Halo3
            | GameId::Halo3Odst
            | GameId::HaloReach
            | GameId::Halo5 | GameId::HaloCeSpeartest
            | GameId::CampaignEvolved,
        )
        | None => blam_tags::audio::SoundBanks::available_languages(tags_root),
    }
}

/// [`installed_sound_languages`], waiting for a scan under way however long the
/// disk takes.
#[cfg(test)]
pub(super) fn await_sound_languages(ctx: &egui::Context, game: Option<GameId>, tags_root: &Path) -> Vec<String> {
    let _ = scanned_sound_languages(ctx, game, tags_root);
    wait_for_sound_language_scan(ctx, game, tags_root)
}

/// Wait for a scan already requested by the UI without asking for another.
#[cfg(test)]
pub(in crate::app) fn wait_for_sound_language_scan(
    ctx: &egui::Context,
    game: Option<GameId>,
    tags_root: &Path,
) -> Vec<String> {
    let scan = language_scan(ctx, game, tags_root);
    let mut scan = scan.lock().unwrap();
    if let Some(answer) = scan.answer.take() {
        scan.languages = Some(answer.recv().unwrap());
    }
    scan.languages.clone().unwrap_or_default()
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

/// Localized languages available for the current source. Halo 2 carries its
/// languages in the tag (`h2`), English being the default; Wwise `.pck`
/// subdirs for H4/H2A and FMOD `.fsb` banks for the rest, behind a separate
/// "default". Empty ⇒ single-language.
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
