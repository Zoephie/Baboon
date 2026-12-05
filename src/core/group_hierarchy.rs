//! Which tag groups inherit from which, for one game: the ancestry a schema
//! cannot state on its own, and the name each game gives each group.
//!
//! This lives in `core`, not in the help browser that first needed it, because
//! the parse side of a tag reference needs it too: turning the text
//! `objects\foo\bar.shader` back into a group is a per-game question, and a
//! parser that cannot ask the game has to guess. See
//! [`crate::core::document::value`]'s reference parsing.

use std::collections::HashMap;
use std::path::Path;

use crate::core::game::GameId;

/// Which tag groups inherit from which, for one game: `biped` → `unit` →
/// `object`, every shader type → `render_method`. A tag reference whose
/// schema allows a parent group takes any group descended from it, the way
/// Foundation offers every object type for an `object` field.
#[derive(Debug, Default)]
pub(crate) struct GroupHierarchy {
    parents: HashMap<u32, u32>,
    /// `parents` the other way round, so the groups descended from one are a
    /// short walk down rather than an ancestry check of every group.
    children: HashMap<u32, Vec<u32>>,
    /// Every group the game defines, by its name in this game: a FOURCC can
    /// name different groups in different games (`gldf` is Halo 2's
    /// `chocolate_mountain` and Reach's `cheap_light`).
    names: HashMap<u32, String>,
    /// The other way: a name to its group in this game.
    groups_by_name: HashMap<String, u32>,
}

/// The keys of a definition file's header that [`GroupHierarchy::load`]
/// reads: its group tag, its name and its parent.
#[derive(Debug, Default, PartialEq)]
struct DefinitionHeader {
    tag: Option<String>,
    name: Option<String>,
    parent_tag: Option<String>,
}

impl DefinitionHeader {
    /// Read from the start of a definition file, which is cut off. The
    /// top-level keys before the cut are kept, each read as a JSON value: a
    /// key whose value is not a string (a `null`, a number) reads as absent,
    /// where scanning for the next quoted text took the following key's name.
    fn from_head(head: &[u8]) -> Self {
        let mut header = Self::default();
        let mut deserializer = serde_json::Deserializer::from_slice(head);
        // The cut always ends the parse in an error; what was read before it
        // is already in `header`.
        let _ = serde::de::DeserializeSeed::deserialize(HeaderReader(&mut header), &mut deserializer);
        header
    }
}

/// Fills a [`DefinitionHeader`] as the keys arrive, so the keys read before
/// the parse stops survive it.
struct HeaderReader<'a>(&'a mut DefinitionHeader);

impl<'de> serde::de::DeserializeSeed<'de> for HeaderReader<'_> {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> serde::de::Visitor<'de> for HeaderReader<'_> {
    type Value = ();
    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a tag definition")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
            let slot = match &*key {
                "tag" => &mut self.0.tag,
                "name" => &mut self.0.name,
                "parent_tag" => &mut self.0.parent_tag,
                _ => {
                    map.next_value::<serde::de::IgnoredAny>()?;
                    continue;
                }
            };
            *slot = match map.next_value::<serde_json::Value>()? {
                serde_json::Value::String(text) => Some(text),
                _ => None,
            };
        }
        Ok(())
    }
}

impl GroupHierarchy {
    /// Read group names from the index, then names and parents from schemas.
    /// Schema names and parents sit at the top, so only each header is read.
    pub(crate) fn load(definitions_root: &Path, game: GameId) -> Self {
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
            && let Some(index) = meta.get("tag_index").and_then(serde_json::Value::as_object) {
                for (tag, name) in index {
                    let (Some(tag), Some(name)) = (blam_tags::parse_group_tag(tag), name.as_str()) else {
                        continue;
                    };
                    names.insert(tag, name.to_owned());
                    by_name.insert(name.to_owned(), tag);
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
            let header = DefinitionHeader::from_head(&head);
            let Some(tag) = header.tag.as_deref().and_then(blam_tags::parse_group_tag) else {
                continue;
            };
            if let Some(name) = header.name {
                names.insert(tag, name.clone());
                by_name.insert(name, tag);
            }
            if let Some(parent) = header.parent_tag.filter(|parent| !parent.is_empty()) {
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
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (&child, &parent) in &parents {
            children.entry(parent).or_default().push(child);
        }
        Self {
            parents,
            children,
            names,
            groups_by_name,
        }
    }

    /// The group this game calls `name` (a tag file's extension), if any,
    /// in any letter case: the names are lowercase, and a file can be
    /// spelled `Rock.Bitmap`.
    pub(crate) fn group_named(&self, name: &str) -> Option<u32> {
        self.groups_by_name
            .get(name)
            .or_else(|| self.groups_by_name.get(&name.to_ascii_lowercase()))
            .copied()
    }

    /// The name of `group` in this game, or `None` when the game has no such
    /// group.
    pub(crate) fn name(&self, group: u32) -> Option<&str> {
        self.names.get(&group).map(String::as_str)
    }

    /// Whether `group` is `ancestor` or descends from it.
    pub(crate) fn is_a(&self, group: u32, ancestor: u32) -> bool {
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
    ///
    /// Every tag-reference field drawn asks this each frame, so it walks down
    /// from `groups` through `children` instead of checking every group's
    /// ancestry against each of them.
    pub(crate) fn expand(&self, groups: &[u32]) -> Vec<u32> {
        let mut out: Vec<u32> = groups.to_vec();
        let mut seen: std::collections::HashSet<u32> = groups.iter().copied().collect();
        let mut pending: Vec<u32> = groups.to_vec();
        let mut descendants = Vec::new();
        while let Some(group) = pending.pop() {
            for &child in self.children.get(&group).into_iter().flatten() {
                if seen.insert(child) {
                    descendants.push(child);
                    pending.push(child);
                }
            }
        }
        descendants.sort_unstable();
        out.extend(descendants);
        out
    }
}

/// The game's group hierarchy, read once per definitions folder and game.
///
/// Without a definitions folder (a Campaign Evolved mount or a monolithic
/// cache names none) the bundled definitions answer. An empty hierarchy there
/// made a reference that allows `obje` or `unit` accept only that abstract
/// parent group, and none of its descendants.
pub(crate) fn group_hierarchy(
    definitions_root: Option<&Path>,
    game: Option<GameId>,
) -> std::sync::Arc<GroupHierarchy> {
    use std::sync::{Arc, Mutex, OnceLock};
    // By game, then by folder: a hit compares the folder in place. A
    // `(PathBuf, GameId)` key allocated a path on every call, and the editor
    // asks for every tag-reference field it draws, every frame.
    type Cache = Mutex<HashMap<GameId, Vec<(std::path::PathBuf, Arc<GroupHierarchy>)>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let Some(game) = game else {
        return Arc::default();
    };
    let Some(root) = definitions_root else {
        return bundled_group_hierarchy(Some(game));
    };
    let cache = CACHE.get_or_init(Default::default);
    let mut cache = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let loaded = cache.entry(game).or_default();
    if let Some((_, hierarchy)) = loaded.iter().find(|(loaded_root, _)| loaded_root == root) {
        return hierarchy.clone();
    }
    let hierarchy = Arc::new(GroupHierarchy::load(root, game));
    loaded.push((root.to_path_buf(), hierarchy.clone()));
    hierarchy
}

/// The game's group hierarchy from the definitions Baboon ships with, for
/// deciding what a tag is by its group's ancestry whatever kind of source
/// it came from.
///
/// Tag icons ask this for every row they paint, so each game's is kept in a
/// cell of its own rather than looked up under a lock by path.
pub(crate) fn bundled_group_hierarchy(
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

    /// A cut-off header keeps the keys before the cut, and a key whose
    /// value is not text reads as absent rather than as the next key's name.
    #[test]
    fn a_definition_header_reads_its_keys_as_json_values() {
        let head = br#"{"name": null, "tag": "bipd", "parent_tag": "unit", "blocks": {"biped": {"struct": "bip"#;
        assert_eq!(
            DefinitionHeader::from_head(head),
            DefinitionHeader { tag: Some("bipd".to_owned()), name: None, parent_tag: Some("unit".to_owned()) }
        );
        let numeric = br#"{"tag": 7, "name": "biped"}"#;
        assert_eq!(DefinitionHeader::from_head(numeric).tag, None);
    }

    /// Walking down the children gives what checking every group's ancestry
    /// gave: the groups asked for, then each descendant once, sorted.
    #[test]
    fn expand_lists_every_descendant_once_after_the_groups_asked_for() {
        let tag = |name: &[u8; 4]| u32::from_be_bytes(*name);
        let (obje, unit, bipd, vehi, weap, item, bitm) =
            (tag(b"obje"), tag(b"unit"), tag(b"bipd"), tag(b"vehi"), tag(b"weap"), tag(b"item"), tag(b"bitm"));
        let parents = HashMap::from([(unit, obje), (bipd, unit), (vehi, unit), (item, obje), (weap, item)]);
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (&child, &parent) in &parents {
            children.entry(parent).or_default().push(child);
        }
        let hierarchy = GroupHierarchy { parents, children, ..GroupHierarchy::default() };
        let mut descendants = vec![unit, bipd, vehi, item, weap];
        descendants.sort_unstable();
        let mut expected = vec![obje];
        expected.extend(descendants);
        assert_eq!(hierarchy.expand(&[obje]), expected);
        // Asked for together, a group and its own descendant are not repeated.
        let mut under_unit = vec![bipd, vehi];
        under_unit.sort_unstable();
        let mut expected = vec![unit, bipd];
        expected.extend(under_unit.into_iter().filter(|group| *group != bipd));
        assert_eq!(hierarchy.expand(&[unit, bipd]), expected);
        assert_eq!(hierarchy.expand(&[bitm]), vec![bitm]);
    }

    /// A source with no definitions folder still knows a group's descendants,
    /// so a reference allowing `obje` accepts a weapon.
    #[test]
    fn a_source_without_a_definitions_folder_uses_the_bundled_hierarchy() {
        let object = u32::from_be_bytes(*b"obje");
        let weapon = u32::from_be_bytes(*b"weap");
        let expanded = group_hierarchy(None, Some(GameId::Halo3)).expand(&[object]);
        assert!(expanded.contains(&weapon), "{expanded:?}");
    }
}
