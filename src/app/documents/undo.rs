//! Undo and redo for the open tag, through its journal, or for the selected
//! Chimp package when Chimp's surface is the one in front.

use super::*;
use anyhow::Context as _;

/// Why an edit is refused on a tag whose read from disk has not landed.
pub(in crate::app) const RELOADING_REFUSAL: &str = "This tag is reloading; try again in a moment";

impl Baboon {
    pub(in crate::app) fn undo_current_tag(&mut self) {
        if let Some(window) = self.dialogs.get_mut::<crate::app::editor::FunctionPopupWindow>()
            && let Some(popup) = window.popup.as_mut()
        {
            popup.step_history(false);
            return;
        }
        if self.chimp_surface_is_active() {
            self.step_current_chimp_journal(false);
            return;
        }
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some(key) = self.history_target() else {
            self.model.status = "Nothing to undo".to_owned();
            return;
        };
        if self.refuse_while_reloading(&key) { return; }
        if self.step_linked_replace(&key, false) || self.step_linked_string_rows(&key, false) { return; }
        self.step_tag_history(&key, false);
    }

    pub(in crate::app) fn redo_current_tag(&mut self) {
        if let Some(window) = self.dialogs.get_mut::<crate::app::editor::FunctionPopupWindow>()
            && let Some(popup) = window.popup.as_mut()
        {
            popup.step_history(true);
            return;
        }
        if self.chimp_surface_is_active() {
            self.step_current_chimp_journal(true);
            return;
        }
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some(key) = self.history_target() else {
            self.model.status = "Nothing to redo".to_owned();
            return;
        };
        if self.refuse_while_reloading(&key) { return; }
        if self.step_linked_replace(&key, true) || self.step_linked_string_rows(&key, true) { return; }
        self.step_tag_history(&key, true);
    }

    /// Undo or Redo one step of `key`'s journal. The step's bytes are parsed
    /// before the journal moves: taking the step first lost it for good when
    /// they failed to parse, and the next Undo skipped past it.
    fn step_tag_history(&mut self, key: &str, redo: bool) {
        let verb = if redo { "Redo" } else { "Undo" };
        let peeked = self.model.kits[self.model.active].parsed_tags.get(key).and_then(|doc| {
            (if redo { doc.journal.peek_redo() } else { doc.journal.peek_undo() }).cloned()
        });
        let Some(bytes) = peeked else {
            self.model.status = format!("Nothing to {}", verb.to_ascii_lowercase());
            return;
        };
        let tag = match self.parse_snapshot(key, &bytes) {
            Ok(tag) => tag,
            Err(error) => {
                self.model.status = format!("{verb} failed: {error}");
                return;
            }
        };
        let stepped = self.model.kits[self.model.active].parsed_tags.get_mut(key).and_then(|doc| {
            let step = if redo { doc.journal.redo(&doc.tag) } else { doc.journal.undo(&doc.tag) };
            step.map(|(_, label)| (label, doc.journal.last_step_lost_its_opposite()))
        });
        if let Some((label, lost)) = stepped {
            self.install_restored_tag(key, tag, &label, verb);
            // The tag it left could not be serialized, so there is no step
            // back to it; said rather than discovered on the next keypress.
            if lost {
                let back = if redo { "undone" } else { "redone" };
                self.model.status = format!("{verb}: {label} (this step cannot be {back})");
            }
        }
    }

    /// Parse a journal snapshot of `key` the way its document was read.
    /// Classic (Halo CE / Halo 2) snapshots are serialized in classic format,
    /// which `read_from_bytes` can't parse, so they go through the layout.
    fn parse_snapshot(&self, key: &str, bytes: &[u8]) -> anyhow::Result<TagFile> {
        let group_tag = self.model.kits[self.model.active]
            .parsed_tags
            .get(key)
            .map(|doc| doc.tag.group().tag)
            .context("no open tag to restore")?;
        let game = self.model.source_game();
        let definitions_root = self.model.source_definitions_root().map(Path::to_owned);
        crate::core::source::read_tag_from_bytes(bytes, game, definitions_root.as_deref(), group_tag)
    }

    /// Put a restored `tag` in `key`'s document and drop what was derived
    /// from the old one.
    fn install_restored_tag(&mut self, key: &str, tag: TagFile, label: &str, verb: &str) {
        if let Some(doc) = self.model.kits[self.model.active].parsed_tags.get_mut(key) {
            doc.tag = tag;
            doc.dirty.touch();
            doc.note_layout_change();
            doc.settle_after_step();
            crate::app::editor::string_list::clear_selection_after_history(&self.egui_ctx,doc.id);
        }
        let active = self.model.active;
        self.invalidate_tag_caches_in(active, key);
        self.model.status = format!("{verb}: {label}");
    }

    /// The document Undo and Redo act on: one a window over the tabs claimed
    /// for them this pass or the last (the Material Editor, for the shader
    /// it shows, while it has focus), else the selected tag. A claim from
    /// another kit is ignored, as the actions land in the active one.
    fn history_target(&self) -> Option<String> {
        let kit = &self.model.kits[self.model.active];
        claimed_history_target(&self.egui_ctx)
            .filter(|(claimant, key)| *claimant == kit.id && kit.parsed_tags.contains_key(key))
            .map(|(_, key)| key)
            .or_else(|| kit.selected_key.clone())
    }

    /// A tag reading again from disk (after a move rewrote it, say) is
    /// read-only until the read lands. Undo, Redo, Replace or Fix Tag
    /// Dependencies then would mark the old document dirty, the fresh read
    /// would be dropped, and Save would write the old paths back.
    pub(in crate::app) fn refuse_while_reloading(&mut self, key: &str) -> bool {
        let reloading = self.model.kits[self.model.active].loading_tags.contains(key);
        if reloading {
            self.model.status = RELOADING_REFUSAL.to_owned();
        }
        reloading
    }

    /// Apply a snapshot returned by the journal: re-parse the bytes into the
    /// document and invalidate derived caches.
    #[cfg(test)]
    pub(in crate::app) fn restore_snapshot(
        &mut self,
        key: &str,
        restored: Option<(Arc<Vec<u8>>, String)>,
        verb: &str,
    ) {
        match restored {
            Some((bytes, label)) => match self.parse_snapshot(key, &bytes) {
                Ok(tag) => self.install_restored_tag(key, tag, &label, verb),
                Err(error) => self.model.status = format!("{verb} failed: {error}"),
            },
            None => {
                self.model.status = format!("Nothing to {}", verb.to_ascii_lowercase());
            }
        }
    }

    pub(in crate::app) fn can_undo_current(&self) -> bool {
        if let Some(window) = self.dialogs.get::<crate::app::editor::FunctionPopupWindow>()
            && let Some(popup) = window.popup.as_ref()
        {
            return popup.can_step_history(false);
        }
        if self.chimp_surface_is_active() {
            return self.can_step_chimp_journal(false);
        }
        if self.model.editing_kit_is_read_only(self.model.active) {
            return false;
        }
        let kit = &self.model.kits[self.model.active];
        self.history_target()
            .as_ref()
            .filter(|key| !kit.loading_tags.contains(*key))
            .and_then(|key| kit.parsed_tags.get(key))
            .is_some_and(|doc| doc.journal.can_undo())
    }

    pub(in crate::app) fn can_redo_current(&self) -> bool {
        if let Some(window) = self.dialogs.get::<crate::app::editor::FunctionPopupWindow>()
            && let Some(popup) = window.popup.as_ref()
        {
            return popup.can_step_history(true);
        }
        if self.chimp_surface_is_active() {
            return self.can_step_chimp_journal(true);
        }
        if self.model.editing_kit_is_read_only(self.model.active) {
            return false;
        }
        let kit = &self.model.kits[self.model.active];
        self.history_target()
            .as_ref()
            .filter(|key| !kit.loading_tags.contains(*key))
            .and_then(|key| kit.parsed_tags.get(key))
            .is_some_and(|doc| doc.journal.can_redo())
    }
}

/// Where a window claims Undo and Redo for a document of its own.
fn history_target_id() -> egui::Id {
    egui::Id::unique("baboon_history_target")
}

/// Claim Undo and Redo for `key` in `kit` for this pass: a window that shows
/// a document other than the selected tab's calls it every pass it has focus.
pub(in crate::app) fn claim_history_target(ctx: &egui::Context, kit: KitId, key: &str) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| data.insert_temp(history_target_id(), (kit, key.to_owned(), pass)));
}

/// The document claimed for Undo and Redo, if the claim is from this pass or
/// the one before: shortcuts are read before the windows draw.
fn claimed_history_target(ctx: &egui::Context) -> Option<(KitId, String)> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|data| data.get_temp::<(KitId, String, u64)>(history_target_id()))
        .filter(|(_, _, claimed)| claimed + 1 >= pass)
        .map(|(kit, key, _)| (kit, key))
}

#[cfg(test)]
mod tests {
    //! Undo and redo on the Chimp surface.
    //!
    //! Ctrl+Z, Ctrl+Y and the Edit menu act on the selected tag. On the Chimp
    //! surface that tag is hidden, so they used to change it without the user
    //! seeing anything happen. There they act on the selected package instead
    //! (see `chimp::edit`), and with none selected they do nothing.

    use super::*;
    use crate::app::chimp::KitSurface;

    const KEY: &str = "ublock:pakchunk0:objects/vehicles/warthog";

    fn app_with_undoable_tag() -> Baboon {
        let definition = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("definitions")
            .join("haloce_evolved")
            .join("cinematic_scene.json");
        let tag = TagFile::new(definition).expect("build a tag from the CE schema");
        let mut document = TagDocument::modified(tag);
        document.journal.begin_edit(&document.tag, "Edit");
        document.journal.end_edit_window();
        let mut app = Baboon::for_test();
        app.model.prefs.enable_chimp = true;
        app.model.kits[0].parsed_tags.insert(KEY.to_owned(), document);
        app.model.kits[0].selected_key = Some(KEY.to_owned());
        app
    }

    fn can_undo_tag(app: &Baboon) -> bool {
        app.model.kits[0].parsed_tags[KEY].journal.can_undo()
    }

    #[test]
    fn undo_on_the_chimp_surface_leaves_the_hidden_tag_alone() {
        let mut app = app_with_undoable_tag();
        app.views[app.model.kits[0].id].surface = KitSurface::Chimp;

        assert!(!app.can_undo_current(), "the Edit menu's Undo is disabled");
        app.undo_current_tag();
        assert!(can_undo_tag(&app), "the hidden tag's history is untouched");
        app.redo_current_tag();
        assert!(!app.model.kits[0].parsed_tags[KEY].journal.can_redo());

        // Back on the tag surface, the same undo acts on the tag.
        app.views[app.model.kits[0].id].surface = KitSurface::Tags;
        assert!(app.can_undo_current());
        app.undo_current_tag();
        assert!(!can_undo_tag(&app));
        assert!(app.model.kits[0].parsed_tags[KEY].journal.can_redo());
    }

    /// While a tag reads again from disk after a refactor, its pane is
    /// read-only and Undo and Redo leave it alone: changing the old document
    /// then would drop the fresh read and let Save write old paths back.
    #[test]
    fn undo_waits_while_the_tag_reloads() {
        let mut app = app_with_undoable_tag();
        app.model.kits[0].loading_tags.insert(KEY.to_owned());
        assert!(!app.can_undo_current(), "the Edit menu's Undo is disabled");
        app.undo_current_tag();
        assert!(can_undo_tag(&app), "the tag's history is untouched");
        assert!(app.model.status.contains("reloading"), "{}", app.model.status);
        app.model.kits[0].loading_tags.clear();
        app.undo_current_tag();
        assert!(!can_undo_tag(&app));
    }

    /// A step whose bytes cannot be parsed stays where it is: Undo says it
    /// failed, and neither history loses a step.
    #[test]
    fn a_failed_undo_keeps_its_step() {
        let mut app = app_with_undoable_tag();
        app.model.kits[0]
            .parsed_tags
            .get_mut(KEY)
            .unwrap()
            .journal
            .push_undo_bytes_for_test(b"not a tag".to_vec(), "Broken");
        app.undo_current_tag();
        assert!(app.model.status.starts_with("Undo failed"), "{}", app.model.status);
        let journal = &app.model.kits[0].parsed_tags[KEY].journal;
        assert!(journal.can_undo(), "the broken step is still there");
        assert!(!journal.can_redo(), "nothing was stepped past");
        assert_eq!(journal.peek_undo().map(|bytes| bytes.as_slice()), Some(&b"not a tag"[..]));
    }
}
