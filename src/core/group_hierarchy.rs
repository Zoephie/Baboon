//! Which tag groups inherit from which, for one game — the engine's
//! [`TagGroupTable`] — and which definitions answer for a source: its own
//! folder, or the bundled one when it names none (a Campaign Evolved mount, a
//! monolithic cache).

pub(crate) use blam_tags::tag_files::tag_group_table::TagGroupTable;

use std::path::Path;

use crate::core::game::GameId;

/// The game's group hierarchy, read once per definitions folder and game.
///
/// Without a definitions folder (a Campaign Evolved mount or a monolithic
/// cache names none) the bundled definitions answer. An empty hierarchy there
/// made a reference that allows `obje` or `unit` accept only that abstract
/// parent group, and none of its descendants.
pub(crate) fn group_hierarchy(
    definitions_root: Option<&Path>,
    game: Option<GameId>,
) -> std::sync::Arc<TagGroupTable> {
    use std::sync::Arc;
    let Some(game) = game else {
        return Arc::default();
    };
    let Some(root) = definitions_root else {
        return bundled_group_hierarchy(Some(game));
    };
    TagGroupTable::for_definitions(root, game)
}

/// The game's group hierarchy from the definitions Baboon ships with, for
/// deciding what a tag is by its group's ancestry whatever kind of source
/// it came from.
///
/// Tag icons ask this for every row they paint, so each game's is kept in a
/// cell of its own rather than looked up under a lock by path.
pub(crate) fn bundled_group_hierarchy(
    game: Option<GameId>,
) -> std::sync::Arc<TagGroupTable> {
    use std::sync::{Arc, OnceLock};
    static GAMES: [OnceLock<Arc<TagGroupTable>>; GameId::ALL.len()] =
        [const { OnceLock::new() }; GameId::ALL.len()];
    static SPEARTEST: OnceLock<Arc<TagGroupTable>> = OnceLock::new();
    let Some(game) = game else {
        return Arc::default();
    };
    let cell = match GameId::ALL.iter().position(|known| *known == game) {
        Some(slot) => &GAMES[slot],
        None if game == GameId::HaloCeSpeartest => &SPEARTEST,
        None => return Arc::default(),
    };
    cell.get_or_init(|| {
            group_hierarchy(Some(crate::core::game_cache::bundled_definitions_root()), Some(game))
        })
        .clone()
}

/// Whether nothing in the tag at `entry` can be a reference, by its group's
/// definition in `game` (a bitmap's, say).
pub(crate) fn never_references(game: Option<GameId>, entry: &crate::core::source::TagEntry) -> bool {
    use crate::core::group_folders::TagNaming;

    let groups = bundled_group_hierarchy(game);
    let group = match TagNaming::of_listed(&entry.display_path, entry.group_name.as_deref()) {
        TagNaming::GroupFolder => Some(entry.group_tag),
        TagNaming::Extension => TagNaming::Extension.group_name(&entry.display_path).and_then(|name| groups.group_named(name)),
    };
    group.is_some_and(|group| groups.never_references(group))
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
