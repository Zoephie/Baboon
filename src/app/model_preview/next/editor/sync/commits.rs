//! The states of an ODST level's documents, one per commit, also while its
//! preview is not on screen.

use std::collections::BTreeSet;

use blam_sim::tag_files::TagKit;
use blam_tags::game::GameId;
use blam_tags::{OpenTag, TagKey};

use crate::app::Baboon;
use crate::core::source::store::tag_key;

impl Baboon {
    /// Give the shown ODST levels of the kit the state that a commit left.
    /// Called by `commit_documents` alone, for every game and once per batch,
    /// when all its documents are installed. `changed` takes a document's key.
    ///
    /// ODST's Sapien makes devices anew by name with their old places, so
    /// there each state is applied in order. In the other games the level
    /// follows from the newest state, and nothing is done here.
    pub(in crate::app) fn record_scenario_commit(&mut self, kit_index: usize, changed: impl Fn(&str) -> bool) {
        let Some(kit) = self.model.kits.get(kit_index) else { return };
        let Some(source) = kit.source.as_ref().filter(|source| source.game == Some(GameId::Halo3Odst)) else { return };
        let edited: BTreeSet<TagKey> = kit
            .parsed_tags
            .keys()
            .filter(|key| changed(key))
            .filter_map(|key| kit.entry_for_key(key))
            .map(|entry| tag_key(&source.tags, entry))
            .collect();
        if edited.is_empty() {
            return;
        }

        let kit_id = kit.id;
        let pages = &self.views[kit_id].caches.model_previews;
        let mut states = Vec::new();
        for key in &kit.open_tabs {
            let Some(page) = pages.get(key) else { continue };
            let Some(level) = page.level.as_ref().and_then(|tab| tab.level()) else { continue };
            // A draft of a document is older than its commit.
            let drafts: Vec<(TagKey, OpenTag)> = page.changes.drafts().iter().filter(|(tag, _)| !edited.contains(tag)).cloned().collect();
            let tags: Vec<TagKey> = level.scenario.tags().cloned().collect();
            if tags.iter().any(|tag| edited.contains(tag))
                && let Some((held, state)) = self.held_state(kit_index, key, &tags, drafts)
            {
                let committed: Vec<TagKey> = held.into_iter().filter(|tag| edited.contains(tag)).collect();
                states.push((key.clone(), committed, state));
            }
        }

        let pages = &mut self.views[kit_id].caches.model_previews;
        for (key, committed, state) in states {
            if let Some(level) = pages.get_mut(&key).and_then(|page| page.level.as_mut()) {
                level.live.committed(committed, state);
            }
        }
    }

    /// The reader of the page at `key` with the documents of `tags` held as
    /// they are now, and which of them it reads: with Show Unsaved Edits off
    /// it has the saved state of those that are not its own. The kit's own
    /// reader follows the open documents and would show a later commit.
    fn held_state(
        &self,
        kit_index: usize,
        key: &str,
        tags: &[TagKey],
        mut drafts: Vec<(TagKey, OpenTag)>,
    ) -> Option<(Vec<TagKey>, TagKit)> {
        let kit = self.model.kits.get(kit_index)?;
        let source = kit.source.as_ref()?;
        let show_all = self.model.prefs.viewport.unsaved_edits;
        let mut held = BTreeSet::new();
        for (doc_key, document) in &kit.parsed_tags {
            let shown = show_all || doc_key == key || kit.held_documents.get(doc_key).is_some_and(|holders| holders.contains(key));
            let Some(entry) = kit.entry_for_key(doc_key).filter(|_| shown) else { continue };
            let tag = tag_key(&source.tags, entry);
            if tags.contains(&tag) && !drafts.iter().any(|(draft, _)| *draft == tag) {
                drafts.push((tag.clone(), OpenTag { tag: document.share().0, version: document.version() }));
                held.insert(tag);
            }
        }
        if held.is_empty() {
            return None;
        }
        Some((held.into_iter().collect(), self.page_tags(kit_index, key, &drafts)?))
    }
}
