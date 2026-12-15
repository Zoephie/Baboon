//! Human-readable formatting for tag groups, fields, and schema-backed values.

use std::path::Path;

use anyhow::Result;
use crate::core::game::GameId;
use blam_tags::TagFieldData;
use blam_tags::text::{AngleUnit, FormatOptions, MetaError};

/// Group tag ↔ group name from the definitions' `_meta.json`, shared with the
/// shell through the engine. Halo 5 Guardians' folder, which is viewable but has
/// no [`GameId`] (its tags carry no kit to detect, and nothing launches or builds
/// them), fills only the gaps the other games leave.
pub use blam_tags::text::{HALO5_DEFINITIONS, TagNameIndex};

/// Whether angle-typed fields are shown and typed in degrees rather than the
/// radians they hold on disk. On by default, because that is what Guerilla and
/// every other Halo tool does.
///
/// A process-wide flag rather than a threaded parameter, following
/// [`crate::app::set_dark_mode`]. The two halves of the conversion sit on
/// opposite sides of the frame — the display side runs inside the render pass
/// with a `FieldEditContext` in hand, and the parse side runs after it with
/// nothing — so a parameter would reach only one of them. They must agree:
/// TSV export formats and TSV import parses, and a unit that flipped between
/// them would silently scale a copy/paste round trip by 180/π.
static ANGLES_IN_DEGREES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_angles_in_degrees(enabled: bool) {
    ANGLES_IN_DEGREES.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

pub fn angles_in_degrees() -> bool {
    ANGLES_IN_DEGREES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Holds the process-wide angle unit still for the duration of a test, and puts
/// it back to the default afterwards.
///
/// The unit is a global, so a test that flips it would otherwise race every
/// other test that formats or parses an angle. **Every angle test takes this
/// guard**, including the ones that want the default, because a lock only one
/// side holds serializes nothing.
#[cfg(test)]
pub(crate) struct AngleUnitGuard(
    /// Held, never read: the lock is released by dropping it, which is the
    /// whole point of the guard.
    #[allow(dead_code)]
    std::sync::MutexGuard<'static, ()>,
);

#[cfg(test)]
impl AngleUnitGuard {
    pub(crate) fn set(degrees: bool) -> Self {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        // A test that panicked mid-guard poisoned the lock but left nothing
        // broken behind it, since `Drop` still restored the unit.
        let guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        set_angles_in_degrees(degrees);
        Self(guard)
    }
}

#[cfg(test)]
impl Drop for AngleUnitGuard {
    fn drop(&mut self) {
        set_angles_in_degrees(true);
    }
}

/// The engine's options for Baboon's text: the unit the angle setting selects,
/// and an unset reference shown as nothing, as the field rows show it.
fn format_options(hex: bool) -> FormatOptions {
    FormatOptions {
        hex,
        angle_unit: if angles_in_degrees() { AngleUnit::Degrees } else { AngleUnit::Radians },
        unset_reference: "",
    }
}

/// Baboon's ways into a [`TagNameIndex`]: one [`GameId`]'s index, and Halo 5's.
pub trait TagNameIndexExt: Sized {
    /// Halo 5's own names. Its tags hold no group tag, so a scan asks this for
    /// every one of them; `None` when the definitions are missing.
    fn halo5() -> Option<&'static TagNameIndex>;

    /// This index with Halo 5's names taking precedence, for a source of Halo 5
    /// tags. A copy of this index when the definitions are missing.
    fn halo5_first(&self) -> Self;

    /// Loads the exact metadata index for one definition game.
    fn load_game(definitions_root: &Path, game: GameId) -> Result<Self>;
}

impl TagNameIndexExt for TagNameIndex {
    fn halo5() -> Option<&'static TagNameIndex> {
        static NAMES: std::sync::OnceLock<Option<TagNameIndex>> = std::sync::OnceLock::new();
        NAMES
            .get_or_init(|| {
                let root = crate::core::bundled::locate_definitions_root();
                TagNameIndex::load_game_folder(&root, HALO5_DEFINITIONS).ok()
            })
            .as_ref()
    }

    fn halo5_first(&self) -> Self {
        let mut index = TagNameIndex::halo5().cloned().unwrap_or_default();
        index.merge_missing(self.clone());
        index
    }

    fn load_game(definitions_root: &Path, game: GameId) -> Result<Self> {
        load_game_kept(definitions_root, game)
    }
}

#[cfg(test)]
thread_local! {
    /// How many times [`load_game_kept`] parsed a `_meta.json` on this thread (tests).
    static META_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`TagNameIndexExt::load_game`]: each game's index parsed once and kept,
/// served again while its `_meta.json` keeps its size and modification time
/// (TAG-LOAD W2). Level loads asked for it once per object definition, each
/// a read and JSON parse of the file (Halo 2's 03a_oldmombasa: 214 parses).
/// A failure is not kept: the next ask reads the file again.
fn load_game_kept(definitions_root: &Path, game: GameId) -> Result<TagNameIndex> {
    type Kept = std::collections::HashMap<(std::path::PathBuf, GameId), (Option<(u64, std::time::SystemTime)>, TagNameIndex)>;
    static KEPT: std::sync::OnceLock<std::sync::Mutex<Kept>> = std::sync::OnceLock::new();
    let meta = definitions_root.join(game.as_str()).join("_meta.json");
    let stamp = std::fs::metadata(&meta).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
    let key = (definitions_root.to_path_buf(), game);
    let kept = KEPT.get_or_init(Default::default);
    if let Some(stamp) = stamp
        && let Some((was, index)) = kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key)
        && *was == Some(stamp)
    {
        return Ok(index.clone());
    }
    #[cfg(test)]
    META_PARSES.set(META_PARSES.get() + 1);
    let index = TagNameIndex::load_game_folder(definitions_root, game.as_str()).map_err(meta_error)?;
    if stamp.is_some() {
        kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, (stamp, index.clone()));
    }
    Ok(index)
}

/// A [`MetaError`] spelled as Baboon has always reported it: the message names
/// the file and the cause is the error's source, so `{:#}` reads
/// `failed to read <path>: <io error>` once rather than repeating the cause the
/// engine's own `Display` already carries.
fn meta_error(error: MetaError) -> anyhow::Error {
    match error {
        MetaError::Read { path, error } => {
            anyhow::Error::new(error).context(format!("failed to read {}", path.display()))
        }
        MetaError::Parse { path, error } => {
            anyhow::Error::new(error).context(format!("failed to parse {}", path.display()))
        }
        MetaError::MissingTagIndex { path: Some(path) } => {
            anyhow::anyhow!("missing tag_index").context(format!("{} missing tag_index", path.display()))
        }
        MetaError::MissingTagIndex { path: None } => anyhow::anyhow!("missing tag_index"),
    }
}

/// Formats a field value for reports and read-only UI text, in the angle unit
/// the setting selects and with an unset reference shown as nothing.
///
/// `hex_mode` affects integer presentation only; references, strings, colors,
/// and compound values retain their established user-facing formats.
pub fn format_value(index: &TagNameIndex, value: &TagFieldData, hex_mode: bool) -> String {
    blam_tags::text::format_value(index, value, format_options(hex_mode))
}

/// Formats a four-character group tag with its definition name when known.
pub fn group_label(index: &TagNameIndex, group_tag: u32) -> String {
    index.group_label(group_tag)
}

/// `bytes` as space-separated uppercase hex pairs (`01 AB FF`). Drawn every
/// frame while a resource row is expanded, so it writes into one buffer
/// rather than a string per byte.
pub(crate) fn hex_bytes(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 3);
    for (index, byte) in bytes.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        let _ = write!(out, "{byte:02X}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::TagReferenceData;
    use std::fs;

    /// TAG-LOAD W2: a game's index is parsed once and served again while
    /// its `_meta.json` is unchanged; a changed file is read again (the
    /// control: the kept index would still name the old group). Prints the
    /// time of 200 asks for Halo 2's index, kept against parsed each time.
    #[test]
    fn a_games_name_index_is_kept_until_its_meta_changes() {
        let root = crate::core::test_kits::unique_temp_path("kept_name_index");
        let folder = root.join(GameId::Halo2.as_str());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("_meta.json"), r#"{"tag_index":{"weat":"weather_system"}}"#).unwrap();
        let weat = u32::from_be_bytes(*b"weat");
        let before = META_PARSES.get();
        for _ in 0..3 {
            let index = TagNameIndex::load_game(&root, GameId::Halo2).unwrap();
            assert_eq!(index.name_for(weat), Some("weather_system"));
        }
        assert_eq!(META_PARSES.get() - before, 1, "three asks, one parse");
        // A different size, so the stamp differs however coarse the clock.
        fs::write(folder.join("_meta.json"), r#"{"tag_index":{"weat":"weapon_attachment_x"}}"#).unwrap();
        let index = TagNameIndex::load_game(&root, GameId::Halo2).unwrap();
        assert_eq!(index.name_for(weat), Some("weapon_attachment_x"), "a changed _meta.json is read again");
        assert_eq!(META_PARSES.get() - before, 2);
        fs::remove_file(folder.join("_meta.json")).unwrap();
        assert!(TagNameIndex::load_game(&root, GameId::Halo2).is_err(), "a missing _meta.json is an error, not the kept index");
        fs::remove_dir_all(&root).unwrap();

        let definitions = crate::core::bundled::locate_definitions_root();
        if TagNameIndex::load_game(&definitions, GameId::Halo2).is_err() {
            return;
        }
        let time = |ask: &dyn Fn()| {
            let start = std::time::Instant::now();
            for _ in 0..200 {
                ask();
            }
            start.elapsed()
        };
        let kept = time(&|| drop(TagNameIndex::load_game(&definitions, GameId::Halo2).unwrap()));
        let parsed = time(&|| drop(TagNameIndex::load_game_folder(&definitions, GameId::Halo2.as_str()).unwrap()));
        println!("200 asks for Halo 2's names: kept {kept:?}, parsed each time {parsed:?}");
    }

    #[test]
    fn hex_bytes_are_spaced_uppercase_pairs() {
        assert_eq!(hex_bytes(&[]), "");
        assert_eq!(hex_bytes(&[0x01]), "01");
        assert_eq!(hex_bytes(&[0x01, 0xAB, 0xFF]), "01 AB FF");
    }

    /// Halo 5 reuses fourccs like `weat` for other groups. The first mapping
    /// wins and folders merge sorted, so a game after `halo5_guardians` is the
    /// one that would lose its name if Halo 5 merged in turn.
    #[test]
    fn halo5_only_fills_gaps_in_the_shared_index() {
        let root = crate::core::test_kits::unique_temp_path("halo5_shared_index");
        let meta = |game: &str, json: &str| {
            let folder = root.join(game);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("_meta.json"), json).unwrap();
        };
        meta("zz_game", r#"{"tag_index":{"weat":"weather_system"}}"#);
        meta(
            HALO5_DEFINITIONS,
            r#"{"tag_index":{"weat":"weapon_attachment","wpfz":"only_in_halo5"}}"#,
        );

        let index = TagNameIndex::load_from_definitions(&root);
        fs::remove_dir_all(&root).unwrap();

        let weat = u32::from_be_bytes(*b"weat");
        assert_eq!(index.name_for(weat), Some("weather_system"));
        assert_eq!(index.group_tag_for("only_in_halo5"), Some(u32::from_be_bytes(*b"wpfz")));
        assert_eq!(TagNameIndex::halo5().unwrap().name_for(weat), Some("weapon_attachment"));
    }

    #[test]
    fn loads_group_names_from_meta_json() {
        let root = crate::core::test_kits::unique_temp_dir("tag-name-meta");
        let game = root.join("halo_test");
        fs::create_dir_all(&game).unwrap();
        fs::write(
            game.join("_meta.json"),
            r#"{"tag_index":{"bipd":"biped","hlmt":"model"}}"#,
        )
        .unwrap();

        let index = TagNameIndex::load_from_definitions(&root);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(index.name_for(u32::from_be_bytes(*b"bipd")), Some("biped"));
        assert_eq!(
            index.group_tag_for("model"),
            Some(u32::from_be_bytes(*b"hlmt"))
        );
        assert_eq!(
            group_label(&index, u32::from_be_bytes(*b"bipd")),
            "bipd (biped)"
        );
    }

    #[test]
    fn empty_tag_references_format_blank() {
        let index = TagNameIndex::default();
        assert_eq!(
            format_value(
                &index,
                &TagFieldData::TagReference(TagReferenceData {
                    group_tag_and_name: None
                }),
                false
            ),
            ""
        );
        assert_eq!(
            format_value(
                &index,
                &TagFieldData::TagReference(TagReferenceData {
                    group_tag_and_name: Some((u32::from_be_bytes(*b"bitm"), "\0".to_owned()))
                }),
                false
            ),
            ""
        );
    }

    /// The extension a tag reference is typed with has to resolve to a group tag,
    /// and that used to come from a hand-written table in the value parser — which
    /// had no `render_method_definition`, so committing a shader's definition was
    /// refused as an unknown group and the row changed nothing. The answer now
    /// comes from one game's metadata, which fixes both problems: it covers every
    /// group that game has, and it covers no group that game does not have.
    #[test]
    fn reference_extensions_resolve_from_the_games_own_metadata() {
        use crate::core::game::GameId;
        for (extension, fourcc, game) in [
            // The one that used to be refused: Halo 2 owns `stem`, the later games
            // own `rmdf`, and the merged table could only ever give one of them.
            ("render_method_definition", b"rmdf", GameId::Halo3),
            ("shader_template", b"stem", GameId::Halo2),
            // And the same extension meaning different groups, which is the
            // finding: one answer for all games cannot be right for most of them.
            ("shader", b"shad", GameId::Halo2),
            ("shader", b"rmsh", GameId::Halo3),
            ("shader", b"shdr", GameId::HaloCe),
            ("model", b"hlmt", GameId::Halo3),
            ("model", b"mode", GameId::HaloCe),
            ("light_volume", b"MGS2", GameId::Halo2),
            ("light_volume", b"mgs2", GameId::HaloCe),
        ] {
            let parsed = crate::core::document::value::parse_tag_reference_in_game(
                &format!("shaders\\example.{extension}"),
                Some(game),
            )
            .unwrap_or_else(|error| panic!("{extension} in {game}: {error}"));
            assert_eq!(
                parsed.group_tag_and_name,
                Some((u32::from_be_bytes(*fourcc), "shaders\\example".to_owned())),
                "{extension} is not resolved from {game}'s own metadata"
            );
        }
    }

    /// An extension that this game has no group for is refused, not borrowed from
    /// whichever game's `_meta.json` was read first. Typing `x.shader_template` in
    /// a Halo 3 tag used to write `stem` into it — a group Halo 3 cannot load —
    /// because the merged table knew it from Halo 2.
    #[test]
    fn an_extension_from_another_game_is_refused_rather_than_borrowed() {
        let refused = crate::core::document::value::parse_tag_reference_in_game(
            "shaders\\example.shader_template",
            Some(crate::core::game::GameId::Halo3),
        );
        // Only the curated no-game table can answer, and it has no such entry —
        // so the honest result is a refusal that says what is unknown.
        assert_eq!(
            refused.err().as_deref(),
            Some("unknown tag group \"shader_template\""),
            "a Halo 2 group was resolved for a Halo 3 tag"
        );
        // The same when the no-game table does know the name: a game that lacks
        // the group refuses it rather than borrowing another game's.
        use crate::core::game::GameId;
        assert!(
            crate::core::document::value::extension_to_group_tag("shader_terrain").is_some(),
            "the no-game table no longer has the name, so this tests nothing"
        );
        assert_eq!(
            crate::core::document::value::parse_tag_reference_in_game("levels\\x.shader_terrain", Some(GameId::HaloCe))
                .err()
                .as_deref(),
            Some("unknown tag group \"shader_terrain\""),
            "Halo CE borrowed another game's shader_terrain group"
        );
        // A FOURCC spelled as the extension, likewise: only a group the game has.
        assert!(crate::core::document::value::parse_tag_reference_in_game("levels\\x.rmtr", Some(GameId::HaloCe)).is_err());
        assert!(crate::core::document::value::parse_tag_reference_in_game("levels\\x.rmtr", Some(GameId::HaloReach)).is_ok());
    }
}
