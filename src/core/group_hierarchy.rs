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
    pub(crate) fn group_named(&self, name: &str) -> Option<u32> {
        self.groups_by_name.get(name).copied()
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
    pub(crate) fn expand(&self, groups: &[u32]) -> Vec<u32> {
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
    type Cache = Mutex<HashMap<(std::path::PathBuf, GameId), Arc<GroupHierarchy>>>;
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
