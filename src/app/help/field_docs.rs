//! Documentation overlay parsed from the JSON tag definitions. Shipped tags
//! It owns this focused support concern; application workflow coordination and unrelated UI behavior belong elsewhere.
//! embed a *stripped* layout (clean field names, no explanation fields — see the
//! `blam-tags` schema builder), so the help/units text and explanation blocks
//! live only in the definitions. We parse them once per group, keyed by struct
//! GUID, and overlay them onto the editor at render time without touching tags.

use super::*;
use crate::app::editor::SliderRange;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// One entry in a struct's documentation sequence, in schema order.
pub(in crate::app) enum DefEntry {
    /// A real field. `clean_name` matches the engine's stripped field name (so
    /// it lines up with the tag's fields); `help`/`unit` come from the full
    /// schema name's `#…` / `:…` suffixes.
    Field {
        clean_name: String,
        help: Option<String>,
        unit: Option<String>,
        range: Option<String>,
        tag_reference_allowed: Vec<u32>,
        /// `*` in the schema name. The tag's own name has lost it.
        read_only: bool,
        /// `!` in the schema name: shown only in expert mode. The tag's own
        /// name has lost it.
        hidden: bool,
        /// A `sled` field's slider range.
        slider: Option<SliderRange>,
    },
    /// An explanation block (stripped from shipped tags). `title` is the schema
    /// name (often a section header), `body` the `definition` text.
    Explanation { title: String, body: String },
    /// Where a section of fields starts (an `fgrb` marker, stripped from
    /// shipped tags like explanations): Guerilla's collapsible bars such as
    /// an emitter's EMISSION SETTINGS. It runs to the next [`Self::SectionEnd`].
    SectionStart { title: String, tint: SectionTint },
    /// Where the innermost open section ends (an `fgre` marker).
    SectionEnd,
}

/// The colour of a section's header bar. A section the definition colours
/// green (`EMISSION SETTINGS|8FAF8D`, Guerilla's sage) is green; the rest,
/// which give no colour, are blue, so a section never looks like a struct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SectionTint {
    Green,
    Blue,
}

/// A section marker's title and tint from its schema name: the colour after
/// `|`, and the `$$$` that object tags put around their titles, come off.
fn section_title_and_tint(name: &str) -> (String, SectionTint) {
    let (title, colour) = match name.rsplit_once('|') {
        Some((title, colour)) if colour.len() == 6 && u32::from_str_radix(colour, 16).is_ok() => {
            (title, u32::from_str_radix(colour, 16).ok())
        }
        _ => (name, None),
    };
    let green = colour.is_some_and(|rgb| {
        let (r, g, b) = ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF);
        g > r + 8 && g > b + 8
    });
    let tint = if green { SectionTint::Green } else { SectionTint::Blue };
    let trimmed = title.trim_matches(|c: char| c == '$' || c.is_whitespace());
    (if trimmed.is_empty() { title.trim() } else { trimmed }.to_owned(), tint)
}

/// Which struct a documentation sequence belongs to: its GUID (stable across
/// the name stripping and matching shipped tags exactly), or, for definitions
/// whose structs carry no GUID (every halo2_mcc struct is all zeros), its name.
/// Keying those by the shared zero GUID handed one struct's explanations to
/// every struct in the tag.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum StructKey {
    Guid([u8; 16]),
    Name(String),
}

impl StructKey {
    fn new(guid: [u8; 16], name: &str) -> Self {
        if guid == [0; 16] {
            Self::Name(name.to_owned())
        } else {
            Self::Guid(guid)
        }
    }
}

/// Per-group documentation, keyed by struct ([`StructKey`]).
#[derive(Default)]
pub(in crate::app) struct DefDocs {
    by_struct: HashMap<StructKey, Vec<DefEntry>>,
}

impl DefDocs {
    /// The documentation sequence for the struct with `guid` and `name`.
    pub(in crate::app) fn entries_for(&self, guid: [u8; 16], name: &str) -> &[DefEntry] {
        self.by_struct
            .get(&StructKey::new(guid, name))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Every entry of every struct, in no particular order.
    pub(in crate::app) fn all_entries(&self) -> impl Iterator<Item = &DefEntry> {
        self.by_struct.values().flatten()
    }

    pub(in crate::app) fn entries_for_struct(&self, tag_struct: &TagStruct<'_>) -> &[DefEntry] {
        let definition = tag_struct.definition();
        self.entries_for(definition.guid(), definition.name())
    }
}

/// Stable renderer/Find identity for an injected explanation row. Keep the
/// numeric suffix free of `#`/`[]`: those are stripped from canonical field
/// paths because they normally identify schema ordinals and block elements.
pub(in crate::app) fn documentation_path(path_prefix: &str, entry_index: usize) -> String {
    let segment = format!("@documentation {entry_index}");
    if path_prefix.is_empty() {
        segment
    } else {
        format!("{path_prefix}/{segment}")
    }
}

/// Build a group's documentation, following the `parent_tag` inheritance chain
/// and merging every file's structs by GUID. Object-family tags (biped → unit →
/// object) inherit fields whose struct definitions live in the parent files, so
/// the chain must be walked for those fields' docs to resolve.
pub(in crate::app) fn build_def_docs(definitions_root: &Path, game: GameId, group: &str) -> DefDocs {
    let mut docs = DefDocs::default();
    let mut visited = HashSet::new();
    let mut current = Some(group.to_owned());
    while let Some(g) = current.take() {
        if !visited.insert(g.clone()) {
            break; // cycle guard
        }
        let path = definitions_root.join(game.as_str()).join(format!("{g}.json"));
        let Ok(json) = std::fs::read_to_string(&path) else {
            break;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&json) else {
            break;
        };
        merge_structs_into(&mut docs, &value);
        current = value
            .get("parent_tag")
            .and_then(|p| p.as_str())
            .and_then(resolve_parent_group);
    }
    docs
}

/// Map a `parent_tag` (a four-CC like `obje`, or a group name like `unit`) to
/// the definition file's group name.
fn resolve_parent_group(parent_tag: &str) -> Option<String> {
    let bytes = parent_tag.as_bytes();
    if bytes.len() == 4 {
        let fourcc = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if let Some(name) = group_tag_to_extension(fourcc) {
            return Some(name.to_owned());
        }
    }
    (!parent_tag.is_empty()).then(|| parent_tag.to_owned())
}

/// Parse a single group definition JSON into a `DefDocs` (no chain). Test-only;
/// production resolution uses [`build_def_docs`] to follow the inheritance chain.
#[cfg(test)]
pub(in crate::app) fn parse_def_docs(json: &str) -> DefDocs {
    let mut docs = DefDocs::default();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(json) {
        merge_structs_into(&mut docs, &value);
    }
    docs
}

/// Merge one definition file's structs into `docs`, keyed by GUID. Existing
/// GUIDs win (a child group's own structs take precedence over parents').
fn merge_structs_into(docs: &mut DefDocs, value: &serde_json::Value) {
    let Some(structs) = value.get("structs").and_then(|v| v.as_object()) else {
        return;
    };
    for (struct_name, st) in structs {
        let Some(guid) = st
            .get("guid")
            .and_then(|g| g.as_str())
            .and_then(parse_guid_hex)
        else {
            continue;
        };
        let Some(fields) = st.get("fields").and_then(|f| f.as_array()) else {
            continue;
        };
        let mut entries = Vec::new();
        for field in fields {
            let ty = field.get("type").and_then(|t| t.as_str()).unwrap_or("");
            let name = field.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if ty == "custom" {
                match field.get("group_tag").and_then(|tag| tag.as_str()) {
                    Some("fgrb") => {
                        let (title, tint) = section_title_and_tint(name);
                        entries.push(DefEntry::SectionStart { title, tint });
                        continue;
                    }
                    Some("fgre") => {
                        entries.push(DefEntry::SectionEnd);
                        continue;
                    }
                    _ => {}
                }
            }
            if ty == "explanation" {
                let body = field
                    .get("definition")
                    .and_then(|d| d.as_str())
                    .unwrap_or("")
                    .to_owned();
                if !name.is_empty() || !body.trim().is_empty() {
                    entries.push(DefEntry::Explanation {
                        title: name.to_owned(),
                        body,
                    });
                }
            } else if !name.is_empty() {
                let meta = field_display_meta(name); // help/unit/range from full name
                let tag_reference_allowed = if ty == "tag_reference" {
                    parse_tag_reference_allowed_groups(field)
                } else {
                    Vec::new()
                };
                entries.push(DefEntry::Field {
                    clean_name: clean_for_match(name),
                    help: meta.help,
                    unit: meta.unit,
                    range: meta.range,
                    tag_reference_allowed,
                    read_only: meta.read_only,
                    hidden: meta.advanced,
                    slider: parse_slider_range(field),
                });
            }
        }
        docs.by_struct
            .entry(StructKey::new(guid, struct_name))
            .or_insert(entries);
    }
}

/// The range of a field tagged `sled`: its definition's `min`, `max` and
/// `step`. Both the `sled` custom field and the value after it carry it.
fn parse_slider_range(field: &serde_json::Value) -> Option<SliderRange> {
    if field.get("group_tag").and_then(|tag| tag.as_str()) != Some("sled") {
        return None;
    }
    let definition = field.get("definition")?;
    let number = |key| definition.get(key).and_then(|v| v.as_f64()).map(|v| v as f32);
    let (min, max) = (number("min")?, number("max")?);
    (min < max).then_some(SliderRange {
        min,
        max,
        step: number("step").filter(|step| *step > 0.0),
    })
}

fn parse_tag_reference_allowed_groups(field: &serde_json::Value) -> Vec<u32> {
    field
        .get("definition")
        .and_then(|definition| definition.get("allowed"))
        .and_then(|allowed| allowed.as_array())
        .map(|allowed| {
            allowed
                .iter()
                .filter_map(|group| group.as_str())
                .filter_map(parse_group_tag)
                .collect()
        })
        .unwrap_or_default()
}

/// Reduce a schema field name to the engine's stripped form so it matches the
/// tag's field names. MUST stay in sync with `blam-tags` `clean_blay_field_name`:
/// cut at the first `:`/`#`, drop `{alias}` groups, strip trailing `*`/`!`.
fn clean_for_match(name: &str) -> String {
    let cut = name.find([':', '#']).unwrap_or(name.len());
    let mut s = name[..cut].to_string();
    while let (Some(open), Some(close)) = (s.find('{'), s.find('}')) {
        if open < close {
            s.replace_range(open..=close, "");
        } else {
            break;
        }
    }
    s.trim_end_matches(['*', '!', '^', ' ']).trim().to_string()
}

fn parse_guid_hex(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Which tag groups inherit from which, for one game: `biped` → `unit` →
/// `object`, every shader type → `render_method`. A tag reference whose
/// schema allows a parent group takes any group descended from it, the way
/// Foundation offers every object type for an `object` field.
#[derive(Debug, Default)]
pub(in crate::app) struct GroupHierarchy {
    parents: HashMap<u32, u32>,
    /// Every group the game defines, by its name in this game: a FOURCC can
    /// name different groups in different games (`gldf` is Halo 2's
    /// `chocolate_mountain` and Reach's `cheap_light`).
    names: HashMap<u32, String>,
    /// The other way: a name to its group in this game.
    groups_by_name: HashMap<String, u32>,
}

impl GroupHierarchy {
    /// Read group names from the index, then names and parents from schemas.
    /// Schema names and parents sit at the top, so only each header is read.
    fn load(definitions_root: &Path, game: GameId) -> Self {
        use std::io::Read;
        let mut parents = HashMap::new();
        let mut names = HashMap::new();
        let mut by_name: HashMap<String, u32> = HashMap::new();
        let mut named_parents: Vec<(u32, String)> = Vec::new();
        let Ok(dir) = std::fs::read_dir(definitions_root.join(game.as_str())) else {
            return Self::default();
        };
        // Some genuine tag types (notably HaloScript source files) have
        // names in the index but no standalone schema. Schema headers below
        // remain authoritative when both sources describe the same group.
        if let Some(meta) = std::fs::read(definitions_root.join(game.as_str()).join("_meta.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        {
            if let Some(index) = meta.get("tag_index").and_then(serde_json::Value::as_object) {
                for (tag, name) in index {
                    let (Some(tag), Some(name)) = (blam_tags::parse_group_tag(tag), name.as_str()) else {
                        continue;
                    };
                    names.insert(tag, name.to_owned());
                    by_name.insert(name.to_owned(), tag);
                }
            }
        }
        for entry in dir.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "json")
                || path.file_name().is_some_and(|name| name == "_meta.json")
            {
                continue;
            }
            let mut head = Vec::with_capacity(1024);
            if std::fs::File::open(&path)
                .and_then(|file| file.take(1024).read_to_end(&mut head))
                .is_err()
            {
                continue;
            }
            let head = String::from_utf8_lossy(&head);
            let value = |key: &str| {
                let at = head.find(&format!("\"{key}\""))?;
                let rest = &head[at + key.len() + 2..];
                let open = rest.find('"')? + 1;
                let close = rest[open..].find('"')? + open;
                Some(rest[open..close].to_owned())
            };
            let Some(tag) = value("tag").as_deref().and_then(blam_tags::parse_group_tag) else {
                continue;
            };
            if let Some(name) = value("name") {
                names.insert(tag, name.clone());
                by_name.insert(name, tag);
            }
            if let Some(parent) = value("parent_tag").filter(|parent| !parent.is_empty()) {
                named_parents.push((tag, parent));
            }
        }
        // A parent is a four-character group tag (`obje`, `rm  `), or now and
        // then a group name.
        for (tag, parent) in named_parents {
            let parent = by_name.get(&parent).copied().or_else(|| {
                (parent.len() == 4)
                    .then(|| blam_tags::parse_group_tag(&parent))
                    .flatten()
            });
            if let Some(parent) = parent {
                parents.insert(tag, parent);
            }
        }
        let groups_by_name = by_name;
        Self {
            parents,
            names,
            groups_by_name,
        }
    }

    /// The group this game calls `name` (a tag file's extension), if any.
    pub(in crate::app) fn group_named(&self, name: &str) -> Option<u32> {
        self.groups_by_name.get(name).copied()
    }

    /// The name of `group` in this game, or `None` when the game has no such
    /// group.
    pub(in crate::app) fn name(&self, group: u32) -> Option<&str> {
        self.names.get(&group).map(String::as_str)
    }

    /// Whether `group` is `ancestor` or descends from it.
    pub(in crate::app) fn is_a(&self, group: u32, ancestor: u32) -> bool {
        let mut current = group;
        for _ in 0..=self.parents.len() {
            if current == ancestor {
                return true;
            }
            match self.parents.get(&current) {
                Some(&parent) => current = parent,
                None => return false,
            }
        }
        false
    }

    /// `groups` and every group descended from any of them, each once: the
    /// groups a reference allowing `groups` takes.
    pub(in crate::app) fn expand(&self, groups: &[u32]) -> Vec<u32> {
        let mut out: Vec<u32> = groups.to_vec();
        let mut children: Vec<u32> = self
            .parents
            .keys()
            .copied()
            .filter(|child| groups.iter().any(|&group| self.is_a(*child, group)))
            .filter(|child| !groups.contains(child))
            .collect();
        children.sort_unstable();
        out.extend(children);
        out
    }
}

/// The game's group hierarchy, read once per definitions folder and game.
pub(in crate::app) fn group_hierarchy(
    definitions_root: Option<&Path>,
    game: Option<GameId>,
) -> std::sync::Arc<GroupHierarchy> {
    use std::sync::{Arc, Mutex, OnceLock};
    type Cache = Mutex<HashMap<(std::path::PathBuf, GameId), Arc<GroupHierarchy>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let (Some(root), Some(game)) = (definitions_root, game) else {
        return Arc::default();
    };
    let cache = CACHE.get_or_init(Default::default);
    let mut cache = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache
        .entry((root.to_path_buf(), game))
        .or_insert_with(|| Arc::new(GroupHierarchy::load(root, game)))
        .clone()
}

/// The game's group hierarchy from the definitions Baboon ships with, for
/// deciding what a tag is by its group's ancestry whatever kind of source
/// it came from.
///
/// Tag icons ask this for every row they paint, so each game's is kept in a
/// cell of its own rather than looked up under a lock by path.
pub(in crate::app) fn bundled_group_hierarchy(
    game: Option<GameId>,
) -> std::sync::Arc<GroupHierarchy> {
    use std::sync::{Arc, OnceLock};
    static ROOT: OnceLock<std::path::PathBuf> = OnceLock::new();
    static GAMES: [OnceLock<Arc<GroupHierarchy>>; GameId::ALL.len()] =
        [const { OnceLock::new() }; GameId::ALL.len()];
    let Some(game) = game else {
        return Arc::default();
    };
    let Some(slot) = GameId::ALL.iter().position(|known| *known == game) else {
        return Arc::default();
    };
    GAMES[slot]
        .get_or_init(|| {
            group_hierarchy(
                Some(ROOT.get_or_init(crate::core::bundled::locate_definitions_root)),
                Some(game),
            )
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::document::apply::add_block_element;

    #[test]
    fn parses_fields_and_explanations_keyed_by_guid() {
        let json = r#"{
            "structs": {
                "s": {
                    "guid": "4015cede9c496f80bcd3fc8804062596",
                    "fields": [
                        {"type":"explanation","name":"attenuation distances","definition":"how it attenuates"},
                        {"type":"real","name":"minimum distance:world units#start attenuating at this distance"},
                        {"type":"string_id","name":"material name^"}
                    ]
                }
            }
        }"#;
        let docs = parse_def_docs(json);
        let guid = parse_guid_hex("4015cede9c496f80bcd3fc8804062596").unwrap();
        let entries = docs.entries_for(guid, "s");
        assert_eq!(entries.len(), 3);
        match &entries[0] {
            DefEntry::Explanation { title, body } => {
                assert_eq!(title, "attenuation distances");
                assert_eq!(body, "how it attenuates");
            }
            _ => panic!("expected explanation first"),
        }
        match &entries[1] {
            DefEntry::Field {
                clean_name,
                help,
                unit,
                ..
            } => {
                assert_eq!(clean_name, "minimum distance");
                assert_eq!(unit.as_deref(), Some("world units"));
                assert_eq!(help.as_deref(), Some("start attenuating at this distance"));
            }
            _ => panic!("expected field"),
        }
        // `material name^` cleans to `material name`.
        match &entries[2] {
            DefEntry::Field { clean_name, .. } => assert_eq!(clean_name, "material name"),
            _ => panic!("expected field"),
        }
    }

    #[test]
    fn parses_tag_reference_allowed_groups() {
        let json = r#"{
            "structs": {
                "s": {
                    "guid": "4015cede9c496f80bcd3fc8804062596",
                    "fields": [
                        {
                            "type":"tag_reference",
                            "name":"render model",
                            "definition":{"flags":0,"allowed":["mode"]}
                        },
                        {
                            "type":"tag_reference",
                            "name":"object",
                            "definition":{"flags":0,"allowed":["bipd","vehi"]}
                        }
                    ]
                }
            }
        }"#;
        let docs = parse_def_docs(json);
        let guid = parse_guid_hex("4015cede9c496f80bcd3fc8804062596").unwrap();
        let entries = docs.entries_for(guid, "s");
        let render_model = parse_group_tag("mode").unwrap();
        let biped = parse_group_tag("bipd").unwrap();
        let vehicle = parse_group_tag("vehi").unwrap();

        assert!(entries.iter().any(|entry| matches!(
            entry,
            DefEntry::Field {
                clean_name,
                tag_reference_allowed,
                ..
            } if clean_name == "render model"
                && tag_reference_allowed.as_slice() == [render_model]
        )));
        assert!(entries.iter().any(|entry| matches!(
            entry,
            DefEntry::Field {
                clean_name,
                tag_reference_allowed,
                ..
            } if clean_name == "object"
                && tag_reference_allowed.as_slice() == [biped, vehicle]
        )));
    }

    #[test]
    fn inheritance_chain_resolves_parent_struct_docs() {
        // biped inherits acceleration scale (unit) + collision damage (object);
        // their struct lives in object.json, reached via the parent_tag chain
        // (biped → unit → obje). build_def_docs must merge it in.
        let docs = build_def_docs(Path::new("definitions"), GameId::Halo3, "biped");
        // The object base struct GUID (where the inherited fields live).
        let guid = parse_guid_hex("6c5aa9947a45fcf55742a488f0943380").unwrap();
        let entries = docs.entries_for(guid, "s");
        assert!(
            !entries.is_empty(),
            "inherited object struct must resolve via the parent chain"
        );
        let has = |target: &str| {
            entries
                .iter()
                .any(|e| matches!(e, DefEntry::Field { clean_name, .. } if clean_name == target))
        };
        assert!(
            has("acceleration scale"),
            "inherited unit field should resolve"
        );
        assert!(
            has("collision damage"),
            "inherited object field should resolve"
        );
        assert!(
            entries
                .iter()
                .any(|e| matches!(e, DefEntry::Explanation { .. })),
            "object struct should carry explanations"
        );
    }

    #[test]
    fn overlay_aligns_with_stripped_tag_by_guid_and_clean_name() {
        // End-to-end: a stripped tag's struct GUID + clean field names line up
        // with the parsed docs, so help/units + explanations can be overlaid.
        let json = std::fs::read_to_string("definitions/haloreach_mcc/sound_classes.json").unwrap();
        let docs = parse_def_docs(&json);
        let mut tag = TagFile::new("definitions/haloreach_mcc/sound_classes.json").unwrap();
        add_block_element(&mut tag, "sound classes").unwrap();
        let classes = tag
            .root()
            .field("sound classes")
            .and_then(|f| f.as_block())
            .unwrap();
        let element = classes.element(0).unwrap();
        let params = element.descend("distance parameters").unwrap();

        // GUID keying matches between the stripped layout and the JSON docs.
        let entries = docs.entries_for_struct(&params);
        assert!(
            !entries.is_empty(),
            "distance-parameters struct must resolve docs by GUID"
        );
        // A stripped tag field name matches a doc entry carrying help + unit.
        assert!(params.field_names().any(|n| n == "minimum distance"));
        assert!(
            entries.iter().any(|e| matches!(
                e,
                DefEntry::Field { clean_name, help, unit, .. }
                    if clean_name == "minimum distance"
                        && help.is_some()
                        && unit.as_deref() == Some("world units")
            )),
            "`minimum distance` should overlay help + unit"
        );
        // The sound-class struct supplies explanation rows to inject.
        assert!(
            docs.entries_for_struct(&element)
                .iter()
                .any(|e| matches!(e, DefEntry::Explanation { .. })),
            "sound-class struct should supply explanations"
        );
    }

    /// Every halo2_mcc struct has the all-zero GUID (Halo 2's definitions carry
    /// none, in tool.exe or HABT's XML). Keyed by that, one struct's
    /// explanations went to every struct in the tag: masterchief.biped showed the
    /// object's collision-damage explanations, empty, inside each `functions`
    /// element. Keyed by name, each struct gets only its own.
    #[test]
    fn halo2_structs_get_only_their_own_explanations() {
        let tag_path = crate::core::test_kits::tag_path(
            "halo2_mcc",
            "objects/characters/masterchief/masterchief.biped",
        );
        let def = crate::app::test_definition_path("halo2_mcc/biped.json");
        if !std::path::Path::new(tag_path).exists() || !def.exists() {
            eprintln!("skipping: H2 biped/definition not present");
            return;
        }
        let docs = build_def_docs(&crate::core::bundled::locate_definitions_root(), GameId::Halo2, "biped");
        let bytes = std::fs::read(tag_path).unwrap();
        let tag = blam_tags::classic::read_classic_tag_file(
            &bytes,
            blam_tags::layout::TagLayout::from_json(&def).unwrap(),
        )
        .unwrap();

        fn find<'a>(s: TagStruct<'a>, name: &str) -> Option<TagStruct<'a>> {
            if s.definition().name() == name {
                return Some(s);
            }
            s.fields_all().find_map(|f| {
                f.as_struct()
                    .and_then(|nested| find(nested, name))
                    .or_else(|| {
                        f.as_block()
                            .and_then(|b| b.iter().find_map(|e| find(e, name)))
                    })
            })
        }
        let explanations = |s: &TagStruct<'_>| -> Vec<String> {
            docs.entries_for_struct(s)
                .iter()
                .filter_map(|e| match e {
                    DefEntry::Explanation { title, .. } => Some(title.clone()),
                    _ => None,
                })
                .collect()
        };

        let object = find(tag.root(), "object_block_struct").expect("the object struct");
        assert_eq!(
            object.definition().guid(),
            [0; 16],
            "the premise: H2 structs have no GUID"
        );
        let titles = explanations(&object);
        for expected in [
            "Applying collision damage",
            "Game collision damage parameters",
            "Absolute collision damage parameters",
        ] {
            assert!(
                titles.iter().any(|t| t == expected),
                "object struct lost {expected:?}: {titles:?}"
            );
        }
        let function =
            find(tag.root(), "object_function_block_struct").expect("a functions element");
        assert!(
            explanations(&function).is_empty(),
            "the functions element borrowed another struct's explanations"
        );

        // The object's explanations still precede the fields they introduce.
        let order: Vec<&str> = docs
            .entries_for_struct(&object)
            .iter()
            .filter_map(|e| match e {
                DefEntry::Explanation { title, .. } => Some(title.as_str()),
                DefEntry::Field { clean_name, .. } => Some(clean_name.as_str()),
                _ => None,
            })
            .collect();
        let at = |name: &str| order.iter().position(|n| *n == name).unwrap();
        assert!(at("Applying collision damage") < at("Apply collision damage scale"));
        assert!(at("Game collision damage parameters") < at("min game acc (default)"));
    }

    /// Reach's object family and shader types, read from its definitions:
    /// an `object` reference takes every object type, a `unit` one only units.
    #[test]
    fn the_group_hierarchy_expands_a_parent_to_its_descendants() {
        let hierarchy =
            GroupHierarchy::load(&crate::core::bundled::locate_definitions_root(), GameId::HaloReach);
        let tag = |s: &str| blam_tags::parse_group_tag(s).unwrap();
        assert!(hierarchy.is_a(tag("bipd"), tag("unit")));
        assert!(hierarchy.is_a(tag("bipd"), tag("obje")), "two levels up");
        assert!(!hierarchy.is_a(tag("weap"), tag("unit")));

        let objects = hierarchy.expand(&[tag("obje")]);
        assert_eq!(
            objects[0],
            tag("obje"),
            "the allowed group itself comes first"
        );
        for group in [
            "bipd", "vehi", "weap", "eqip", "scen", "mach", "ctrl", "proj", "crea",
        ] {
            assert!(
                objects.contains(&tag(group)),
                "object does not take {group}"
            );
        }
        assert!(!objects.contains(&tag("bitm")));

        let units = hierarchy.expand(&[tag("unit")]);
        assert!(units.contains(&tag("bipd")) && units.contains(&tag("vehi")));
        assert!(!units.contains(&tag("weap")));

        let shaders = hierarchy.expand(&[tag("rm  ")]);
        assert!(shaders.contains(&tag("rmsh")) && shaders.contains(&tag("rmtr")));

        // A leaf group stands alone.
        assert_eq!(hierarchy.expand(&[tag("bitm")]), [tag("bitm")]);
    }

    #[test]
    fn section_markers_give_a_title_and_a_tint() {
        assert_eq!(
            section_title_and_tint("EMISSION SETTINGS|8FAF8D"),
            ("EMISSION SETTINGS".to_owned(), SectionTint::Green)
        );
        assert_eq!(section_title_and_tint("$$$ WEAPON $$$"), ("WEAPON".to_owned(), SectionTint::Blue));
        assert_eq!(section_title_and_tint("pings"), ("pings".to_owned(), SectionTint::Blue));
        // A greyish colour is no green.
        assert_eq!(section_title_and_tint("x|ABCDCC").1, SectionTint::Blue);
        let json = r#"{"structs": {"s": {"guid": "4015cede9c496f80bcd3fc8804062596", "fields": [
            {"type": "custom", "name": "SETTINGS|8FAF8D", "group_tag": "fgrb"},
            {"type": "real", "name": "speed"},
            {"type": "custom", "name": null, "group_tag": "fgre"}
        ]}}}"#;
        let docs = parse_def_docs(json);
        let entries = docs.entries_for(parse_guid_hex("4015cede9c496f80bcd3fc8804062596").unwrap(), "s");
        assert!(matches!(&entries[0], DefEntry::SectionStart { title, tint: SectionTint::Green } if title == "SETTINGS"));
        assert!(matches!(&entries[1], DefEntry::Field { clean_name, .. } if clean_name == "speed"));
        assert!(matches!(entries[2], DefEntry::SectionEnd));
    }
}
