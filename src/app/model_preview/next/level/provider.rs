//! A `blam_sim::tag_files::TagProvider` over Baboon's own `TagSource`, so
//! classic layouts, case and the source's own reading rules are Baboon's.
//! Owned by B-4 (stage 2).
//!
//! The open scenario is read from the editor's document (unsaved edits and
//! all) through [`SourceProvider::with_document`]; every other tag is read
//! from the source as it is on disk. Open documents of other tags are not
//! seen yet: the GL preview reaches them through the app's read recording
//! (`core::source::reads::record_reads`), which needs the app's open-tag
//! table, out of the panel's reach.

use blam_sim::tag_files::{TagLoadError, TagProvider};
use blam_tags::TagFile;
use blam_tags::text::TagNameIndex;
use blam_tags::game::GameId;

use crate::core::source::TagSource;

/// Tags for the level loader, read through Baboon's sources.
pub struct SourceProvider {
    source: TagSource,
    game: GameId,
    /// Group name to group tag, from the game's `_meta.json`.
    names: TagNameIndex,
    /// The editor's copy of a tag, by group name and `\` path (lower case).
    document: Option<(String, String, TagFile)>,
    /// Every tag read, in order, as `group:path`: the load's record, for
    /// notes and tests.
    pub reads: Vec<String>,
}

/// A tag path as the provider compares it: `\`-separated, lower case.
pub fn normalize_tag_path(path: &str) -> String {
    path.replace('/', "\\").to_ascii_lowercase()
}

impl SourceProvider {
    /// A provider over `source` for `game`, naming groups from the game's
    /// definitions under `definitions_root`.
    pub fn new(source: TagSource, game: GameId, definitions_root: &std::path::Path) -> Self {
        let names = TagNameIndex::load_game_folder(definitions_root, game.as_str()).unwrap_or_default();
        SourceProvider { source, game, names, document: None, reads: Vec::new() }
    }

    /// A loose kit's tags folder as a provider.
    pub fn loose(tags_root: &std::path::Path, game: GameId, definitions_root: &std::path::Path) -> Self {
        let source = TagSource::LooseFolder {
            root: tags_root.to_path_buf(),
            game: Some(game),
            definitions_root: definitions_root.to_path_buf(),
        };
        Self::new(source, game, definitions_root)
    }

    /// Read `group:path` from `tag` instead of the source: the editor's copy.
    pub fn with_document(mut self, group: &str, path: &str, tag: TagFile) -> Self {
        self.document = Some((group.to_owned(), normalize_tag_path(path), tag));
        self
    }
}

impl TagProvider for SourceProvider {
    fn game(&self) -> GameId {
        self.game
    }

    fn read_tag(&mut self, group: &str, path: &str) -> Result<TagFile, TagLoadError> {
        self.reads.push(format!("{group}:{path}"));
        if let Some((document_group, document_path, tag)) = &self.document
            && document_group == group
            && *document_path == normalize_tag_path(path)
        {
            return Ok(tag.clone());
        }
        let group_tag = self.names.group_tag_for(group).ok_or_else(|| TagLoadError::UnknownGroup(group.to_owned()))?;
        let reference = path.replace('/', "\\");
        crate::app::export::load_referenced_tag_from_source(&self.source, &reference, group, group_tag.to_be_bytes())
            .map_err(|error| {
                let shown = std::path::PathBuf::from(format!("{reference}.{group}"));
                let text = format!("{error:#}");
                if text.contains("No such file") || text.contains("not found") || text.contains("cannot find") {
                    TagLoadError::NotFound(shown)
                } else {
                    TagLoadError::Unreadable(shown, text)
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_compare_without_case_or_separator() {
        assert_eq!(normalize_tag_path("Levels/Multi/Guardian/guardian"), "levels\\multi\\guardian\\guardian");
        assert_ne!(normalize_tag_path("levels\\a"), normalize_tag_path("levels\\b"));
    }

    /// The kit's guardian scenario read through Baboon's loose source: the
    /// bytes parse as the scenario group, and a missing tag is `NotFound`.
    #[test]
    fn a_loose_kit_scenario_reads_through_the_source() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let rel = "levels\\multi\\guardian\\guardian";
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let tag = provider.read_tag("scenario", rel).expect("guardian reads");
        println!("guardian: group {:08x}", tag.header.group_tag);
        assert_eq!(tag.header.group_tag, u32::from_be_bytes(*b"scnr"));
        assert_eq!(provider.reads, [format!("scenario:{rel}")]);
        let missing = provider.read_tag("scenario", "levels\\multi\\guardian\\no_such_level");
        assert!(missing.is_err(), "a missing tag must not read");
    }
}
