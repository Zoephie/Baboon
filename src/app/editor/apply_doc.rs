//! Applying the edits the UI collected to an open tag: the read-only
//! refusal, the undo step, draft bookkeeping and the status line around
//! `core::document::apply`, and telling everybody who shows the tag.

use super::*;
use crate::app::ui_kit::pace::window_hidden;

impl Baboon {
    /// Commit the changed drafts `which` names, in every kit, as their rows
    /// would have. Returns whether any did.
    pub(in crate::app) fn commit_drafts(&mut self, which: DraftFlush) -> bool {
        let mut committed = false;
        for kit_index in 0..self.model.kits.len() {
            let kit = self.model.kits[kit_index].id;
            for (tag_key, ops) in self.views[kit].edit_buffers.take_uncommitted(which) {
                committed = true;
                match ops {
                    Ok(ops) => {
                        self.apply_doc_ops(kit_index, &tag_key, "Edit", ops, UndoStep::Coalesce);
                    }
                    Err(error) => self.model.error(error),
                }
            }
        }
        committed
    }

    /// Apply edits the UI collected to one open tag: the one entry every
    /// UI-originated edit goes through, so each gets the same undo step, the
    /// same read-only refusal, the same draft bookkeeping, the same status
    /// line and the same commit. A step that joins the last one while a
    /// mouse button is held is an unsettled change: its end is published too.
    ///
    /// `None` when nothing was applied: the tag is not open in `kit_index`,
    /// or the kit is read-only (which says so on the status line when there
    /// was something to refuse).
    pub(in crate::app) fn apply_doc_ops(
        &mut self,
        kit_index: usize,
        tag_key: &str,
        label: &str,
        mut ops: DeferredOps,
        step: UndoStep,
    ) -> Option<AppliedDeferredOps> {
        if self.model.editing_kit_is_read_only(kit_index) {
            if !ops.is_empty() {
                self.refuse_read_only_edit(kit_index);
            }
            if let Some(doc) = self.model.kits[kit_index].parsed_tags.get_mut(tag_key) {
                doc.journal.end_edit_window();
            }
            return None;
        }
        if let Err(error) = self.prepare_doc_ops(kit_index, tag_key, &mut ops) {
            self.model.error(error);
            return None;
        }
        let mut applied = self.apply_to_document(kit_index, tag_key, label, ops, step)?;
        if let Some(committed) = applied.committed.take() {
            let settled = step == UndoStep::Own
                || !self.egui_ctx.input(|input| input.pointer.any_down())
                || window_hidden(&self.egui_ctx);
            self.commit_run(kit_index, vec![(tag_key.to_owned(), committed)], settled);
        }
        Some(applied)
    }

    /// Refuse `ops` where the game would not take them (a Halo CE HUD
    /// message list its scripts and globals count on), and give them what
    /// their block edits need to know. A tag that is not open passes.
    pub(in crate::app) fn prepare_doc_ops(
        &self,
        kit_index: usize,
        tag_key: &str,
        ops: &mut DeferredOps,
    ) -> Result<(), String> {
        if ops.is_empty() {
            return Ok(());
        }
        self.check_hud_ops(kit_index, tag_key, ops)?;
        // Deleting tasks or objectives repairs indices into their block as a
        // block delete does; a pasted objective clears indices past the end.
        let objectives_need_targets = ops.objective_ops.iter().any(|op| op.edit.needs_index_targets());
        let kit = &self.model.kits[kit_index];
        if (!ops.block_ops.is_empty() || objectives_need_targets) && let Some(doc) = kit.parsed_tags.get(tag_key) {
            let source = kit.source.as_ref();
            let root = source.and_then(|source| source.source.definitions_root());
            let game = source.and_then(|source| source.game);
            ops.index_targets = Some(crate::core::index_targets::load(root, game, doc.tag().is_halo5()));
        }
        Ok(())
    }

    /// Apply prepared `ops` to one open document of a kit that can be
    /// written, with the draft bookkeeping and the status line. What it
    /// changed is handed back uncommitted, for an action over several
    /// documents to commit them together. `None`: the tag is not open.
    pub(in crate::app) fn apply_to_document(
        &mut self,
        kit_index: usize,
        tag_key: &str,
        label: &str,
        ops: DeferredOps,
        step: UndoStep,
    ) -> Option<AppliedDeferredOps> {
        // Only retain operation data when an explicit string search needs its
        // captured rows rebased after this edit.
        let find_ops = self.search.find.selection_run.as_ref()
            .filter(|run| run.context.kit == self.model.kits[kit_index].id && run.context.tag_key == tag_key)
            .map(|_| DeferredOps { string_list_ops: ops.string_list_ops.clone(), block_ops: ops.block_ops.clone(), ..Default::default() });
        let kit = &mut self.model.kits[kit_index];
        let kit_id = kit.id;
        // The game this kit's tags are written for, from the kit's own source:
        // the same place the read-only check and the index targets above get it.
        // A typed reference's extension is resolved against it, so `foo.shader`
        // in an H3 kit means H3's `rmsh` and not whichever game's `_meta.json`
        // happened to be read first when the app started.
        let game = kit.source.as_ref().and_then(|source| source.game);
        let doc = kit.parsed_tags.get_mut(tag_key)?;
        let applied = apply_deferred_ops(doc, ops, label, game);
        if step == UndoStep::Own {
            doc.journal.end_edit_window();
        }
        // Per-edit outcomes: a draft whose value applied cleanly is marked
        // clean, while one the parser rejected keeps the text the user typed
        // instead of snapping back to the old value.
        self.views[kit_id].edit_buffers.accept_successful_edits(tag_key, &applied.outcomes);
        if let Some(status) = &applied.status {
            self.model.info(status.clone());
        }
        if let Some(ops) = find_ops { self.track_selected_string_find_edits(kit_id, tag_key, &ops); }
        Some(applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "file:test.render_model";
    const FIELD: &str = "node list checksum";

    fn app_with_open_tag() -> Baboon {
        let mut app = Baboon::for_test();
        let schema = locate_definitions_root().join("halo3_mcc/render_model.json");
        app.model.kits[0].parsed_tags.insert(
            KEY.to_owned(),
            TagDocument::clean(TagFile::new(schema).unwrap()),
        );
        app
    }

    fn set(value: &str) -> DeferredOps {
        DeferredOps {
            pending: vec![PendingFieldEdit {
                path: FIELD.to_owned(),
                input: value.to_owned(),
            }],
            ..DeferredOps::default()
        }
    }

    fn value(app: &Baboon) -> String {
        let doc = &app.model.kits[0].parsed_tags[KEY];
        doc.tag()
            .root()
            .field_path(FIELD)
            .and_then(|field| field.value())
            .map(|value| match value {
                blam_tags::TagFieldData::LongInteger(value) => value.to_string(),
                other => panic!("{FIELD} is a long integer, got {other:?}"),
            })
            .unwrap_or_default()
    }

    fn undo_steps(app: &mut Baboon) -> usize {
        let doc = app.model.kits[0].parsed_tags.get_mut(KEY).unwrap();
        let mut steps = 0;
        while doc.step(false, |_| Err(String::new())).is_some() {
            steps += 1;
        }
        steps
    }

    /// A popup's confirmed edit is its own undo step; a pane's per-frame
    /// edits join the one still open.
    #[test]
    fn own_edits_are_separate_steps_and_coalesced_edits_merge() {
        let mut app = app_with_open_tag();
        app.apply_doc_ops(0, KEY, "Edit color", set("7"), UndoStep::Own);
        app.apply_doc_ops(0, KEY, "Edit color", set("8"), UndoStep::Own);
        assert_eq!(value(&app), "8");
        assert_eq!(undo_steps(&mut app), 2, "two confirmed popups, two steps");

        let mut app = app_with_open_tag();
        app.apply_doc_ops(0, KEY, "Edit", set("7"), UndoStep::Coalesce);
        app.apply_doc_ops(0, KEY, "Edit", set("8"), UndoStep::Coalesce);
        assert_eq!(undo_steps(&mut app), 1, "one typing session, one step");
    }

    /// A read-only kit refuses the edit wherever it came from. The popups and
    /// the reference picker applied theirs regardless, because only the pane
    /// checked.
    #[test]
    fn a_read_only_kit_refuses_every_ui_edit() {
        let mut app = app_with_open_tag();
        let profile = CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: true,
            git_tracked: false,
            id: "protected".to_owned(),
            name: "Protected".to_owned(),
            game: GameId::Halo3,
            root: PathBuf::from("/nowhere"),
            icon: None,
            tags_folder: None,
            data_folder: None,
        };
        app.model.kits[0].profile = Some(EditingKitProfileIdentity {
            id: profile.id.clone(),
            name: profile.name.clone(),
        });
        app.model.prefs.custom_editing_kit_profiles = vec![profile];
        let before = value(&app);

        let applied = app.apply_doc_ops(0, KEY, "Edit color", set("7"), UndoStep::Own);

        assert!(applied.is_none());
        assert_eq!(value(&app), before, "the tag is unchanged");
        assert!(app.model.status.text().contains("read-only"), "status: {}", app.model.status);
        assert_eq!(undo_steps(&mut app), 0);
    }

    /// A draft whose value was applied is marked clean, whichever path
    /// applied it. Typed as `07`, which the field shows as `7`: only the
    /// accept step can tell that draft was applied rather than abandoned.
    #[test]
    fn an_applied_edit_marks_its_draft_clean() {
        let mut app = app_with_open_tag();
        let draft_key = format!("{KEY}|{FIELD}");
        let shown = value(&app);
        let draft = app.views[app.model.kits[0].id]
            .edit_buffers
            .draft_mut(&draft_key, &shown);
        draft.text = "07".to_owned();
        draft.changed = true;

        app.apply_doc_ops(0, KEY, "Update Entries from TSV", set("07"), UndoStep::Own);

        let shown = value(&app);
        assert_eq!(shown, "7");
        let draft = app.views[app.model.kits[0].id].edit_buffers.take(&draft_key, &shown);
        assert!(!draft.changed, "the applied draft still reads as unsaved");
        assert_eq!(draft.text, "7");
    }

    /// A popup's OK is refused once the tag's blocks have changed shape since
    /// it opened: its path's element indices may name another element now.
    /// A value edit in between doesn't count.
    #[test]
    fn a_popup_is_refused_after_the_blocks_change_under_it() {
        let mut app = app_with_open_tag();
        let ctx = egui::Context::default();
        let kit = app.model.kits[0].id;
        let stamp = |app: &Baboon| app.model.kits[0].parsed_tags[KEY].layout_stamp();
        let confirm = |app: &mut Baboon, opened_at, input: &str| {
            app.commands.send(EditorCommand::ApplyPopupOps {
                opened_from: Some(kit),
                opened_at: Some(opened_at),
                tag_key: KEY.to_owned(),
                label: "Edit color",
                ops: set(input),
            });
            app.apply_commands(&ctx);
        };

        let opened = stamp(&app);
        app.apply_doc_ops(0, KEY, "Edit", set("3"), UndoStep::Own);
        confirm(&mut app, opened, "5");
        assert_eq!(value(&app), "5", "a value edit leaves the popup's target where it was");

        let opened = stamp(&app);
        let add = DeferredOps {
            block_ops: vec![BlockOp {
                path: "regions".to_owned(),
                kind: BlockEdit::Add,
            }],
            ..DeferredOps::default()
        };
        app.apply_doc_ops(0, KEY, "Block edit", add, UndoStep::Own);
        confirm(&mut app, opened, "9");
        assert_eq!(value(&app), "5", "nothing written");
        assert!(app.model.status.text().contains("blocks changed"), "{}", app.model.status);
    }

    /// The same for a block delete waiting on its confirm: once the block has
    /// changed shape, the element it names may be another one.
    #[test]
    fn a_block_delete_is_refused_after_the_block_changes_under_it() {
        let mut app = app_with_open_tag();
        let ctx = egui::Context::default();
        let kit = app.model.kits[0].id;
        let add = || DeferredOps {
            block_ops: vec![BlockOp {
                path: "regions".to_owned(),
                kind: BlockEdit::Add,
            }],
            ..DeferredOps::default()
        };
        let regions = |app: &Baboon| {
            app.model.kits[0].parsed_tags[KEY].tag().root().field_path("regions").and_then(|field| field.as_block()).map_or(0, |block| block.len())
        };
        let ask = |app: &mut Baboon| {
            let opened_at = Some(app.model.kits[0].parsed_tags[KEY].layout_stamp());
            app.dialogs.open(BlockConfirm {
                kit: Some(kit),
                opened_at,
                tag_key: KEY.to_owned(),
                path: "regions".to_owned(),
                kind: BlockEdit::Delete(0),
                message: String::new(),
                confirm_label: "Delete".to_owned(),
            });
        };
        app.apply_doc_ops(0, KEY, "Block edit", add(), UndoStep::Own);
        app.apply_doc_ops(0, KEY, "Block edit", add(), UndoStep::Own);

        ask(&mut app);
        app.apply_doc_ops(0, KEY, "Block edit", add(), UndoStep::Own);
        app.commands.send(EditorCommand::ApplyBlockConfirm);
        app.apply_commands(&ctx);
        assert_eq!(regions(&app), 3, "nothing deleted");
        assert!(app.model.status.text().contains("nothing was deleted"), "{}", app.model.status);

        ask(&mut app);
        app.commands.send(EditorCommand::ApplyBlockConfirm);
        app.apply_commands(&ctx);
        assert_eq!(regions(&app), 2, "a confirm on the block as it stands deletes");
    }
}
