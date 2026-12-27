//! Undo and redo for the open tag, through its journal, or for the selected
//! Chimp package when Chimp's surface is the one in front.

use super::*;
use std::collections::BTreeMap;

use anyhow::Context as _;

use crate::app::editor::LabelledStep;
use crate::core::document::apply::{DeferredOps, UndoStep, apply_ops_to_tag};
use crate::core::document::journal::{EditJournal, Snapshot, StepState};
use crate::core::document::{Committed, LayoutStamp};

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
        if self.step_linked_replace(&key, redo) || self.step_linked_action(&key, redo) { return; }
        self.step_tag_history(&key, redo);
    }

    /// Undo or Redo one step of `key`'s journal: the version the step holds
    /// is swapped in. A step whose bytes do not parse stays where it is.
    fn step_tag_history(&mut self, key: &str, redo: bool) {
        let verb = if redo { "Redo" } else { "Undo" };
        let index = self.model.active;
        let kit = &mut self.model.kits[index];
        let source = kit.source.as_ref();
        let stepped = kit.parsed_tags.get_mut(key).and_then(|doc| {
            let group_tag = doc.tag().group().tag;
            let stepped = doc.step_with(redo, |state| {
                state.to_tag_shared(|bytes| parse_step(source, group_tag, bytes)).map_err(|error| error.to_string())
            })?;
            Some(stepped.map(|step| (step, doc.id, doc.journal.last_step_lost_its_opposite())))
        });
        match stepped {
            None => self.model.warning(format!("Nothing to {}", verb.to_ascii_lowercase())),
            Some(Err(error)) => self.model.error(format!("{verb} failed: {error}")),
            Some(Ok(((committed, label), document, lost))) => {
                crate::app::editor::string_list::bump_history_epoch(&self.egui_ctx, document);
                self.commit_documents(index, vec![(key.to_owned(), committed)]);
                // The tag it left could not be recorded, so there is no step
                // back to it; said rather than discovered on the next
                // keypress. A tag's state is its shared version, so this is a
                // guard only.
                if lost {
                    let back = if redo { "undone" } else { "redone" };
                    self.model.error(format!("{verb}: {label} (this step cannot be {back})"));
                } else {
                    self.model.info(format!("{verb}: {label}"));
                }
            }
        }
    }

    /// The tag a journal step of `key` in kit `index` restores: the version
    /// it holds, shared, or its bytes parsed as the open document's group.
    fn restore_step(&self, index: usize, key: &str, state: &StepState) -> anyhow::Result<Arc<TagFile>> {
        state.to_tag_shared(|bytes| {
            let kit = &self.model.kits[index];
            let group_tag = kit.parsed_tags.get(key).map(|doc| doc.tag().group().tag).context("no open tag to restore")?;
            parse_step(kit.source.as_ref(), group_tag, bytes)
        })
    }

    /// Simulate replacing an open document with a fresh parse in tests.
    #[cfg(test)]
    pub(in crate::app) fn reparse_snapshot(&self, index: usize, key: &str, bytes: &[u8]) -> anyhow::Result<TagFile> {
        let state = StepState::Bytes(Arc::new(bytes.to_vec()));
        self.restore_step(index, key, &state).map(Arc::unwrap_or_clone)
    }

    /// Carry out one action of the user over one or several documents of a
    /// kit as one undo step with one label. Each must be open, writable, not
    /// reloading and have the layout its ops were made for; of several,
    /// either all are changed or none. An op that one document alone refuses
    /// is said, and what the others of its ops did stands, as after any edit.
    pub(in crate::app) fn apply_labelled_step(&mut self, kit_index: usize, step: LabelledStep) -> Result<(), String> {
        let LabelledStep { label, documents, own } = step;
        debug_assert!(own.is_empty(), "the pane adds its own ops to the documents");
        if self.model.editing_kit_is_read_only(kit_index) {
            return Err(crate::app::kits::tools::READ_ONLY_KIT_MESSAGE.to_owned());
        }
        let mut staged: Vec<(String, DeferredOps)> = Vec::with_capacity(documents.len());
        for (tag, opened_at, mut ops) in documents {
            let kit = &self.model.kits[kit_index];
            let Some(key) = self.documents.changes.open_key(kit, &tag) else {
                return Err(format!("{label}: {} is not open, so nothing was written.", tag.name));
            };
            if kit.loading_tags.contains(&key) {
                return Err(format!("{label}: {} is reloading; try again in a moment.", tag.name));
            }
            // A shifted block could make an op address a different row.
            if kit.parsed_tags[&key].layout_stamp() != opened_at {
                return Err(format!("{label}: the tag's blocks changed in the meantime, so nothing was written."));
            }
            self.prepare_doc_ops(kit_index, &key, &mut ops)?;
            if !ops.is_empty() {
                staged.push((key, ops));
            }
        }
        if staged.len() > 1 {
            let kit = &self.model.kits[kit_index];
            let game = kit.source.as_ref().and_then(|source| source.game);
            for (key, ops) in &staged {
                let mut copy = TagFile::clone(kit.parsed_tags[key].tag());
                apply_ops_to_tag(&mut copy, ops.clone(), game).map_err(|error| format!("{label}: {error}"))?;
            }
        }

        let kit = self.model.kits[kit_index].id;
        let mut commits = Vec::with_capacity(staged.len());
        let mut link = LinkedStep { label: label.to_owned(), ..LinkedStep::default() };
        let mut refused = None;
        for (key, ops) in staged {
            if let Some(doc) = self.model.kits[kit_index].parsed_tags.get_mut(&key) {
                doc.journal.end_edit_window();
            }
            let Some(applied) = self.apply_to_document(kit_index, &key, label, ops, UndoStep::Own) else {
                continue;
            };
            let of_a_field = applied.outcomes.into_iter().find_map(|outcome| outcome.result.err());
            refused = refused.or(applied.failure).or(of_a_field);
            let Some(committed) = applied.committed else {
                continue;
            };
            let doc = &self.model.kits[kit_index].parsed_tags[&key];
            if let Some(step) = doc.journal.undo_order() {
                link.documents.push((kit, key.clone(), doc.id));
                link.steps.push(step);
            }
            commits.push((key, committed));
        }
        self.commit_documents(kit_index, commits);
        if link.documents.len() > 1 {
            // Links otherwise leave only when a step finds a document closed.
            self.forget_dead_linked_steps();
            self.editor.linked_steps.push(link);
        }
        match refused {
            Some(error) => Err(format!("{label}: {error}")),
            None => Ok(()),
        }
    }

    /// Undo (`redo` false) or Redo what one action did to several documents
    /// (string rows moved between tags, an edit of a level and its resource
    /// tags), through [`Self::step_linked`]. True: the step was taken, or
    /// refused with the reason said. False: `key` steps alone, also once one
    /// of the documents was closed or reloaded.
    pub(in crate::app) fn step_linked_action(&mut self, key: &str, redo: bool) -> bool {
        let stepped = self.step_linked(
            linked_steps,
            key,
            redo,
            |app, link: &LinkedStep, place, index, stack| {
                let (kit, key, _) = &link.documents[place];
                let step = link.steps[place];
                if !stack.iter().any(|snapshot| snapshot.id == step) {
                    return Err(Status::error("The other tag's history changed. This linked step cannot be taken while both tags are open."));
                }
                if stack.last().is_none_or(|snapshot| snapshot.id != step) {
                    return Err(Status::warning(if redo {
                        "Redo the earlier steps in the other tag before redoing this linked step."
                    } else {
                        "Undo the newer edits in the other tag before undoing this linked step."
                    }));
                }
                if app.model.editing_kit_is_read_only(index) {
                    return Err(Status::warning("Every tag of this linked step must be writable to take it."));
                }
                // The step replaces the documents and forgets their drafts:
                // refuse while one holds an unfinished edit, which would be
                // lost, or is being read again, whose fresh read would be
                // dropped.
                if app.views[*kit].edit_buffers.has_changed_prefix(&format!("{key}|")) {
                    return Err(Status::warning("Finish or cancel the current edits in the linked tags before taking this step."));
                }
                if app.model.kits[index].loading_tags.contains(key) {
                    return Err(Status::warning("One of the linked tags is reloading; try again in a moment."));
                }
                Ok(())
            },
            "Could not restore the linked step",
            |_, _| (),
            |_, _, _, _, _| {},
        );
        match stepped {
            LinkedStepped::Alone => false,
            LinkedStepped::Stopped => true,
            LinkedStepped::Stepped { link, .. } => {
                self.model.info(format!("{}: {}", if redo { "Redo" } else { "Undo" }, link.label));
                true
            }
        }
    }

    /// Drop the linked steps that can never be taken again, as when one of
    /// their tags has just closed: nothing else would remove them.
    pub(in crate::app) fn forget_dead_linked_steps(&mut self) {
        let model = &self.model;
        self.editor.linked_steps.retain(|link| link.is_live(model));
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
    /// leaves every document as it was), then take each document's part.
    /// Once all of them hold their content they are committed, and
    /// `after_document` is called for each with its layout stamp from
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
        mut after_document: impl FnMut(&mut Self, &L, KitId, &str, LayoutStamp),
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
        let mut layouts = Vec::with_capacity(staged.len());
        let mut commits: BTreeMap<usize, Vec<(String, Committed)>> = BTreeMap::new();
        for ((&index, (_, key, _)), tag) in indices.iter().zip(&link.linked().documents).zip(staged) {
            let taken = self.take_linked_step(index, key, tag, redo);
            steps.push(taken.opposite);
            layouts.push(taken.previous_layout);
            commits.entry(index).or_default().push((key.clone(), taken.committed));
        }
        for (index, commits) in commits {
            self.commit_documents(index, commits);
        }
        for ((kit, key, _), previous_layout) in link.linked().documents.iter().zip(layouts) {
            after_document(self, &link, *kit, key, previous_layout);
        }
        let stored = links(self)[link_index].linked_mut();
        stored.steps = steps;
        stored.redo = !redo;
        LinkedStepped::Stepped { link, prepared }
    }

    /// Take one document's part of a linked step: step `key`'s journal in kit
    /// `index` to `tag` (taken from the step before any document of the link
    /// moved, so a failed parse cannot leave it half-stepped), end the
    /// Strings Editor's selection and forget the document's drafts.
    fn take_linked_step(&mut self, index: usize, key: &str, tag: Arc<TagFile>, redo: bool) -> TakenStep {
        let kit = self.model.kits[index].id;
        let doc = self.model.kits[index].parsed_tags.get_mut(key).expect("a linked step stages only open documents");
        let previous_layout = doc.layout_stamp();
        let (committed, _) = doc
            .step_with(redo, |_| Ok(tag))
            .expect("a linked step's guard refuses unless its step is on top")
            .expect("the step was parsed when it was staged");
        crate::app::editor::string_list::bump_history_epoch(&self.egui_ctx, doc.id);
        // No step has the number 0: were there no step back, the link would
        // never step again.
        let opposite = linked_stack(&doc.journal, !redo).last().map_or(0, |step| step.id);
        self.views[kit].edit_buffers.forget_tag(key);
        TakenStep { committed, opposite, previous_layout }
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

/// Parse the bytes of a journal step the way its document was read: with the
/// game and definitions of the kit's `source`, as the open document's group.
/// Classic (Halo CE / Halo 2) bytes are in classic format, which
/// `read_from_bytes` can't parse, so they go through the layout.
fn parse_step(source: Option<&LoadedSourceData>, group_tag: u32, bytes: Arc<Vec<u8>>) -> anyhow::Result<TagFile> {
    let definitions_root = source.and_then(|source| source.source.definitions_root());
    crate::core::source::read_tag_from_shared(bytes, source.and_then(|source| source.game), definitions_root, group_tag)
}

/// One document's part of a linked step, taken.
struct TakenStep {
    committed: Committed,
    /// The step now on the opposite stack.
    opposite: u64,
    previous_layout: LayoutStamp,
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
/// string-row move, an edit of a level and its resource tags, or a Replace
/// over several tags. Each document is named by its kit, its key there and
/// its id, beside the id of its part on the stack the link steps from next:
/// Undo's while `redo` is false, Redo's once it has been undone.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct LinkedStep {
    pub documents: Vec<(KitId, String, u64)>,
    pub steps: Vec<u64>,
    pub redo: bool,
    /// What the action did, for the status line.
    pub label: String,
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

    /// Whether the step could still be taken: every document is open and at
    /// least one still holds its part. A link that no side can step again is
    /// dead weight; one side still holding its part keeps the link, since
    /// that is what stops it undoing or redoing only a part of the action.
    fn is_live(&self, model: &Model) -> bool {
        let mut holds = false;
        for ((kit, key, id), &step) in self.documents.iter().zip(&self.steps) {
            let Some(index) = resolve_linked(model, *kit, key, *id) else { return false };
            let doc = &model.kits[index].parsed_tags[key];
            holds |= linked_stack(&doc.journal, self.redo).iter().any(|snapshot| snapshot.id == step);
        }
        holds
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

/// Where the links of one action over several documents live, for
/// [`Baboon::step_linked`].
fn linked_steps(app: &mut Baboon) -> &mut Vec<LinkedStep> {
    &mut app.editor.linked_steps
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
pub(in crate::app) fn linked_stack(journal: &EditJournal, redo: bool) -> &[Snapshot] {
    let (undo, redo_stack) = journal.stacks();
    if redo { redo_stack } else { undo }
}

#[cfg(test)]
mod tests {
    //! Undo and redo on the Chimp surface, and over linked tags.
    //!
    //! Ctrl+Z, Ctrl+Y and the Edit menu act on the selected tag. On the Chimp
    //! surface that tag is hidden, and changing it there would go unseen: they
    //! act on the selected package instead (see `chimp::edit`), and with none
    //! selected they do nothing.

    use super::*;
    use crate::app::chimp::KitSurface;
    use crate::app::loose_fixture::{LooseKit, app, edit_field};

    const KEY: &str = "ublock:pakchunk0:objects/vehicles/warthog";

    fn app_with_undoable_tag() -> Baboon {
        let definition = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("definitions")
            .join("haloce_evolved")
            .join("cinematic_scene.json");
        let tag = TagFile::new(definition).expect("build a tag from the CE schema");
        let mut document = TagDocument::modified(tag);
        // One undo step, whose content does not matter here.
        let _ = document.test_edit(|_| {});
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
        let doc = &app.model.kits[0].parsed_tags[KEY];
        let before = doc.share().0;
        let revision = doc.journal.revision();
        let bytes = doc.journal.stacks().0.last().unwrap().bytes().unwrap();
        app.undo_current_tag();
        assert!(app.model.status.text().starts_with("Undo failed"), "{}", app.model.status);
        let doc = &app.model.kits[0].parsed_tags[KEY];
        assert!(Arc::ptr_eq(&doc.share().0, &before));
        let journal = &doc.journal;
        assert_eq!(journal.revision(), revision);
        assert!(journal.can_undo(), "the broken step is still there");
        assert!(!journal.can_redo(), "nothing was stepped past");
        assert!(Arc::ptr_eq(&journal.stacks().0.last().unwrap().bytes().unwrap(), &bytes));
    }

    #[test]
    fn byte_backed_undo_and_redo_share_the_snapshot_payload() {
        let definition = crate::core::test_kits::test_definition_path("halo3_mcc/bitmap.json");
        let mut previous = TagFile::new(&definition).unwrap();
        let payload = vec![0x71; 20_000];
        previous.root_mut().field_path_mut("processed pixel data").unwrap()
            .set(TagFieldData::Data(payload.clone())).unwrap();
        let bytes = Arc::new(previous.write_to_bytes().unwrap());
        let mut document = TagDocument::modified(TagFile::new(&definition).unwrap());
        document.journal.restore(
            vec![Snapshot::new(StepState::Bytes(Arc::clone(&bytes)), "Pixels".to_owned())],
            Vec::new(),
        );
        document.note_history_replaced();
        let mut app = Baboon::for_test();
        app.model.kits[0].parsed_tags.insert(KEY.to_owned(), document);
        app.model.kits[0].selected_key = Some(KEY.to_owned());

        let assert_shared = |app: &Baboon| {
            let root = app.model.kits[0].parsed_tags[KEY].tag().root();
            let field = root.field_path("processed pixel data").unwrap();
            let restored = field.as_data().unwrap();
            assert_eq!(restored, payload.as_slice());
            let offset = (restored.as_ptr() as usize).checked_sub(bytes.as_ptr() as usize)
                .expect("pixels start inside the snapshot's buffer");
            assert!(offset <= bytes.len() - restored.len(), "pixels end inside the buffer");
        };
        app.undo_current_tag();
        assert_shared(&app);
        app.redo_current_tag();
        assert_eq!(app.model.status.text(), "Redo: Pixels");
        app.undo_current_tag();
        assert_shared(&app);
    }

    /// What one action did to two tags is undone and redone in both or in
    /// neither, and an action that one of them refuses changes none.
    #[test]
    fn an_action_over_two_tags_steps_as_one() {
        const FIELD: &str = "node list checksum";
        let kit = LooseKit::new("linked-action", "halo3_mcc");
        for name in ["one", "two"] {
            kit.write_mcc(name, "render_model", |_| {});
        }
        let mut app = app();
        kit.install(&mut app);
        let active = app.model.active;
        let keys = ["one.render_model", "two.render_model"].map(|name| kit.open(&mut app, name));
        let step = |app: &Baboon, inputs: [&str; 2]| {
            let kit = &app.model.kits[active];
            let source = kit.source.as_ref().expect("a source");
            let documents = keys.iter().zip(inputs).map(|(key, input)| {
                let entry = kit.entry_for_key(key).expect("a listed tag");
                let pending = vec![PendingFieldEdit { path: FIELD.to_owned(), input: input.to_owned() }];
                (
                    crate::core::source::store::tag_key(&source.tags, entry),
                    kit.parsed_tags[key].layout_stamp(),
                    DeferredOps { pending, ..DeferredOps::default() },
                )
            });
            LabelledStep { label: "Move objects", documents: documents.collect(), own: DeferredOps::default() }
        };
        let values = |app: &Baboon| {
            keys.each_ref().map(|key| {
                let value = app.model.kits[active].parsed_tags[key].tag().root().field_path(FIELD).and_then(|field| field.value());
                match value {
                    Some(TagFieldData::LongInteger(value)) => value,
                    other => panic!("{FIELD} is a long integer, got {other:?}"),
                }
            })
        };
        let before = values(&app);

        let refused = step(&app, ["7", "not a number"]);
        assert!(app.apply_labelled_step(active, refused).is_err());
        assert_eq!(values(&app), before, "neither was changed");
        assert!(app.editor.linked_steps.is_empty());

        let moved = step(&app, ["7", "8"]);
        app.apply_labelled_step(active, moved).expect("both take it");
        assert_eq!(values(&app), [7, 8]);
        // A linked step can contain a byte-backed snapshot (the journal may
        // compact older steps) alongside an in-memory one.
        let doc = app.model.kits[active].parsed_tags.get_mut(&keys[0]).unwrap();
        let undo = doc.journal.stacks().0.last().unwrap();
        let encoded = Snapshot::restored(undo.id, undo.bytes().unwrap(), undo.label.clone());
        doc.journal.restore(vec![encoded], Vec::new());
        doc.note_history_replaced();

        // A failure in the second document must not step the first, even
        // after the first document's byte-backed snapshot has been parsed.
        let doc = app.model.kits[active].parsed_tags.get_mut(&keys[1]).unwrap();
        let original = doc.journal.stacks().0.last().unwrap().clone();
        let broken = Snapshot::restored(original.id, Arc::new(b"not a tag".to_vec()), original.label.clone());
        doc.journal.restore(vec![broken], Vec::new());
        let revisions = keys.each_ref().map(|key| app.model.kits[active].parsed_tags[key].journal.revision());
        app.undo_current_tag();
        assert_eq!(values(&app), [7, 8]);
        assert_eq!(
            keys.each_ref().map(|key| app.model.kits[active].parsed_tags[key].journal.revision()),
            revisions,
        );
        assert!(app.model.status.text().starts_with("Could not restore the linked step"));
        app.model.kits[active].parsed_tags.get_mut(&keys[1]).unwrap().journal.restore(vec![original], Vec::new());

        app.undo_current_tag();
        assert_eq!(values(&app), before, "{}", app.model.status);
        assert_eq!(app.model.status.text(), "Undo: Move objects");
        app.redo_current_tag();
        assert_eq!(values(&app), [7, 8]);

        // The second tag is the selected one; a newer edit lies on the first.
        edit_field(&mut app, &keys[0], FIELD, "9");
        app.undo_current_tag();
        assert_eq!(values(&app), [9, 8], "{}", app.model.status);
        assert!(app.model.status.text().contains("newer edits"), "{}", app.model.status);

        // With the first tag closed the second steps alone.
        app.model.kits[active].parsed_tags.remove(&keys[0]);
        app.forget_dead_linked_steps();
        assert!(app.editor.linked_steps.is_empty());
        app.undo_current_tag();
        assert!(!app.model.kits[active].parsed_tags[&keys[1]].journal.can_undo());
    }
}
