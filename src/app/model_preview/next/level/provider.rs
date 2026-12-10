//! A `blam_sim::tag_files::TagProvider` over Baboon's own `TagSource` and
//! `TagReader`, so unsaved edits and every source kind are read. Owned by
//! B-4 (stage 2).

use blam_sim::tag_files::{TagLoadError, TagProvider};
use blam_tags::TagFile;
use blam_tags::game::GameId;

/// Tags for the level loader, read through Baboon's sources. Fields: B-4.
pub struct SourceProvider {}

impl TagProvider for SourceProvider {
    fn game(&self) -> GameId {
        todo!("B-4 stage 2")
    }

    fn read_tag(&mut self, group: &str, path: &str) -> Result<TagFile, TagLoadError> {
        let _ = (group, path);
        todo!("B-4 stage 2")
    }
}
