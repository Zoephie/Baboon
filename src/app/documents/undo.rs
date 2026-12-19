//! Undo and redo for the open tag, through its journal, or for the selected
//! Chimp package when Chimp's surface is the one in front.

use super::*;
use anyhow::Context as _;
use crate::core::document::journal::Snapshot;

/// Why an edit is refused on a tag whose read from disk has not landed.
pub(in crate::app) const RELOADING_REFUSAL: &str = "This tag is reloading; try again in a moment";

impl Baboon {
    pub(in crate::app) fn undo_current_tag(&mut self) {
        self.step_current_history(false);
    }

    pub(in crate::app) fn redo_current_tag(&mut self) {
        self.step_current_history(true);
    }

    /// Undo (`redo` false) or Redo in whatever is in front: the function
    /// popup, Chimp's journal, a linked step, or the history target's journal.
    fn step_current_history(&mut self, redo: bool) {
        if let Some(window) = self.dialogs.get_mut::<crate::app::editor::FunctionPopupWindow>()
            && let Some(popup) = window.popup.as_mut()
        {
            popup.step_history(redo);
            return;
        }
        if self.chimp_surface_is_active() {
            self.step_current_chimp_journal(redo);
            return;
        }
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some(key) = self.history_target_for(redo) else {
            self.model.warning(if redo { "Nothing to redo" } else { "Nothing to undo" });
            return;
        };
        if self.refuse_while_reloading(&key) { return; }
        if self.step_linked_replace(&key, redo) || self.step_linked_string_rows(&key, redo) { return; }
        self.step_tag_history(&key, redo);
    }

    /// Undo or Redo one step of `key`'s journal: the version the step holds
    /// is swapped in. A step that is bytes (read back from a recovery file,
    /// or compacted) is parsed before the journal moves: taking the step
    /// first lost it for good when they failed to parse, and the next Undo
    /// skipped past it.
    fn step_tag_history(&mut self, key: &str, redo: bool) {
        let verb = if redo { "Redo" } else { "Undo" };
        let peeked = self.model.kits[self.model.active].parsed_tags.get(key).and_then(|doc| {
            (if redo { doc.journal.peek_redo() } else { doc.journal.peek_undo() }).cloned()
        });
        let Some(state) = peeked else {
            self.model.warning(format!("Nothing to {}", verb.to_ascii_lowercase()));
            return;
        };
        let tag = match self.restore_step(self.model.active, key, &state) {
            Ok(tag) => tag,
            Err(error) => {
                self.model.error(format!("{verb} failed: {error}"));
                return;
            }
        };
        let stepped = self.model.kits[self.model.active].parsed_tags.get_mut(key).and_then(|doc| {
            let before = doc.content_stamp();
            let id = if redo { doc.journal.redo_order() } else { doc.journal.undo_order() }?;
            let step = if redo { doc.journal_redo() } else { doc.journal_undo() };
            step.map(|(_, label)| (label, doc.journal.last_step_lost_its_opposite(), id, before))
        });
        if let Some((label, lost, id, before)) = stepped {
            self.install_restored_tag(key, tag, &label, verb);
            self.record_scenario_commit(self.model.active, |changed| changed == key);
            let kit = &self.model.kits[self.model.active];
            if let Some(doc) = kit.parsed_tags.get(key) {
                crate::app::model_preview::next::host::panel::restore_placement_deletion(
                    &self.egui_ctx, key, id, before, doc.content_stamp(), redo,
                );
            }
            if self.model.prefs.model_preview_unsaved_edits
                && kit.source.as_ref().and_then(|source| source.game) == Some(blam_tags::game::GameId::Halo2)
            {
                crate::app::audio::scene::pose_document_edited(&self.egui_ctx, kit.id, key);
            }
            // The tag it left could not be recorded, so there is no step
            // back to it; said rather than discovered on the next keypress.
            // A tag's state is its shared version, so this is a guard only.
            if lost {
                let back = if redo { "undone" } else { "redone" };
                self.model.error(format!("{verb}: {label} (this step cannot be {back})"));
            }
        }
    }

    /// The tag a journal step of `key` in kit `index` restores: the version
    /// it holds, shared, or its bytes parsed by [`Self::reparse_snapshot`].
    pub(in crate::app) fn restore_step(
        &self,
        index: usize,
        key: &str,
        state: &crate::core::document::journal::StepState,
    ) -> anyhow::Result<Arc<TagFile>> {
        state.to_tag(|bytes| self.reparse_snapshot(index, key, bytes))
    }

    /// Parse a journal step's bytes of `key` in kit `index` the way its
    /// document was read: with the kit's game and definitions, as the open
    /// document's group. Classic (Halo CE / Halo 2) bytes are in classic
    /// format, which `read_from_bytes` can't parse, so they go through the
    /// layout. Every bytes step restores through it (see
    /// [`Self::restore_step`]).
    pub(in crate::app) fn reparse_snapshot(&self, index: usize, key: &str, bytes: &[u8]) -> anyhow::Result<TagFile> {
        let kit = &self.model.kits[index];
        let group_tag = kit.parsed_tags.get(key).map(|doc| doc.tag().group().tag).context("no open tag to restore")?;
        let source = kit.source.as_ref();
        let definitions_root = source.and_then(|source| source.source.definitions_root());
        crate::core::source::read_tag_from_bytes(bytes, source.and_then(|source| source.game), definitions_root, group_tag)
    }

    /// Put a restored `tag` in `key`'s document and drop what was derived
    /// from the old one.
    fn install_restored_tag(&mut self, key: &str, tag: Arc<TagFile>, label: &str, verb: &str) {
        if let Some(doc) = self.model.kits[self.model.active].parsed_tags.get_mut(key) {
            doc.replace_shared(tag);
            doc.dirty.touch();
            doc.note_layout_change();
            doc.settle_after_step();
            crate::app::editor::string_list::bump_history_epoch(&self.egui_ctx,doc.id);
        }
        let active = self.model.active;
        self.invalidate_tag_caches_in(active, key);
        self.model.info(format!("{verb}: {label}"));
    }

    /// Where a linked history (a cross-tag string-row move, a Replace All
    /// across tags) would step from `key` in the active kit: the kit, the
    /// document's id, and the id of the step on top of the stack Undo
    /// (`redo` false) or Redo takes from. `None` when there is no such step.
    pub(in crate::app) fn linked_step_top(&self, key: &str, redo: bool) -> Option<(KitId, u64, u64)> {
        let kit = &self.model.kits[self.model.active];
        let doc = kit.parsed_tags.get(key)?;
        let step = linked_stack(&doc.journal, redo).last()?.id;
        Some((kit.id, doc.id, step))
    }

    /// Undo (`redo` false) or Redo a linked step from `key` in the active
    /// kit: find the link in `links` whose part in that document is on top
    /// of its stack, check every document with `guard` and stage its
    /// restored tag before any journal moves (so a refusal or a failed parse
    /// leaves every document as it was), then take each document's part,
    /// calling `after_document` with the document's layout stamp from
    /// before. The stored link then steps the other way.
    ///
    /// A link with a document closed or reloaded meanwhile is dissolved:
    /// each survivor keeps its own history and steps alone. `guard` gets the
    /// link, the document's place in it, its kit index and the stack it
    /// steps from, and must refuse unless the link's step is on top.
    /// `prepare` runs once every document is staged, before any is stepped.
    #[allow(clippy::too_many_arguments, reason = "each caller supplies its own guard, message and hooks around one shared walk")]
    pub(in crate::app) fn step_linked<L: HasLinkedStep, P>(
        &mut self,
        links: fn(&mut Self) -> &mut Vec<L>,
        key: &str,
        redo: bool,
        guard: impl Fn(&Self, &L, usize, usize, &[Snapshot]) -> Result<(), Status>,
        restore_failed: &str,
        prepare: impl FnOnce(&Self, &L) -> P,
        mut after_document: impl FnMut(&mut Self, &L, KitId, &str, crate::core::document::LayoutStamp),
    ) -> LinkedStepped<L, P> {
        let Some((kit, id, step)) = self.linked_step_top(key, redo) else {
            return LinkedStepped::Alone;
        };
        let Some(link_index) = links(self).iter().position(|link| link.linked().holds(kit, key, id, step, redo)) else {
            return LinkedStepped::Alone;
        };
        let link = links(self)[link_index].clone();
        let Some(indices) = link
            .linked()
            .documents
            .iter()
            .map(|(kit, key, id)| resolve_linked(&self.model, *kit, key, *id))
            .collect::<Option<Vec<_>>>()
        else {
            links(self).remove(link_index);
            return LinkedStepped::Alone;
        };
        let mut staged = Vec::with_capacity(indices.len());
        for (place, (&index, (_, key, _))) in indices.iter().zip(&link.linked().documents).enumerate() {
            let stack = linked_stack(&self.model.kits[index].parsed_tags[key].journal, redo);
            if let Err(status) = guard(self, &link, place, index, stack) {
                self.model.set_status(status);
                return LinkedStepped::Stopped;
            }
            let state = &stack.last().expect("a linked step's guard refuses unless its step is on top").state;
            match self.restore_step(index, key, state) {
                Ok(tag) => staged.push(tag),
                Err(error) => {
                    self.model.error(format!("{restore_failed}: {error}"));
                    return LinkedStepped::Stopped;
                }
            }
        }
        let prepared = prepare(self, &link);
        let mut steps = Vec::with_capacity(staged.len());
        for ((&index, (kit, key, _)), tag) in indices.iter().zip(&link.linked().documents).zip(staged) {
            let (opposite, previous_layout) = self.install_linked_step(index, key, tag, redo);
            steps.push(opposite);
            after_document(self, &link, *kit, key, previous_layout);
        }
        for (place, &index) in indices.iter().enumerate() {
            if !indices[..place].contains(&index) {
                let kit_id = self.model.kits[index].id;
                self.record_scenario_commit(index, |key| link.linked().documents.iter().any(|(kit, changed, _)| *kit == kit_id && changed == key));
            }
        }
        let stored = links(self)[link_index].linked_mut();
        stored.steps = steps;
        stored.redo = !redo;
        LinkedStepped::Stepped { link, prepared }
    }

    /// Take one document's part of a linked step: step `key`'s journal in kit
    /// `index`, install `tag` (taken from the step before any document of
    /// the link moved, so a failed parse cannot leave it half-stepped),
    /// settle the document, end the Strings Editor's selection, forget its
    /// drafts and drop what was derived from it. Returns the id of the step
    /// now on the opposite stack, and the document's layout stamp from before.
    fn install_linked_step(
        &mut self,
        index: usize,
        key: &str,
        tag: Arc<TagFile>,
        redo: bool,
    ) -> (u64, crate::core::document::LayoutStamp) {
        let kit = self.model.kits[index].id;
        let doc = self.model.kits[index].parsed_tags.get_mut(key).expect("a linked step stages only open documents");
        let previous_layout = doc.layout_stamp();
        if redo { doc.journal_redo(); } else { doc.journal_undo(); }
        doc.replace_shared(tag);
        doc.dirty.touch();
        doc.note_layout_change();
        doc.settle_after_step();
        crate::app::editor::string_list::bump_history_epoch(&self.egui_ctx, doc.id);
        let opposite = linked_stack(&doc.journal, !redo).last().expect("the step just taken").id;
        self.views[kit].edit_buffers.forget_tag(key);
        self.invalidate_tag_caches_in(index, key);
        (opposite, previous_layout)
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

    /// The document Undo (`redo` false) or Redo steps: the history target's,
    /// or for a scenario tab the newest step of it and the resource tags it
    /// edits (`Kit::history_document`).
    fn history_target_for(&self, redo: bool) -> Option<String> {
        let key = self.history_target()?;
        Some(self.model.kits[self.model.active].history_document(&key, redo))
    }

    /// A tag reading again from disk (after a move rewrote it, say) is
    /// read-only until the read lands. Undo, Redo, Replace or Fix Tag
    /// Dependencies then would mark the old document dirty, the fresh read
    /// would be dropped, and Save would write the old paths back.
    pub(in crate::app) fn refuse_while_reloading(&mut self, key: &str) -> bool {
        let reloading = self.model.kits[self.model.active].loading_tags.contains(key);
        if reloading {
            self.model.warning(RELOADING_REFUSAL);
        }
        reloading
    }

    /// Apply a step returned by the journal: swap its tag (or its bytes
    /// parsed) into the document and invalidate derived caches.
    #[cfg(test)]
    pub(in crate::app) fn restore_snapshot(
        &mut self,
        key: &str,
        restored: Option<(crate::core::document::journal::StepState, String)>,
        verb: &str,
    ) {
        match restored {
            Some((state, label)) => match self.restore_step(self.model.active, key, &state) {
                Ok(tag) => self.install_restored_tag(key, tag, &label, verb),
                Err(error) => self.model.error(format!("{verb} failed: {error}")),
            },
            None => {
                self.model.warning(format!("Nothing to {}", verb.to_ascii_lowercase()));
            }
        }
    }

    pub(in crate::app) fn can_undo_current(&self) -> bool {
        self.can_step_current(false)
    }

    pub(in crate::app) fn can_redo_current(&self) -> bool {
        self.can_step_current(true)
    }

    /// Whether Undo (`redo` false) or Redo has a step in whatever is in front.
    fn can_step_current(&self, redo: bool) -> bool {
        if let Some(window) = self.dialogs.get::<crate::app::editor::FunctionPopupWindow>()
            && let Some(popup) = window.popup.as_ref()
        {
            return popup.can_step_history(redo);
        }
        if self.chimp_surface_is_active() {
            return self.can_step_chimp_journal(redo);
        }
        if self.model.editing_kit_is_read_only(self.model.active) {
            return false;
        }
        let kit = &self.model.kits[self.model.active];
        self.history_target_for(redo)
            .as_ref()
            .filter(|key| !kit.loading_tags.contains(*key))
            .and_then(|key| kit.parsed_tags.get(key))
            .is_some_and(|doc| if redo { doc.journal.can_redo() } else { doc.journal.can_undo() })
    }
}

/// Where a window claims Undo and Redo for a document of its own.
fn history_target_id() -> egui::Id {
    egui::Id::unique("baboon_history_target")
}

/// Claim Undo and Redo for `key` in `kit` for this pass: a window that shows
/// a document other than the selected tab's calls it every pass it has focus.
pub(in crate::app) fn claim_history_target(ctx: &egui::Context, kit: KitId, key: &str) {
    let pass = crate::app::ui_kit::frame_pass(ctx);
    ctx.data_mut(|data| data.insert_temp(history_target_id(), (kit, key.to_owned(), pass)));
}

/// The document claimed for Undo and Redo, if the claim is from this pass or
/// the one before: shortcuts are read before the windows draw.
fn claimed_history_target(ctx: &egui::Context) -> Option<(KitId, String)> {
    let pass = crate::app::ui_kit::frame_pass(ctx);
    ctx.data(|data| data.get_temp::<(KitId, String, u64)>(history_target_id()))
        .filter(|(_, _, claimed)| claimed + 1 >= pass)
        .map(|(kit, key, _)| (kit, key))
}

/// A history step taken across several documents at once: a cross-tag
/// string-row move, or a Replace over several tags. Each document is named
/// by its kit, its key there and its id, beside the id of its part on the
/// stack the link steps from next: Undo's while `redo` is false, Redo's
/// once it has been undone.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct LinkedStep {
    pub documents: Vec<(KitId, String, u64)>,
    pub steps: Vec<u64>,
    pub redo: bool,
}

impl LinkedStep {
    /// Whether the link's part in document `id` at `key` in kit `kit` is
    /// `step`, on the stack Undo (`redo` false) or Redo takes from.
    fn holds(&self, kit: KitId, key: &str, id: u64, step: u64, redo: bool) -> bool {
        self.redo == redo
            && self.documents.iter().zip(&self.steps).any(|((document_kit, path, document), expected)| {
                *document_kit == kit && path == key && *document == id && *expected == step
            })
    }
}

/// A link [`Baboon::step_linked`] steps: a [`LinkedStep`], with whatever
/// its kind keeps beside it.
pub(in crate::app) trait HasLinkedStep: Clone {
    fn linked(&self) -> &LinkedStep;
    fn linked_mut(&mut self) -> &mut LinkedStep;
}

impl HasLinkedStep for LinkedStep {
    fn linked(&self) -> &LinkedStep {
        self
    }

    fn linked_mut(&mut self) -> &mut LinkedStep {
        self
    }
}

/// What [`Baboon::step_linked`] did.
pub(in crate::app) enum LinkedStepped<L, P> {
    /// No link steps from the document, or its link was dissolved: it
    /// steps alone.
    Alone,
    /// The link was refused or could not be restored; the status says why
    /// and nothing moved.
    Stopped,
    /// Every document of `link` (as it was before) stepped; `prepared` is
    /// what `prepare` returned.
    Stepped { link: L, prepared: P },
}

/// The kit index of document `id` at `key` in kit `kit` while it is open
/// as the same document: a linked step's, or the string-row clipboard's.
pub(in crate::app) fn resolve_linked(model: &Model, kit: KitId, key: &str, id: u64) -> Option<usize> {
    let index = model.kit_index(kit)?;
    model.kits[index].parsed_tags.get(key).filter(|doc| doc.id == id)?;
    Some(index)
}

/// The stack Undo (`redo` false) or Redo takes its step from.
pub(in crate::app) fn linked_stack(journal: &crate::core::document::journal::EditJournal, redo: bool) -> &[Snapshot] {
    let (undo, redo_stack) = journal.stacks();
    if redo { redo_stack } else { undo }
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
        document.journal_begin_edit("Edit");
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
        assert!(app.model.status.text().contains("reloading"), "{}", app.model.status);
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
        assert!(app.model.status.text().starts_with("Undo failed"), "{}", app.model.status);
        let journal = &app.model.kits[0].parsed_tags[KEY].journal;
        assert!(journal.can_undo(), "the broken step is still there");
        assert!(!journal.can_redo(), "nothing was stepped past");
        assert_eq!(journal.peek_undo().map(|state| state.test_bytes()), Some(b"not a tag".to_vec()));
    }
}
