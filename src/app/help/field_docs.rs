//! Documentation overlay parsed from the JSON tag definitions. Shipped tags
//! embed a *stripped* layout (clean field names, no explanation fields — see the
//! `blam-tags` schema builder), so the help/units text and explanation blocks
//! live only in the definitions. We parse them once per group, keyed by struct
//! GUID, and overlay them onto the editor at render time without touching tags.

use super::*;
use crate::app::editor::SliderRange;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// One entry in a struct's documentation sequence, in schema order.
#[derive(Clone)]
pub(in crate::app) enum DefEntry {
    /// A real field. `clean_name` matches the engine's stripped field name (so
    /// it lines up with the tag's fields); `help`/`unit` come from the full
    /// schema name's `#…` / `:…` suffixes.
    Field {
        clean_name: String,
        /// Shared with the rows drawn from this entry -- an `Arc` so a frame hands out a
        /// refcount instead of a copy (see [`crate::app::editor::FieldDisplayMeta`]).
        help: Option<std::sync::Arc<str>>,
        unit: Option<std::sync::Arc<str>>,
        range: Option<std::sync::Arc<str>>,
        tag_reference_allowed: std::sync::Arc<[u32]>,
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
    let colour = name.rsplit_once('|').and_then(|(title, colour)| {
        let rgb = u32::from_str_radix(colour, 16).ok().filter(|_| colour.len() == 6)?;
        Some((title, rgb))
    });
    let (title, colour) = colour.map_or((name, None), |(title, rgb)| (title, Some(rgb)));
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
    /// Why a definition in the group's chain could not be read, when one
    /// could not: the documentation then stops at the file before it.
    error: Option<String>,
}

impl DefDocs {
    /// Why some of the group's documentation is missing, if a definition in
    /// its inheritance chain could not be read or parsed.
    #[cfg(test)]
    pub(in crate::app) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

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
    let hierarchy = group_hierarchy(Some(definitions_root), Some(game));
    let mut docs = DefDocs::default();
    let mut visited = HashSet::new();
    let mut current = Some(group.to_owned());
    while let Some(g) = current.take() {
        if !visited.insert(g.clone()) {
            break; // cycle guard
        }
        let path = definitions_root.join(game.as_str()).join(format!("{g}.json"));
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                docs.error = Some(format!("Could not read {}: {error}", path.display()));
                break;
            }
        };
        let file = match serde_json::from_slice::<GroupFile>(&bytes) {
            Ok(file) => file,
            Err(error) => {
                docs.error = Some(format!("Could not parse {}: {error}", path.display()));
                break;
            }
        };
        merge_structs_into(&mut docs, &file);
        current = file
            .parent_tag
            .as_deref()
            .and_then(|parent| resolve_parent_group(&hierarchy, parent));
    }
    docs
}

/// Map a `parent_tag` (a four-CC like `obje`, or a group name like `unit`) to
/// the definition file's group name, as this game names it: a four-CC can be
/// a different group in another game (`gldf`).
fn resolve_parent_group(hierarchy: &GroupHierarchy, parent_tag: &str) -> Option<String> {
    if parent_tag.len() == 4
        && let Some(name) = parse_group_tag(parent_tag).and_then(|tag| hierarchy.name(tag))
    {
        return Some(name.to_owned());
    }
    (!parent_tag.is_empty()).then(|| parent_tag.to_owned())
}

/// The parts of a group definition file the documentation reads. Typed, so
/// everything else in a file (up to half a megabyte for a scenario) is skipped
/// rather than built into a JSON tree.
#[derive(serde::Deserialize)]
struct GroupFile {
    #[serde(default)]
    parent_tag: Option<String>,
    #[serde(default)]
    structs: HashMap<String, StructFile>,
}

#[derive(serde::Deserialize)]
struct StructFile {
    #[serde(default)]
    guid: Option<String>,
    #[serde(default)]
    fields: Option<Vec<FieldFile>>,
}

#[derive(serde::Deserialize)]
struct FieldFile {
    #[serde(rename = "type", default)]
    ty: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    group_tag: Option<String>,
    /// An explanation's text, a struct's or block's name, a slider's or tag
    /// reference's settings, as the field type has it.
    #[serde(default)]
    definition: Option<serde_json::Value>,
}

/// Parse a single group definition JSON into a `DefDocs` (no chain). Test-only;
/// production resolution uses [`build_def_docs`] to follow the inheritance chain.
#[cfg(test)]
pub(in crate::app) fn parse_def_docs(json: &str) -> DefDocs {
    let mut docs = DefDocs::default();
    if let Ok(file) = serde_json::from_str::<GroupFile>(json) {
        merge_structs_into(&mut docs, &file);
    }
    docs
}

/// Merge one definition file's structs into `docs`, keyed by GUID. Existing
/// GUIDs win (a child group's own structs take precedence over parents').
fn merge_structs_into(docs: &mut DefDocs, file: &GroupFile) {
    for (struct_name, st) in &file.structs {
        let Some(guid) = st.guid.as_deref().and_then(parse_guid_hex) else {
            continue;
        };
        let Some(fields) = &st.fields else {
            continue;
        };
        let mut entries = Vec::new();
        for field in fields {
            let ty = field.ty.as_str();
            let name = field.name.as_deref().unwrap_or("");
            if ty == "custom" {
                match field.group_tag.as_deref() {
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
                    .definition
                    .as_ref()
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
                let tag_reference_allowed: std::sync::Arc<[u32]> = if ty == "tag_reference" {
                    parse_tag_reference_allowed_groups(field).into()
                } else {
                    std::sync::Arc::from(Vec::new())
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
fn parse_slider_range(field: &FieldFile) -> Option<SliderRange> {
    if field.group_tag.as_deref() != Some("sled") {
        return None;
    }
    let definition = field.definition.as_ref()?;
    let number = |key| definition.get(key).and_then(|v| v.as_f64()).map(|v| v as f32);
    let (min, max) = (number("min")?, number("max")?);
    (min < max).then_some(SliderRange {
        min,
        max,
        step: number("step").filter(|step| *step > 0.0),
    })
}

fn parse_tag_reference_allowed_groups(field: &FieldFile) -> Vec<u32> {
    field
        .definition
        .as_ref()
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
/// cut at the first `:`/`#`, drop `{alias}` groups, strip trailing `*`, `!`,
/// `^` and spaces.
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

/// The group hierarchy now lives in `core`, where the reference parser can reach
/// it without depending on the UI layer; these names stay put for the app's
/// callers.
pub(in crate::app) use crate::core::group_hierarchy::{
    GroupHierarchy, bundled_group_hierarchy, group_hierarchy,
};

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
                && tag_reference_allowed[..] == [render_model]
        )));
        assert!(entries.iter().any(|entry| matches!(
            entry,
            DefEntry::Field {
                clean_name,
                tag_reference_allowed,
                ..
            } if clean_name == "object"
                && tag_reference_allowed[..] == [biped, vehicle]
        )));
    }

    #[test]
    fn inheritance_chain_resolves_parent_struct_docs() {
        // biped inherits acceleration scale (unit) + collision damage (object);
        // their struct lives in object.json, reached via the parent_tag chain
        // (biped → unit → obje). build_def_docs must merge it in.
        let docs = build_def_docs(crate::core::test_kits::definitions(), GameId::Halo3, "biped");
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
        assert!(matches!(
            &entries[0],
            DefEntry::SectionStart { title, tint: SectionTint::Green } if title == "SETTINGS"
        ));
        assert!(matches!(&entries[1], DefEntry::Field { clean_name, .. } if clean_name == "speed"));
        assert!(matches!(entries[2], DefEntry::SectionEnd));
    }

    /// A definitions folder for one game holding `files` (name, JSON).
    fn definitions_with(name: &str, game: GameId, files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = crate::core::test_kits::unique_temp_dir(name);
        let dir = root.join(game.as_str());
        std::fs::create_dir_all(&dir).unwrap();
        for (file, json) in files {
            std::fs::write(dir.join(format!("{file}.json")), json).unwrap();
        }
        root
    }

    /// `gldf` is Reach's `cheap_light` but another game's group of another
    /// name: a parent four-CC resolves through the game's own names.
    #[test]
    fn a_parent_four_cc_resolves_to_this_game_s_group() {
        let root = definitions_with(
            "def-docs-parent-fourcc",
            GameId::HaloReach,
            &[
                (
                    "child_light",
                    r#"{"name": "child_light", "tag": "chlt", "parent_tag": "gldf", "structs": {}}"#,
                ),
                (
                    "cheap_light",
                    r#"{"name": "cheap_light", "tag": "gldf", "parent_tag": null, "structs": {"s": {
                        "guid": "4015cede9c496f80bcd3fc8804062596",
                        "fields": [{"type": "real", "name": "radius:world units"}]
                    }}}"#,
                ),
            ],
        );
        let docs = build_def_docs(&root, GameId::HaloReach, "child_light");
        let entries = docs.entries_for(parse_guid_hex("4015cede9c496f80bcd3fc8804062596").unwrap(), "s");
        assert!(
            matches!(entries, [DefEntry::Field { clean_name, .. }] if clean_name == "radius"),
            "the parent's docs did not resolve: {:?}",
            docs.error()
        );
        assert!(docs.error().is_none(), "{:?}", docs.error());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A definition in the chain that cannot be parsed is reported, not
    /// silently ended at.
    #[test]
    fn a_broken_definition_in_the_chain_is_reported() {
        let root = definitions_with(
            "def-docs-broken-parent",
            GameId::Halo3,
            &[
                ("leaf", r#"{"name": "leaf", "tag": "leaf", "parent_tag": "root_group", "structs": {}}"#),
                ("root_group", "{ not json"),
            ],
        );
        let docs = build_def_docs(&root, GameId::Halo3, "leaf");
        let error = docs.error().expect("the broken parent was not reported");
        assert!(error.starts_with("Could not parse ") && error.contains("root_group.json"), "{error}");
        let _ = std::fs::remove_dir_all(root);
    }
}
