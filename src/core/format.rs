//! Human-readable formatting for tag groups, fields, and schema-backed values.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use crate::core::game::GameId;
use blam_tags::{StringIdData, TagFieldData, TagReferenceData, format_group_tag, parse_group_tag};
use serde_json::Value;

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

/// A stored angle in the unit currently selected, for the summary formatters
/// here. The editor's own text goes through `foundation::fmt_angle`, which
/// additionally rounds degrees to Guerilla's six significant digits so a value
/// typed back is stable; nothing is typed back through this one.
fn shown_angle(radians: f32) -> f32 {
    if angles_in_degrees() {
        radians.to_degrees()
    } else {
        radians
    }
}

/// The `definitions/` folder of Halo 5 Guardians, which is viewable but has no
/// [`GameId`]: its tags carry no kit to detect, and nothing launches or builds them.
pub const HALO5_DEFINITIONS: &str = "halo5_guardians";

#[derive(Clone, Debug, Default)]
/// Bidirectional group-tag/name lookup assembled from definition metadata.
/// Merging keeps the first observed mapping so the default cross-game index is
/// deterministic even when several games define the same group tag.
pub struct TagNameIndex {
    name_for_group_tag: BTreeMap<u32, String>,
    group_tag_for_name: BTreeMap<String, u32>,
}

impl TagNameIndex {
    /// Builds a best-effort cross-game index, skipping unreadable game folders.
    pub fn load_from_definitions(definitions_root: &Path) -> Self {
        let mut index = TagNameIndex::default();
        let Ok(games) = std::fs::read_dir(definitions_root) else {
            return index;
        };

        let mut games: Vec<_> = games.flatten().collect();
        games.sort_by_key(|game| game.file_name());
        for game in games {
            let Ok(file_type) = game.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            if game.file_name() == HALO5_DEFINITIONS {
                continue;
            }
            let meta_path = game.path().join("_meta.json");
            if let Ok(game_index) = TagNameIndex::load_meta(&meta_path) {
                index.merge_missing(game_index);
            }
        }
        // Halo 5 means something else by `weat`, `cmps` and `hsc*`, so it only
        // fills the gaps the others leave; its own sources use `halo5_first`.
        let halo5 = definitions_root.join(HALO5_DEFINITIONS).join("_meta.json");
        if let Ok(game_index) = TagNameIndex::load_meta(&halo5) {
            index.merge_missing(game_index);
        }
        index
    }

    /// Halo 5's own names. Its tags hold no group tag, so a scan asks this for
    /// every one of them; `None` when the definitions are missing.
    pub fn halo5() -> Option<&'static TagNameIndex> {
        static NAMES: std::sync::OnceLock<Option<TagNameIndex>> = std::sync::OnceLock::new();
        NAMES
            .get_or_init(|| {
                let root = crate::core::bundled::locate_definitions_root();
                TagNameIndex::load_meta(&root.join(HALO5_DEFINITIONS).join("_meta.json")).ok()
            })
            .as_ref()
    }

    /// This index with Halo 5's names taking precedence, for a source of Halo 5
    /// tags. A copy of this index when the definitions are missing.
    pub fn halo5_first(&self) -> Self {
        let mut index = TagNameIndex::halo5().cloned().unwrap_or_default();
        index.merge_missing(self.clone());
        index
    }

    /// Loads the exact metadata index for one definition game.
    pub fn load_game(definitions_root: &Path, game: GameId) -> Result<Self> {
        TagNameIndex::load_meta(&definitions_root.join(game.as_str()).join("_meta.json"))
    }

    /// Loads one `_meta.json`, retaining path context in parse errors.
    pub fn load_meta(meta_path: &Path) -> Result<Self> {
        let bytes = std::fs::read(meta_path)
            .with_context(|| format!("failed to read {}", meta_path.display()))?;
        let value: Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("failed to parse {}", meta_path.display()))?;
        Self::from_meta_value(&value)
            .with_context(|| format!("{} missing tag_index", meta_path.display()))
    }

    /// Parse a `_meta.json` document (already deserialized) into an index.
    fn from_meta_value(value: &Value) -> Result<Self> {
        let map = value
            .get("tag_index")
            .and_then(|v| v.as_object())
            .context("missing tag_index")?;
        let mut index = TagNameIndex::default();
        for (group_tag_str, name_value) in map {
            let Some(name) = name_value.as_str() else {
                continue;
            };
            let Some(group_tag) = parse_group_tag(group_tag_str) else {
                continue;
            };
            index.name_for_group_tag.insert(group_tag, name.to_owned());
            index.group_tag_for_name.insert(name.to_owned(), group_tag);
        }
        Ok(index)
    }

    /// Returns the definition name without inventing a fallback label.
    pub fn name_for(&self, group_tag: u32) -> Option<&str> {
        self.name_for_group_tag.get(&group_tag).map(String::as_str)
    }

    pub fn group_tag_for(&self, name: &str) -> Option<u32> {
        self.group_tag_for_name.get(name).copied()
    }

    /// Adds only unknown mappings, preserving the receiver's precedence.
    pub fn merge_missing(&mut self, other: TagNameIndex) {
        for (group_tag, name) in other.name_for_group_tag {
            self.name_for_group_tag
                .entry(group_tag)
                .or_insert_with(|| name.clone());
            self.group_tag_for_name.entry(name).or_insert(group_tag);
        }
    }
}

/// Formats a field value for reports and read-only UI text.
///
/// `hex_mode` affects integer presentation only; references, strings, colors,
/// and compound values retain their established user-facing formats.
pub fn format_value(index: &TagNameIndex, value: &TagFieldData, hex_mode: bool) -> String {
    let mut s = String::new();
    write_value(index, &mut s, value, hex_mode);
    s
}

fn write_value(index: &TagNameIndex, out: &mut String, value: &TagFieldData, hex: bool) {
    use std::fmt::Write;
    match value {
        TagFieldData::String(s) | TagFieldData::LongString(s) => {
            write!(out, "\"{}\"", s).unwrap();
        }

        TagFieldData::StringId(s) | TagFieldData::OldStringId(s) => write_string_id(out, s),
        TagFieldData::TagReference(r) => write_tag_reference(index, out, r),
        TagFieldData::Data(d) => write!(out, "data [{} bytes]", d.len()).unwrap(),
        TagFieldData::ApiInterop(i) => match (i.descriptor(), i.address(), i.definition_address()) {
            (Some(d), Some(a), Some(da)) => write!(
                out,
                "api_interop {{ descriptor=0x{d:08X}, address=0x{a:08X}, definition_address=0x{da:08X} }}"
            )
            .unwrap(),
            _ => write!(out, "api_interop [{} bytes]", i.raw.len()).unwrap(),
        },

        TagFieldData::CharInteger(v) => write_int(out, *v as i128, *v as u8 as u128, 2, hex),
        TagFieldData::ShortInteger(v) => write_int(out, *v as i128, *v as u16 as u128, 4, hex),
        TagFieldData::LongInteger(v) => write_int(out, *v as i128, *v as u32 as u128, 8, hex),
        TagFieldData::Int64Integer(v) => write_int(out, *v as i128, *v as u64 as u128, 16, hex),
        TagFieldData::ByteInteger(v) => write_int(out, *v as i128, *v as u128, 2, hex),
        TagFieldData::WordInteger(v) => write_int(out, *v as i128, *v as u128, 4, hex),
        TagFieldData::DwordInteger(v) => write_int(out, *v as i128, *v as u128, 8, hex),
        TagFieldData::QwordInteger(v) => write_int(out, *v as i128, *v as u128, 16, hex),
        TagFieldData::Tag(v) => write_tag_value(out, *v),

        TagFieldData::CharEnum { value, name } => write_enum(out, *value as i64, name.as_deref()),
        TagFieldData::ShortEnum { value, name } => write_enum(out, *value as i64, name.as_deref()),
        TagFieldData::LongEnum { value, name } => write_enum(out, *value as i64, name.as_deref()),

        TagFieldData::ByteFlags { value, names } => write_flags(out, *value as u64, names, 2),
        TagFieldData::WordFlags { value, names } => write_flags(out, *value as u64, names, 4),
        TagFieldData::LongFlags { value, names } => {
            write_flags(out, *value as u32 as u64, names, 8)
        }

        TagFieldData::ByteBlockFlags(v) => write!(out, "0x{v:02X}").unwrap(),
        TagFieldData::WordBlockFlags(v) => write!(out, "0x{v:04X}").unwrap(),
        TagFieldData::LongBlockFlags(v) => write!(out, "0x{:08X}", *v as u32).unwrap(),

        TagFieldData::CharBlockIndex(v) | TagFieldData::CustomCharBlockIndex(v) => {
            write_block_index(out, *v as i64)
        }
        TagFieldData::ShortBlockIndex(v) | TagFieldData::CustomShortBlockIndex(v) => {
            write_block_index(out, *v as i64)
        }
        TagFieldData::LongBlockIndex(v) | TagFieldData::CustomLongBlockIndex(v) => {
            write_block_index(out, *v as i64)
        }

        // Both units, ordered so the selected one leads. This is the read-only
        // summary formatter — nothing is typed back through it — so it can
        // afford to show the conversion rather than choose between the two.
        TagFieldData::Angle(v) => {
            if angles_in_degrees() {
                write!(out, "{:.2} deg ({v:.4} rad)", v.to_degrees()).unwrap()
            } else {
                write!(out, "{v:.4} rad ({:.2} deg)", v.to_degrees()).unwrap()
            }
        }
        TagFieldData::Real(v) | TagFieldData::RealSlider(v) | TagFieldData::RealFraction(v) => {
            write!(out, "{v}").unwrap()
        }

        TagFieldData::Point2d(p) => write!(out, "{}, {}", p.x, p.y).unwrap(),
        TagFieldData::Rectangle2d(r) => {
            write!(out, "{}, {}, {}, {}", r.top, r.left, r.bottom, r.right).unwrap()
        }
        TagFieldData::RealPoint2d(p) => write!(out, "x={}, y={}", p.x, p.y).unwrap(),
        TagFieldData::RealPoint3d(p) => write!(out, "x={}, y={}, z={}", p.x, p.y, p.z).unwrap(),
        TagFieldData::RealVector2d(v) => write!(out, "i={}, j={}", v.i, v.j).unwrap(),
        TagFieldData::RealVector3d(v) => write!(out, "i={}, j={}, k={}", v.i, v.j, v.k).unwrap(),
        TagFieldData::RealQuaternion(q) => {
            write!(out, "i={}, j={}, k={}, w={}", q.i, q.j, q.k, q.w).unwrap()
        }
        // Euler angles hold radians like every other angle type, so they follow
        // the same unit rather than always printing what is stored.
        TagFieldData::RealEulerAngles2d(e) => write!(
            out,
            "yaw={}, pitch={}",
            shown_angle(e.yaw),
            shown_angle(e.pitch)
        )
        .unwrap(),
        TagFieldData::RealEulerAngles3d(e) => write!(
            out,
            "yaw={}, pitch={}, roll={}",
            shown_angle(e.yaw),
            shown_angle(e.pitch),
            shown_angle(e.roll)
        )
        .unwrap(),
        TagFieldData::RealPlane2d(p) => write!(out, "i={}, j={}, d={}", p.i, p.j, p.d).unwrap(),
        TagFieldData::RealPlane3d(p) => {
            write!(out, "i={}, j={}, k={}, d={}", p.i, p.j, p.k, p.d).unwrap()
        }

        TagFieldData::RgbColor(c) => write!(out, "0x{:08X}", c.0).unwrap(),
        TagFieldData::ArgbColor(c) => write!(out, "0x{:08X}", c.0).unwrap(),
        TagFieldData::RealRgbColor(c) => {
            write!(out, "r={}, g={}, b={}", c.red, c.green, c.blue).unwrap()
        }
        TagFieldData::RealArgbColor(c) => {
            write!(out, "a={}, r={}, g={}, b={}", c.alpha, c.red, c.green, c.blue).unwrap()
        }
        TagFieldData::RealHsvColor(c) => {
            write!(out, "h={}, s={}, v={}", c.hue, c.saturation, c.value).unwrap()
        }
        TagFieldData::RealAhsvColor(c) => {
            write!(out, "a={}, h={}, s={}, v={}", c.alpha, c.hue, c.saturation, c.value)
                .unwrap()
        }

        TagFieldData::ShortIntegerBounds(b) => write!(out, "{}..{}", b.lower, b.upper).unwrap(),
        TagFieldData::AngleBounds(b) => write!(
            out,
            "{}..{}",
            shown_angle(b.lower),
            shown_angle(b.upper)
        )
        .unwrap(),
        TagFieldData::RealBounds(b) | TagFieldData::FractionBounds(b) => {
            write!(out, "{}..{}", b.lower, b.upper).unwrap()
        }

        TagFieldData::Custom(d) => write!(out, "custom [{} bytes]", d.len()).unwrap(),
    }
}

/// Formats a four-character group tag with its definition name when known.
pub fn group_label(index: &TagNameIndex, group_tag: u32) -> String {
    match index.name_for(group_tag) {
        Some(name) => format!("{} ({})", format_group_tag(group_tag), name),
        None => format_group_tag(group_tag),
    }
}

/// A `tag` field's value as it is typed back: `NONE` for -1, nothing for
/// 0, the four characters when they are all printable, and the hex value
/// otherwise, so every value survives a round trip through its edit box.
pub(crate) fn write_tag_value(out: &mut String, value: u32) {
    use std::fmt::Write;
    match value {
        u32::MAX => out.push_str("NONE"),
        0 => {}
        _ if value.to_be_bytes().iter().all(|byte| (0x20..=0x7E).contains(byte)) => {
            out.push_str(&format_group_tag(value));
        }
        _ => write!(out, "0x{value:08X}").unwrap(),
    }
}

fn write_string_id(out: &mut String, s: &StringIdData) {
    use std::fmt::Write;
    if s.string.is_empty() {
        out.push_str("NONE");
    } else {
        write!(out, "\"{}\"", s.string).unwrap();
    }
}

fn write_tag_reference(index: &TagNameIndex, out: &mut String, r: &TagReferenceData) {
    use std::fmt::Write;
    let Some((group_tag, raw_path)) = &r.group_tag_and_name else {
        return;
    };
    // On-disk paths are null-terminated; drop the trailing NUL for display.
    let path = raw_path.trim_end_matches('\u{0}');
    if path.trim().is_empty() {
        return;
    }
    match index.name_for(*group_tag) {
        Some(name) => write!(out, "{path}.{name}").unwrap(),
        None => write!(out, "{}:{path}", format_group_tag(*group_tag)).unwrap(),
    }
}

fn write_int(out: &mut String, signed: i128, hex_value: u128, width: usize, hex: bool) {
    use std::fmt::Write;
    if hex {
        write!(out, "0x{hex_value:0width$X}").unwrap();
    } else {
        write!(out, "{signed}").unwrap();
    }
}

fn write_enum(out: &mut String, value: i64, name: Option<&str>) {
    use std::fmt::Write;
    match name {
        Some(name) => write!(out, "{value} ({name})").unwrap(),
        None => write!(out, "{value}").unwrap(),
    }
}

fn write_flags(out: &mut String, value: u64, names: &[(u32, String)], hex_width: usize) {
    use std::fmt::Write;
    if names.is_empty() {
        write!(out, "0x{value:0hex_width$X} (none set)").unwrap();
    } else {
        let joined = names
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        write!(out, "0x{value:0hex_width$X} [{joined}]").unwrap();
    }
}

fn write_block_index(out: &mut String, value: i64) {
    use std::fmt::Write;
    if value == -1 {
        out.push_str("NONE");
    } else {
        write!(out, "{value}").unwrap();
    }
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
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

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
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("blam_tag_gui_meta_{stamp}"));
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
