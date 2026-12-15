//! A `blam_sim::tag_files::TagProvider` over Baboon's own `TagSource`, so
//! classic layouts, case and the source's own reading rules are Baboon's.
//! Owned by B-4 (stage 2).
//!
//! The open scenario, and the open documents of its resource tags, are read
//! from the editor's documents (unsaved edits and all) through
//! [`SourceProvider::with_document`]; every other tag is read from the
//! source as it is on disk.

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
    /// The editor's copies of tags, by group name and `\` path (lower case),
    /// each held once and shared with every reader that only looks.
    documents: Vec<(String, String, std::sync::Arc<TagFile>)>,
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
        // The kept index (`TagNameIndexExt::load_game`): a provider is made
        // for every edit the view follows, which parsed `_meta.json` again.
        use crate::core::format::TagNameIndexExt as _;
        let names = TagNameIndex::load_game(definitions_root, game).unwrap_or_default();
        SourceProvider { source, game, names, documents: Vec::new(), reads: Vec::new() }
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

    /// Read `group:path` from `tag` instead of the source: the editor's copy
    /// (a later copy of the same tag replaces an earlier one).
    pub fn with_document(mut self, group: &str, path: &str, tag: TagFile) -> Self {
        let path = normalize_tag_path(path);
        self.documents.retain(|(g, p, _)| !(g == group && *p == path));
        self.documents.push((group.to_owned(), path, std::sync::Arc::new(tag)));
        self
    }
}

impl TagProvider for SourceProvider {
    fn game(&self) -> GameId {
        self.game
    }

    fn read_tag(&mut self, group: &str, path: &str) -> Result<TagFile, TagLoadError> {
        self.reads.push(format!("{group}:{path}"));
        if let Some(tag) = self.document(group, path) {
            return Ok(tag.clone());
        }
        let (reference, group_tag) = self.reference(group, path)?;
        crate::app::export::load_referenced_tag_from_source(&self.source, &reference, group, group_tag)
            .map_err(|error| read_error(&reference, group, &error))
    }

    /// The tag store's shared tag (TAG-LOAD step 2): read and parsed once
    /// per load however many readers ask, never copied; an editor's copy is
    /// shared too (the edit sync reads the scenario and its resources twice
    /// an edit).
    fn read_tag_shared(&mut self, group: &str, path: &str) -> Result<std::sync::Arc<TagFile>, TagLoadError> {
        self.reads.push(format!("{group}:{path}"));
        if let Some(tag) = self.document_shared(group, path) {
            return Ok(tag);
        }
        let (reference, group_tag) = self.reference(group, path)?;
        crate::app::export::load_referenced_tag_shared(&self.source, &reference, group, group_tag)
            .map_err(|error| read_error(&reference, group, &error))
    }
}

impl SourceProvider {
    /// The editor's copy of `group:path`, if it was given one.
    fn document(&self, group: &str, path: &str) -> Option<&TagFile> {
        let normalized = normalize_tag_path(path);
        self.documents.iter().find(|(g, p, _)| g == group && *p == normalized).map(|(_, _, tag)| &**tag)
    }

    /// [`Self::document`], shared.
    fn document_shared(&self, group: &str, path: &str) -> Option<std::sync::Arc<TagFile>> {
        let normalized = normalize_tag_path(path);
        self.documents.iter().find(|(g, p, _)| g == group && *p == normalized).map(|(_, _, tag)| std::sync::Arc::clone(tag))
    }

    /// `path` as a `\\` reference, and `group`'s tag.
    fn reference(&self, group: &str, path: &str) -> Result<(String, [u8; 4]), TagLoadError> {
        let group_tag = self.names.group_tag_for(group).ok_or_else(|| TagLoadError::UnknownGroup(group.to_owned()))?;
        Ok((path.replace('/', "\\"), group_tag.to_be_bytes()))
    }
}

/// A read's failure as the level readers take it.
fn read_error(reference: &str, group: &str, error: &anyhow::Error) -> TagLoadError {
    let shown = std::path::PathBuf::from(format!("{reference}.{group}"));
    let text = format!("{error:#}");
    if text.contains("No such file") || text.contains("not found") || text.contains("cannot find") {
        TagLoadError::NotFound(shown)
    } else {
        TagLoadError::Unreadable(shown, text)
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

    /// F15: the scenario's open resource tags are read from the editor's
    /// copies as the scenario is. Each copy given is served (it held only
    /// one, so the view read a moved placement's resource tag from disk), a
    /// later copy of a tag replaces the earlier one, and, the control, a tag
    /// with no copy still reads from the kit.
    #[test]
    fn every_copy_given_is_read_instead_of_its_file() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let rel = "levels\\multi\\guardian\\guardian";
        let weapons = "levels\\multi\\guardian\\resources\\guardian";
        let file = tags.join("levels/multi/guardian/resources/guardian.scenario_weapons_resource");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let copy = |group: &str| TagFile::new(definitions.join(format!("halo3_mcc/{group}.json"))).unwrap();
        let group = |tag: &TagFile| tag.header.group_tag.to_be_bytes();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions)
            .with_document("scenario", rel, copy("sound"))
            .with_document("scenario_scenery_resource", "Levels/Multi/Guardian/Resources/Guardian", copy("bitmap"))
            .with_document("scenario", rel, copy("shader"));
        assert_eq!(group(&provider.read_tag("scenario", rel).unwrap()), *b"rmsh", "the later copy of the scenario");
        assert_eq!(group(&provider.read_tag("scenario_scenery_resource", weapons).unwrap()), *b"bitm", "the resource tag's copy");
        assert_eq!(group(&provider.read_tag("scenario_weapons_resource", weapons).unwrap()), *b"*eap", "control: no copy, the kit's file");
    }
}
