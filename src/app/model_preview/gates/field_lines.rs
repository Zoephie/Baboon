//! The streaming `Debug` splitter: a line per top-level field, each field's
//! text hashed as it streams so a large preview never sits in memory whole.

use super::*;

/// A rename's names, new to old, from `BABOON_GATE_RENAMED`
/// (`New=Old,New2=Old2`): the snapshots write each new type or variant name
/// back as its old one, so a rename is checked against the baselines it
/// already had rather than blessed. `Debug` writes a name in one piece, and
/// only a whole piece is mapped.
type Renamed = std::collections::HashMap<String, String>;

fn renamed_from_env() -> &'static Renamed {
    static RENAMED: std::sync::OnceLock<Renamed> = std::sync::OnceLock::new();
    RENAMED.get_or_init(|| {
        let map = std::env::var("BABOON_GATE_RENAMED").unwrap_or_default();
        map.split(',')
            .filter_map(|pair| pair.split_once('='))
            .map(|(new, old)| (new.trim().to_owned(), old.trim().to_owned()))
            .collect()
    })
}

/// `piece` as the baselines knew it: its old name if it is a renamed one.
fn as_before<'a>(renamed: &'a Renamed, piece: &'a str) -> &'a str {
    renamed.get(piece).map_or(piece, String::as_str)
}

/// The fields, by struct and field name, whose numbers come from a counter
/// every load in the process shares rather than from what was loaded: a
/// load's id (`SimClock::load`, a `ModelPreviewData::geometry_id`) and a
/// Halo 4 effect material's (`H4EffectMaterial::id`). What one stands at
/// depends on what loaded before it, in this gate, an earlier gate or a
/// test running beside it, so a snapshot writes [`CountedIds`]' order for
/// it instead.
const COUNTED: [(&str, &str); 2] = [("SimClock", "load"), ("H4EffectMaterial", "id")];

/// Each [`COUNTED`] number in one value's `Debug`, written as the order it
/// was first seen in, from 0: which of them are the same stays checked, not
/// where the counter stood. Read by the pieces a derived compact `Debug`
/// writes (a struct's name, ` { `, a field's name, `: `, its digits).
#[derive(Default)]
struct CountedIds {
    /// For each struct open around the piece, innermost last, its place in
    /// [`COUNTED`] if it has one.
    structs: Vec<Option<usize>>,
    /// The piece before this one, kept only while it could be a struct's
    /// name or a field's place.
    previous: String,
    /// The innermost struct's counted field was just named, and then its `: `.
    named: bool,
    colon: bool,
    /// Each number seen, and its order.
    seen: std::collections::HashMap<u64, usize>,
}

impl CountedIds {
    /// `piece`, a counted field's number written as its order.
    fn piece<'a>(&mut self, piece: &'a str) -> std::borrow::Cow<'a, str> {
        use std::borrow::Cow;
        let (named, colon) = (self.named, self.colon);
        self.named = false;
        self.colon = false;
        let mut out = Cow::Borrowed(piece);
        match piece {
            " { " => {
                let counted = COUNTED.iter().position(|(name, _)| *name == self.previous);
                self.structs.push(counted);
            }
            " }" => {
                self.structs.pop();
            }
            ": " => self.colon = named,
            _ if colon && !piece.is_empty() && piece.bytes().all(|byte| byte.is_ascii_digit()) => {
                if let Ok(id) = piece.parse::<u64>() {
                    let next = self.seen.len();
                    out = Cow::Owned(self.seen.entry(id).or_insert(next).to_string());
                }
            }
            _ => {
                let field = self.structs.last().copied().flatten().map(|at| COUNTED[at].1);
                self.named = field == Some(piece) && matches!(self.previous.as_str(), " { " | ", ");
            }
        }
        self.previous.clear();
        // A name or a field's place is all that is read back, so only those
        // are kept: a long piece (a string's text) never is.
        if piece.len() <= 64 {
            self.previous.push_str(piece);
        }
        out
    }
}

/// `value`'s `Debug` text, with any renamed name written as before and each
/// counted id as its order ([`CountedIds`]).
pub(super) fn debug_text(value: &dyn std::fmt::Debug) -> String {
    struct Text<'a>(String, &'a Renamed, CountedIds);
    impl std::fmt::Write for Text<'_> {
        fn write_str(&mut self, piece: &str) -> std::fmt::Result {
            let piece = self.2.piece(piece);
            self.0.push_str(as_before(self.1, &piece));
            Ok(())
        }
    }
    let mut text = Text(String::new(), renamed_from_env(), CountedIds::default());
    let _ = write!(text, "{value:?}");
    text.0
}

/// FNV-1a's 64-bit offset basis: the hash of nothing.
pub(in crate::app::model_preview) const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a's 64-bit prime.
pub(in crate::app::model_preview) const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// One byte into an FNV-1a hash.
pub(in crate::app::model_preview) fn fnv_step(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
}

/// FNV-1a, so a baseline means the same under any toolchain.
pub(in crate::app::model_preview) fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(FNV_OFFSET, |hash, byte| fnv_step(hash, *byte))
}

/// One line for a value: its name, the length of its `Debug` text and that
/// text's hash.
pub(super) fn line(out: &mut String, name: &str, text: &str) {
    let _ = writeln!(out, "{name} {} {:016x}", text.len(), fnv1a(text.as_bytes()));
}

/// Hashes a struct's compact `Debug` as it is written, a line per top-level
/// field, so a difference names the field it is in without the whole text
/// ever being held (a Halo 4 object's particles run to gigabytes). Fields are
/// found by bracket depth, outside quoted text, and only in a braced struct:
/// anything else (a tuple struct, a map) is one line under the prefix.
struct FieldLines<'a> {
    /// The lines written so far.
    out: String,
    /// The names to write as they were.
    renamed: &'a Renamed,
    /// The counted ids to write as their order.
    counted: CountedIds,
    prefix: String,
    /// The fields whose own fields are lined up as though they were this
    /// struct's ([`field_lines_grouped`]), and the one being streamed.
    groups: &'a [&'a str],
    group: Option<Box<GroupLines<'a>>>,
    /// The field being hashed: its name, length and hash so far.
    field: Option<(String, usize, u64)>,
    /// Brackets open, counting the struct's own.
    depth: usize,
    quoted: bool,
    escaped: bool,
    /// At the struct's own level, a field's name as it is read, up to `: `.
    naming: Option<String>,
    /// The value opened with `{` after a type's name, so is a struct with
    /// named fields (a bare map opens with `{` too).
    braced: bool,
    /// What came before the value's first bracket.
    named: String,
    /// Every byte, for a value that is not a braced struct.
    whole: (usize, u64),
    /// Whether any field's line was written.
    split: bool,
}

/// A group field's own fields, split as they stream through its holder: the
/// last three bytes held back, which end it ` },` (or ` }` and the holder's
/// own ` }` for its last field).
struct GroupLines<'a> {
    lines: FieldLines<'a>,
    held: std::collections::VecDeque<u8>,
}

impl FieldLines<'_> {
    /// The field's line; a group's, its fields' lines, its closing ` }`
    /// read as the `,` that follows a field of the holder, or for the
    /// holder's `last` field left as it was.
    fn finish_field(&mut self, last: bool) {
        let field = self.field.take();
        if let Some(group) = self.group.take() {
            let GroupLines { mut lines, held } = *group;
            let held: Vec<u8> = held.into();
            let ending: &[u8] = match held.as_slice() {
                [b' ', b'}', b','] if !last => b",",
                // Its ` }`, then the holder's.
                [rest @ .., b' ', b'}'] if last => rest,
                other => other,
            };
            ending.iter().for_each(|byte| lines.step(*byte));
            self.out.push_str(&lines.close());
            self.split = true;
        } else if let Some((name, length, hash)) = field {
            let _ = writeln!(self.out, "{}.{name} {length} {hash:016x}", self.prefix);
            self.split = true;
        }
    }

    /// The lines: the last field's written, or the whole value's if it had none.
    fn close(mut self) -> String {
        self.finish_field(true);
        if !self.split {
            let (length, hash) = self.whole;
            let _ = writeln!(self.out, "{} {length} {hash:016x}", self.prefix);
        }
        self.out
    }

    fn step(&mut self, byte: u8) {
        let (length, hash) = &mut self.whole;
        *length += 1;
        *hash = fnv_step(*hash, byte);
        if let Some(name) = &mut self.naming {
            if byte == b' ' && name.ends_with(':') {
                name.pop();
                let name = self.naming.take().unwrap_or_default().trim().to_owned();
                self.finish_field(false);
                if self.depth == 1 && self.groups.contains(&name.as_str()) {
                    let prefix = format!("{}.{name}", self.prefix);
                    self.group = Some(Box::new(GroupLines {
                        lines: FieldLines::new(prefix, self.renamed, &[]),
                        held: std::collections::VecDeque::new(),
                    }));
                }
                self.field = Some((name, 0, FNV_OFFSET));
            } else {
                name.push(char::from(byte));
            }
            return;
        }
        if let Some((_, length, hash)) = &mut self.field {
            *length += 1;
            *hash = fnv_step(*hash, byte);
        }
        if let Some(group) = &mut self.group {
            group.held.push_back(byte);
            if group.held.len() > 3 {
                let byte = group.held.pop_front().unwrap_or_default();
                group.lines.step(byte);
            }
        }
        if self.quoted {
            match byte {
                _ if self.escaped => self.escaped = false,
                b'\\' => self.escaped = true,
                b'"' => self.quoted = false,
                _ => {}
            }
            return;
        }
        if self.depth == 0 && self.named.len() < 128 && !matches!(byte, b'{' | b'[' | b'(') {
            self.named.push(char::from(byte));
        }
        match byte {
            b'"' => self.quoted = true,
            b'{' | b'[' | b'(' => {
                self.depth += 1;
                let name = self.named.trim();
                let struct_name =
                    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
                if self.depth == 1 && byte == b'{' && struct_name {
                    self.braced = true;
                    self.naming = Some(String::new());
                }
            }
            b'}' | b']' | b')' => self.depth = self.depth.saturating_sub(1),
            b',' if self.depth == 1 && self.braced => self.naming = Some(String::new()),
            _ => {}
        }
    }
}

impl std::fmt::Write for FieldLines<'_> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        let piece = self.counted.piece(text);
        as_before(self.renamed, &piece)
            .bytes()
            .for_each(|byte| self.step(byte));
        Ok(())
    }
}

impl<'a> FieldLines<'a> {
    fn new(prefix: String, renamed: &'a Renamed, groups: &'a [&'a str]) -> Self {
        FieldLines {
            out: String::new(),
            renamed,
            counted: CountedIds::default(),
            prefix,
            groups,
            group: None,
            field: None,
            depth: 0,
            quoted: false,
            escaped: false,
            naming: None,
            braced: false,
            named: String::new(),
            whole: (0, FNV_OFFSET),
            split: false,
        }
    }
}

/// A line per top-level field of `value`'s `Debug`.
pub(in crate::app::model_preview) fn field_lines(
    out: &mut String,
    prefix: &str,
    value: &impl std::fmt::Debug,
) {
    field_lines_renamed(out, prefix, value, renamed_from_env());
}

fn field_lines_renamed(
    out: &mut String,
    prefix: &str,
    value: &dyn std::fmt::Debug,
    renamed: &Renamed,
) {
    field_lines_split(out, prefix, value, renamed, &[]);
}

/// [`field_lines`], but each field named in `groups` gets a line per field
/// of its own, named `prefix.group.field`, read as though they were the
/// holder's own (as the preview's were before they were grouped): one pass
/// over `value`'s `Debug`, so a large group is never formatted twice.
pub(super) fn field_lines_grouped(
    out: &mut String,
    prefix: &str,
    value: &dyn std::fmt::Debug,
    groups: &[&str],
) {
    field_lines_split(out, prefix, value, renamed_from_env(), groups);
}

fn field_lines_split(
    out: &mut String,
    prefix: &str,
    value: &dyn std::fmt::Debug,
    renamed: &Renamed,
    groups: &[&str],
) {
    let mut lines = FieldLines::new(prefix.to_owned(), renamed, groups);
    let _ = write!(lines, "{value:?}");
    out.push_str(&lines.close());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_lines_name_each_top_level_field() {
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct Inner {
            deep: u8,
        }
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct Outer {
            first: Vec<u8>,
            quoted: &'static str,
            second: Inner,
        }
        let outer = |deep| Outer {
            first: vec![1, 2],
            quoted: "a \\\"}, fake: {",
            second: Inner { deep },
        };
        let mut out = String::new();
        field_lines(&mut out, "p", &outer(3));
        let names: Vec<_> = out
            .lines()
            .map(|row| row.split(' ').next().unwrap())
            .collect();
        assert_eq!(names, ["p.first", "p.quoted", "p.second"], "{out}");
        let mut changed = String::new();
        field_lines(&mut changed, "p", &outer(4));
        assert_eq!(
            out.lines().take(2).collect::<Vec<_>>(),
            changed.lines().take(2).collect::<Vec<_>>(),
            "untouched fields keep their lines"
        );
        assert_ne!(
            out.lines().nth(2),
            changed.lines().nth(2),
            "a nested change moves its field's line"
        );
        // A tuple struct or a bare map is one line under the prefix.
        #[derive(Debug)]
        struct Wrapped(
            #[allow(dead_code, reason = "read through Debug")] std::collections::BTreeMap<u8, u8>,
        );
        let wrapped = Wrapped([(1, 2)].into());
        let map = std::collections::BTreeMap::from([(3, 4)]);
        for value in [&wrapped as &dyn std::fmt::Debug, &map] {
            let mut out = String::new();
            field_lines(&mut out, "w", &value);
            assert_eq!(out.lines().count(), 1, "{out}");
            assert!(out.starts_with("w "), "{out}");
        }
    }

    /// Under a rename's map, a renamed type nested in a field hashes as its
    /// old name's did; without the map, the new name shows.
    #[test]
    fn a_renamed_type_hashes_as_its_old_name_under_the_map() {
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct Image {
            width: u8,
        }
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct H2Image {
            width: u8,
        }
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct Holder<T> {
            image: T,
            label: &'static str,
        }
        let renamed: Renamed = [("Image".to_owned(), "H2Image".to_owned())].into();
        let lines = |value: &dyn std::fmt::Debug, renamed: &Renamed| {
            let mut out = String::new();
            field_lines_renamed(&mut out, "p", value, renamed);
            out
        };
        let old = lines(
            &Holder {
                image: H2Image { width: 4 },
                label: "Images",
            },
            &Renamed::new(),
        );
        let new = Holder {
            image: Image { width: 4 },
            label: "Images",
        };
        assert_ne!(
            lines(&new, &Renamed::new()),
            old,
            "without the map the new name shows"
        );
        assert_eq!(
            lines(&new, &renamed),
            old,
            "under the map it reads as before"
        );
    }

    /// WP20a-S1-02: a group's fields line up as the holder's own, in one
    /// pass: each takes the `,` the holder's field would, and the last
    /// field's group keeps its closing as the holder's last field does.
    #[test]
    fn a_groups_fields_line_up_as_the_holders_own() {
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct Group {
            x: u8,
            y: u8,
        }
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct Holder {
            a: u8,
            g: Group,
            b: u8,
        }
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct LastHolder {
            a: u8,
            g: Group,
        }
        let expected = |fields: &[(&str, &str)]| {
            let mut out = String::new();
            for (name, text) in fields {
                line(&mut out, name, text);
            }
            out
        };
        let mut out = String::new();
        let holder = Holder { a: 1, g: Group { x: 2, y: 3 }, b: 4 };
        field_lines_grouped(&mut out, "p", &holder, &["g"]);
        assert_eq!(
            out,
            expected(&[("p.a", "1,"), ("p.g.x", "2,"), ("p.g.y", "3,"), ("p.b", "4 }")])
        );
        let mut out = String::new();
        let last = LastHolder { a: 1, g: Group { x: 2, y: 3 } };
        field_lines_grouped(&mut out, "p", &last, &["g"]);
        assert_eq!(out, expected(&[("p.a", "1,"), ("p.g.x", "2,"), ("p.g.y", "3 }")]));
    }

    /// A counted id is written as the order it was first seen in, so a
    /// snapshot does not move with what loaded before it; which ids are the
    /// same still counts, and an id field of any other struct is kept.
    #[test]
    fn counted_ids_are_written_as_their_order() {
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct H4EffectMaterial {
            id: u64,
            blend: u8,
        }
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct SimClock {
            last: Option<f32>,
            load: u64,
        }
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct Particle {
            id: u64,
        }
        #[derive(Debug)]
        #[allow(dead_code, reason = "read through Debug")]
        struct Held {
            materials: Vec<H4EffectMaterial>,
            clock: SimClock,
            particle: Particle,
        }
        let held = |ids: [u64; 3], load, particle| Held {
            materials: ids.map(|id| H4EffectMaterial { id, blend: 1 }).into(),
            clock: SimClock { last: Some(0.5), load },
            particle: Particle { id: particle },
        };
        let lines = |value: &Held| {
            let mut out = String::new();
            field_lines(&mut out, "p", value);
            (out, debug_text(value))
        };
        assert_eq!(
            lines(&held([40, 41, 40], 7, 3)),
            lines(&held([90, 95, 90], 1234, 3)),
            "the same ids, the counter elsewhere"
        );
        assert_ne!(
            lines(&held([40, 41, 40], 7, 3)),
            lines(&held([40, 41, 41], 7, 3)),
            "two materials that shared an id no longer do"
        );
        assert_ne!(
            lines(&held([40, 41, 40], 7, 3)),
            lines(&held([40, 41, 40], 7, 4)),
            "another struct's id is what it says"
        );
        assert!(
            debug_text(&held([40, 41, 40], 7, 3)).contains("SimClock { last: Some(0.5), load: 2 }"),
            "the load is the third id seen"
        );
    }
}
