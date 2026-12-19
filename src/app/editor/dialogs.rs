//! The editor's windows over a tag: the tag reference picker, and the color
//! and function popups a field opens. Each is a dialog that remembers the kit
//! it was opened from; what they change in a document is an [`EditorCommand`].

use super::*;

/// The movable tag reference picker over a reference field, and the kit it
/// was opened from: its catalog comes from that kit, the same kit the pick is
/// applied to, or it would offer another game's tags.
pub(in crate::app) struct TagReferencePickerWindow {
    pub(in crate::app) state: TagReferencePickerState,
    pub(in crate::app) kit: KitId,
    /// Opened over a Material Editor's shader reference: the pick switches
    /// the shader of every render model slot naming it, as typing one does.
    pub(in crate::app) shader_switch: Option<ShaderSwitchTarget>,
    /// The tag's layout stamp when the picker opened. The field path has
    /// element indices in it, and the window is not modal: once the tag's
    /// blocks change shape the path can name another element, so the pick is
    /// refused rather than written there.
    pub(in crate::app) opened_at: Option<crate::core::document::LayoutStamp>,
}

/// The render model slots a Material Editor's shader reference writes.
#[derive(Clone)]
pub(in crate::app) struct ShaderSwitchTarget {
    pub(in crate::app) preview: String,
    pub(in crate::app) render_model: String,
    pub(in crate::app) paths: Vec<String>,
    pub(in crate::app) slot: u16,
    /// The render model's layout stamp when the paths were taken: the picker
    /// stays open while its `materials` (or regions) can be reordered, and
    /// the paths then name other elements.
    pub(in crate::app) opened_at: crate::core::document::LayoutStamp,
}

impl Dialog for TagReferencePickerWindow {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let expert_mode = cx.model.prefs.expert_mode;
        let Some(picker_kit) = cx.model.resolve_kit(self.kit) else {
            return false;
        };
        let Some(catalog) = cx.model.kits[picker_kit]
            .source
            .as_ref()
            .and_then(|source| tag_reference_catalog_for_source(source, expert_mode))
        else {
            return false;
        };

        let mut open = true;
        let mut picked = None;
        let picker = &mut self.state;
        WindowHeader::new("Select Tag Reference").icon(ButtonIcon::Tag).close(&mut open).show(ctx, |window| window
            .constrain_to(window_work_area(ctx))
            .id(egui::Id::unique(
                "campaign_evolved_tag_reference_picker_window",
            ))
            .movable(true)
            .resizable(true)
            .collapsible(false)
            .default_size(window_size(ctx, Vec2::new(620.0, 420.0), true))
            .min_size(window_size(ctx, Vec2::new(420.0, 220.0), true)),
            |ui| {
                picked = draw_tag_reference_catalog_picker_contents(
                    ui,
                    egui::Id::unique("campaign_evolved_tag_reference_picker_contents"),
                    catalog,
                    picker,
                );
            });

        if let Some(input) = picked {
            if let Some(target) = self.shader_switch.clone() {
                cx.send(EditorCommand::MaterialEditor(MaterialEditorCommand::SwitchShader {
                    kit: self.kit,
                    preview: target.preview,
                    render_model: target.render_model,
                    paths: target.paths,
                    input,
                    slot: target.slot,
                    opened_at: target.opened_at,
                }));
                return false;
            }
            cx.send(EditorCommand::PickTagReference {
                kit: self.kit,
                tag_key: self.state.tag_key.clone(),
                field_path: self.state.field_path.clone(),
                opened_at: self.opened_at,
                input,
            });
            return false;
        }
        open
    }
}

/// A picker opened in a Model Preview's Material Editor: what it is
/// picking shows in that preview as it changes, before OK writes it.
#[derive(Clone)]
pub(in crate::app) struct LivePreviewTarget {
    /// The previewed tag whose editor opened it.
    pub(in crate::app) preview: String,
    /// This picker's own, so the preview can tell its draft from another's.
    pub(in crate::app) draft_id: u64,
}

impl LivePreviewTarget {
    pub(in crate::app) fn new(preview: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            preview: preview.to_owned(),
            draft_id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

/// What a live picker last sent of its draft, so it sends again only when
/// that changes.
#[derive(Clone, Copy, PartialEq)]
enum SentDraft {
    Nothing,
    Draft(u64),
}

impl SentDraft {
    /// The draft `value`, by its hash, to tell one draft from the next.
    fn of(value: &impl std::hash::Hash) -> Self {
        use std::hash::Hasher;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        value.hash(&mut hasher);
        Self::Draft(hasher.finish())
    }

    /// Whether this differs from what the live draft `id` last sent; when it
    /// does, it is recorded as sent.
    fn changed_for(self, cx: &Ctx, id: egui::Id) -> bool {
        let last = cx.egui.data(|data| data.get_temp::<SentDraft>(id)).unwrap_or(SentDraft::Nothing);
        if self == last {
            return false;
        }
        cx.egui.data_mut(|data| data.insert_temp(id, self));
        true
    }
}

/// The color picker popup over a field, and the kit it was opened from: its
/// edit is addressed by tag key, which is only unique within a kit. The
/// palette it keeps (custom swatches and the folder palettes load from) is a
/// preference: the popup edits copies, and a change goes to the live
/// preferences as a command.
pub(in crate::app) struct ColorPopupWindow {
    pub(in crate::app) popup: Option<MaterialColorPopup>,
    pub(in crate::app) kit: KitId,
    /// The tag's [`TagDocument::layout_stamp`] when the popup opened, if it
    /// writes to one: OK is refused once it moves, since the path the popup
    /// holds may point at another element by then.
    pub(in crate::app) opened_at: Option<crate::core::document::LayoutStamp>,
    /// Set when the Material Editor opened it: the preview shows its draft.
    pub(in crate::app) live: Option<LivePreviewTarget>,
}

impl ColorPopupWindow {
    /// Send the live preview what OK would write now, when it differs from
    /// what was last sent; nothing once it closes.
    fn send_draft(&self, cx: &Ctx) {
        let Some(live) = &self.live else { return };
        let id = egui::Id::unique(("live_color_draft", live.draft_id));
        let draft = self
            .popup
            .as_ref()
            .filter(|popup| popup.picked_another())
            .and_then(|popup| Some((popup.draft_result()?, popup.channels())));
        // By bits: a float has no Hash, and any change is a new draft.
        let now = draft
            .as_ref()
            .map_or(SentDraft::Nothing, |(_, channels)| SentDraft::of(&channels.map(f32::to_bits)));
        if !now.changed_for(cx, id) {
            return;
        }
        match draft {
            // A function editor's own colour: its draft, not the tag's.
            Some((ColorPopupResult::FunctionDraftColor { target, argb }, _)) => {
                cx.send(EditorCommand::FunctionDraftColorPreview { target, argb: Some(argb), draft_id: live.draft_id });
            }
            Some((result, _)) => {
                let Some((tag_key, _, ops)) = color_result_ops(result) else { return };
                cx.send(EditorCommand::DraftPreview {
                    kit: self.kit,
                    preview: live.preview.clone(),
                    draft_id: live.draft_id,
                    tag_key,
                    opened_at: self.opened_at,
                    ops: Some(ops),
                });
            }
            // Closed, or showing nothing: whichever it was showing goes. Only
            // one colour picker is open at a time, so a function editor's
            // tentative colour can only have been this one's.
            None => {
                cx.send(EditorCommand::FunctionDraftColorPreview {
                    target: FunctionDraftColorTarget::Logical(0),
                    argb: None,
                    draft_id: live.draft_id,
                });
                cx.send(EditorCommand::DraftPreview {
                    kit: self.kit,
                    preview: live.preview.clone(),
                    draft_id: live.draft_id,
                    tag_key: String::new(),
                    opened_at: self.opened_at,
                    ops: None,
                });
            }
        }
    }
}

/// The tag, undo label and edits a colour picker's result writes, when it
/// writes the tag: what OK applies, and what the live preview draws.
fn color_result_ops(result: ColorPopupResult) -> Option<(String, &'static str, DeferredOps)> {
    Some(match result {
        ColorPopupResult::FieldEdit { tag_key, edit } => {
            (tag_key, "Edit color", DeferredOps { pending: vec![edit], ..DeferredOps::default() })
        }
        ColorPopupResult::ShaderOp { tag_key, op } => {
            (tag_key, "Shader edit", DeferredOps { shader_ops: vec![op], ..DeferredOps::default() })
        }
        ColorPopupResult::ShaderParamOp { tag_key, op } => {
            (tag_key, "Shader parameter", DeferredOps { shader_param_ops: vec![op], ..DeferredOps::default() })
        }
        ColorPopupResult::H2ShaderParamOp { tag_key, op } => {
            (tag_key, "Shader parameter", DeferredOps { h2_shader_param_ops: vec![op], ..DeferredOps::default() })
        }
        ColorPopupResult::StringListOp { tag_key, op } => {
            (tag_key, "Edit color", DeferredOps { string_list_ops: vec![op], ..DeferredOps::default() })
        }
        ColorPopupResult::FunctionDraftColor { .. } => return None,
    })
}

impl Dialog for ColorPopupWindow {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        // The palette is read in place; only a change is copied out.
        let (result, palette) = draw_color_popup(
            cx.egui,
            &mut self.popup,
            &cx.model.prefs.custom_color_swatches,
            &cx.model.prefs.palette_last_dir,
        );
        if let Some(PaletteChange { swatches, last_dir }) = palette {
            cx.edit_prefs(move |prefs| {
                if let Some(swatches) = swatches {
                    prefs.custom_color_swatches = swatches;
                }
                if let Some(last_dir) = last_dir {
                    prefs.palette_last_dir = last_dir;
                }
            });
        }
        if let Some(result) = result {
            if let ColorPopupResult::FunctionDraftColor { target, argb } = result {
                cx.send(EditorCommand::FunctionDraftColor { target, argb });
                self.send_draft(cx);
                return self.popup.is_some();
            }
            let Some((tag_key, label, ops)) = color_result_ops(result) else {
                return self.popup.is_some();
            };
            cx.send(EditorCommand::ApplyPopupOps {
                opened_from: Some(self.kit),
                opened_at: self.opened_at,
                tag_key,
                label,
                ops,
            });
        }
        self.send_draft(cx);
        self.popup.is_some()
    }
}

/// The function editor popup over a field, and the kit it was opened from.
pub(in crate::app) struct FunctionPopupWindow {
    pub(in crate::app) popup: Option<FunctionPopup>,
    pub(in crate::app) kit: KitId,
    /// As [`ColorPopupWindow::opened_at`].
    pub(in crate::app) opened_at: Option<crate::core::document::LayoutStamp>,
    /// As [`ColorPopupWindow::live`].
    pub(in crate::app) live: Option<LivePreviewTarget>,
}

impl FunctionPopupWindow {
    /// As [`ColorPopupWindow::send_draft`], with its colour picker's colour
    /// not yet picked.
    fn send_draft(&self, cx: &Ctx) {
        let Some(live) = &self.live else { return };
        let id = egui::Id::unique(("live_function_draft", live.draft_id));
        // The batch is rebuilt (the view cloned and its function encoded)
        // only when the popup says it may have changed, or it closed.
        let revision = self.popup.as_ref().map(FunctionPopup::revision);
        let revision_id = id.with("revision");
        if cx.egui.data(|data| data.get_temp::<Option<u64>>(revision_id)) == Some(revision) {
            return;
        }
        cx.egui.data_mut(|data| data.insert_temp(revision_id, revision));
        let batch = self.popup.as_ref().and_then(|popup| popup.batch(true));
        // Hashed in place: no Debug text of the function bytes each frame.
        let now = batch.as_ref().map_or(SentDraft::Nothing, |batch| {
            SentDraft::of(&(
                batch.edits.iter().map(|edit| (&edit.path, &edit.input)).collect::<Vec<_>>(),
                batch.data_ops.iter().map(|op| (&op.block_path, &op.data)).collect::<Vec<_>>(),
            ))
        });
        if !now.changed_for(cx, id) {
            return;
        }
        cx.send(EditorCommand::DraftPreview {
            kit: self.kit,
            preview: live.preview.clone(),
            draft_id: live.draft_id,
            tag_key: batch.as_ref().map(|batch| batch.tag_key.clone()).unwrap_or_default(),
            opened_at: self.opened_at,
            ops: batch.map(|batch| DeferredOps {
                pending: batch.edits,
                function_data_ops: batch.data_ops,
                ..DeferredOps::default()
            }),
        });
    }
}

impl Dialog for FunctionPopupWindow {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        // The function editor opens a color picker for a draft color; the
        // picker is a dialog of its own, and its choice comes back as
        // `EditorCommand::FunctionDraftColor`.
        let mut color = None;
        if let Some(batch) = draw_function_popup(cx.egui, &mut self.popup, &mut color) {
            let ops = DeferredOps {
                pending: batch.edits,
                function_data_ops: batch.data_ops,
                ..DeferredOps::default()
            };
            cx.send(EditorCommand::ApplyPopupOps {
                opened_from: Some(self.kit),
                opened_at: self.opened_at,
                tag_key: batch.tag_key,
                label: "Edit function",
                ops,
            });
        }
        if let Some(popup) = color {
            // Its color goes to this editor's draft, not to the tag; shown
            // live as this editor's is.
            cx.open_dialog(ColorPopupWindow {
                popup: Some(popup),
                kit: self.kit,
                opened_at: None,
                live: self.live.as_ref().map(|live| LivePreviewTarget::new(&live.preview)),
            });
        }
        self.send_draft(cx);
        if self.popup.is_none() {
            // The colour picker this editor opened has nowhere to send its
            // colour now: left open, its pick went to whichever function
            // editor was open next, another field's or another tag's.
            cx.send(EditorCommand::CloseFunctionDraftColorPicker);
        }
        self.popup.is_some()
    }
}

/// What the editor's windows can be asked to do.
pub(in crate::app) enum EditorCommand {
    /// Paste the TSV paste window's rows into its block.
    ApplyTsvPaste,
    /// Apply the confirmed block delete or delete-all.
    ApplyBlockConfirm,
    /// Commit the block table's staged changes to its tag.
    SaveBlockTable,
    /// Put the entries the Block Entry Table copied (or cut) on the block
    /// clipboard.
    SetBlockClipboard { clip: Box<BlockClipboard>, cut: bool },
    /// Apply a popup's edits to the tag at `tag_key` in the kit it was opened
    /// from, or the active kit when it recorded none.
    ApplyPopupOps {
        opened_from: Option<KitId>,
        /// The tag's layout stamp when the popup opened.
        opened_at: Option<crate::core::document::LayoutStamp>,
        tag_key: String,
        label: &'static str,
        ops: DeferredOps,
    },
    ApplyScenarioOps {
        kit: KitId,
        opened_at: crate::core::document::LayoutStamp,
        tag_key: String,
        label: &'static str,
        ops: DeferredOps,
        deleted: Vec<blam_sim::scenario::scenario_subjects::SubjectRef>,
    },
    /// Hold the tags `tags` (`(group name, tag path)`) open for the tab at
    /// `holder`, reading each not yet open: the scenario tab writes into the
    /// resource tags holding its placements.
    HoldDocuments { kit: KitId, holder: String, tags: Vec<(String, String)> },
    /// The color picker a function popup opened chose `argb` for `target`:
    /// set it in that popup's draft.
    FunctionDraftColor {
        target: FunctionDraftColorTarget,
        argb: u32,
    },
    /// Close a colour picker opened for a function editor's draft, as that
    /// editor closes or another replaces it.
    CloseFunctionDraftColorPicker,
    /// The color picker a live function popup opened shows `argb` for
    /// `target`, not yet picked (`None`: shows nothing now).
    FunctionDraftColorPreview {
        target: FunctionDraftColorTarget,
        argb: Option<u32>,
        /// The live picker's own id ([`LivePreviewTarget::draft_id`]).
        draft_id: u64,
    },
    /// What a picker the Material Editor opened would write now, for its
    /// preview to draw (`None`: nothing, as it closed or matches the tag).
    DraftPreview {
        kit: KitId,
        preview: String,
        draft_id: u64,
        tag_key: String,
        opened_at: Option<crate::core::document::LayoutStamp>,
        ops: Option<DeferredOps>,
    },
    /// Apply what a tag pane collected while it drew.
    PaneDrawn(Box<PaneDrawn>),
    /// What a Model Preview's Material Editor asked for.
    MaterialEditor(MaterialEditorCommand),
    HudDetails(crate::app::editor::HudDetailsCommand),
    HeldCard(HeldCardCommand),
    StringRows(Box<super::string_row_clipboard::RowCommand>),
    /// The pane showing `key` in `kit` took focus: it is the tag the file
    /// actions act on.
    FocusTab { kit: KitId, key: String },
    /// Bring a tag's tab to the front, in its kit, from anywhere: the mini
    /// player's way back to the sound it plays.
    RevealTab { kit: KitId, key: String },
    /// Bring `kit`'s open tabs in line with the panes its tile tree holds,
    /// which a drag, a split or a close can have changed.
    SyncOpenTabs { kit: KitId },
    /// Run tool bitmaps for the bitmap at `key` in `kit`, then reload it.
    ReimportBitmap { kit: KitId, key: String },
    /// Proceed with the folder-wide Halo 2 bitmap reimport held by its dialog.
    ConfirmBitmapReimport,
    /// Read the bitmap at `key` in `kit` from disk again: Refresh Bitmap.
    RefreshBitmap { kit: KitId, key: String },
    /// Set the reference field at `field_path` of the tag at `tag_key` in
    /// `kit` to the picked `input`.
    PickTagReference {
        kit: KitId,
        tag_key: String,
        field_path: String,
        /// The tag's layout stamp when the picker opened, if known.
        opened_at: Option<crate::core::document::LayoutStamp>,
        input: String,
    },
}

impl Baboon {
    /// Apply `command`, returning whether it may have changed what the next
    /// frame draws. Only the two sent every frame a tag is open can say no.
    pub(in crate::app) fn apply_editor_command(&mut self, command: EditorCommand, ctx: &egui::Context) -> bool {
        match command {
            EditorCommand::StringRows(command) => self.apply_string_row_command(*command, ctx),
            EditorCommand::PaneDrawn(drawn) => return self.apply_pane_drawn(*drawn, ctx),
            EditorCommand::MaterialEditor(command) => self.apply_material_editor_command(command, ctx),
            EditorCommand::HudDetails(command) => self.apply_hud_details_command(command, ctx),
            EditorCommand::HeldCard(command) => self.apply_held_card_command(command, ctx),
            EditorCommand::SyncOpenTabs { kit } => {
                return self
                    .model
                    .kit_index(kit)
                    .is_some_and(|index| self.kit_and_view(index).sync_open_tabs());
            }
            EditorCommand::FocusTab { kit, key } => {
                if let Some(index) = self.model.kit_index(kit) {
                    // A folder pane is not a tag: focusing one leaves no tag for
                    // Save, Undo or Ctrl+W to act on, rather than a hidden one.
                    self.kit_and_view(index).focus_pane(key);
                }
            }
            EditorCommand::RevealTab { kit, key } => {
                if let Some(index) = self.model.kit_index(kit) {
                    self.focus_kit(index);
                    let mut kit_view = self.kit_and_view(index);
                    kit_view.open_tag_pane(&key);
                    kit_view.focus_pane(key);
                }
            }
            EditorCommand::ReimportBitmap { kit, key } => {
                if let Some(index) = self.model.kit_index(kit) {
                    self.focus_kit(index);
                    self.begin_reimport_bitmap(key, &ctx.clone());
                }
            }
            EditorCommand::ConfirmBitmapReimport => self.confirm_reimport_bitmap(ctx),
            EditorCommand::RefreshBitmap { kit, key } => {
                if let Some(index) = self.model.kit_index(kit) {
                    // Unsaved edits would be dropped, so the button is greyed
                    // out for them; a reload landing on one is ignored too.
                    if self.model.kits[index].parsed_tags.get(&key).is_some_and(|doc| doc.dirty.is_set()) {
                        self.model.warning("Save or undo the bitmap's edits before refreshing it");
                    } else {
                        self.load_tag_in(index, key, &ctx.clone(), true);
                        // Said now: the read landing leaves the status alone,
                        // and one that fails says so instead.
                        self.model.info("Bitmap refreshed from disk");
                    }
                }
            }
            EditorCommand::ApplyTsvPaste => self.apply_tsv_paste(),
            EditorCommand::ApplyBlockConfirm => self.apply_block_confirm(),
            EditorCommand::SaveBlockTable => self.save_block_table(ctx),
            EditorCommand::SetBlockClipboard { clip, cut } => {
                self.model.info(if cut {
                    format!("Cut {} '{}' element(s). Paste in the table moves them.", clip.elements.len(), clip.label)
                } else {
                    format!("Copied {} '{}' element(s)", clip.elements.len(), clip.label)
                });
                self.editor.block_clipboard = Some(*clip);
            }
            EditorCommand::ApplyPopupOps {
                opened_from,
                opened_at,
                tag_key,
                label,
                ops,
            } => {
                let Some(kit) = self.popup_target_kit(opened_from) else {
                    return true;
                };
                let _ = self.apply_labelled_ops(kit, &tag_key, opened_at, label, ops, false);
            }
            EditorCommand::ApplyScenarioOps { kit, opened_at, tag_key, label, ops, deleted } => {
                let Some(kit) = self.popup_target_kit(Some(kit)) else { return true };
                let previous_step = self.model.kits[kit].parsed_tags.get(&tag_key).and_then(|doc| doc.journal.undo_order());
                let Some(before) = self.apply_labelled_ops(kit, &tag_key, Some(opened_at), label, ops, !deleted.is_empty()) else { return true };
                let doc = &self.model.kits[kit].parsed_tags[&tag_key];
                let after = doc.content_stamp();
                if !deleted.is_empty() && before != after {
                    let step = doc.journal.undo_order().filter(|step| Some(*step) != previous_step);
                    crate::app::model_preview::next::host::panel::commit_placement_deletion(ctx, &tag_key, step, before, after, deleted);
                }
            }
            EditorCommand::PickTagReference {
                kit,
                tag_key,
                field_path,
                opened_at,
                input,
            } => self.apply_picked_tag_reference(kit, &tag_key, &field_path, opened_at, input),
            EditorCommand::HoldDocuments { kit, holder, tags } => self.hold_documents_for(kit, &holder, &tags, ctx),
            EditorCommand::CloseFunctionDraftColorPicker => {
                let owned_by_function_editor = self
                    .dialogs
                    .get::<ColorPopupWindow>()
                    .and_then(|window| window.popup.as_ref())
                    .is_some_and(MaterialColorPopup::writes_function_draft);
                if owned_by_function_editor {
                    self.dialogs.close::<ColorPopupWindow>();
                }
            }
            EditorCommand::FunctionDraftColorPreview { target, argb, draft_id } => {
                if let Some(popup) = self
                    .dialogs
                    .get_mut::<FunctionPopupWindow>()
                    .and_then(|window| window.popup.as_mut())
                {
                    popup.set_tentative_color_from(draft_id, argb.map(|argb| (target, argb)));
                }
            }
            EditorCommand::DraftPreview { kit, preview, draft_id, tag_key, opened_at, ops } => {
                self.apply_draft_preview(kit, &preview, draft_id, tag_key, opened_at, ops);
            }
            EditorCommand::FunctionDraftColor { target, argb } => {
                if let Some(popup) = self
                    .dialogs
                    .get_mut::<FunctionPopupWindow>()
                    .and_then(|window| window.popup.as_mut())
                {
                    popup.apply_draft_color(target, argb);
                }
            }
        }
        true
    }

    fn apply_labelled_ops(
        &mut self, kit: usize, tag_key: &str, opened_at: Option<crate::core::document::LayoutStamp>,
        label: &str, ops: DeferredOps, separate_history_step: bool,
    ) -> Option<crate::core::document::ContentStamp> {
        let Some(doc) = self.model.kits[kit].parsed_tags.get(tag_key) else {
            self.model.warning(format!("{label}: the tag is no longer open; nothing was written."));
            return None;
        };
        // A shifted block could make a deferred path address a different row.
        if opened_at.is_some_and(|stamp| stamp != doc.layout_stamp()) {
            self.model.warning(format!(
                "{label}: the tag's blocks changed while the editor was open, so nothing was written. Open it again."
            ));
            return None;
        }
        let before = doc.content_stamp();
        if separate_history_step {
            // Undo must restore the exact pre-deletion revision, not an
            // earlier state from a typing session it would otherwise join.
            self.model.kits[kit].parsed_tags.get_mut(tag_key)?.journal.end_edit_window();
        }
        self.apply_doc_ops(kit, tag_key, label, ops, UndoStep::Own)
            .filter(|applied| applied.failure.is_none()).map(|_| before)
    }

    /// [`EditorCommand::HoldDocuments`]: each tag held for `holder` and read
    /// unless it is open or reading. One that cannot be found is said once.
    fn hold_documents_for(&mut self, kit: KitId, holder: &str, tags: &[(String, String)], ctx: &egui::Context) {
        let Some(index) = self.model.kit_index(kit) else { return };
        if !self.model.kits[index].document_is_wanted(holder) {
            return;
        }
        for (group, path) in tags {
            let Some(group_tag) = self.model.kits[index].names.group_tag_for(group) else {
                self.model.warning(format!("Cannot open {path}.{group}: the kit's definitions do not name the group"));
                continue;
            };
            let key = match self.reference_entry_key(index, group_tag, path) {
                Ok(key) => key,
                Err(error) => {
                    self.model.warning(error);
                    continue;
                }
            };
            let kit = &mut self.model.kits[index];
            let held = kit.held_documents.get(&key).is_some_and(|holders| holders.contains(holder));
            kit.hold_document(&key, holder);
            if !kit.parsed_tags.contains_key(&key) && !kit.loading_tags.contains(&key) && !held {
                self.load_tag_in(index, key, ctx, false);
            }
        }
    }

    fn apply_picked_tag_reference(
        &mut self,
        kit: KitId,
        tag_key: &str,
        field_path: &str,
        opened_at: Option<crate::core::document::LayoutStamp>,
        input: String,
    ) {
        let Some(kit) = self.model.kit_index(kit) else {
            self.model.warning("The tag being edited is no longer open");
            return;
        };
        let Some(doc) = self.model.kits[kit].parsed_tags.get(tag_key) else {
            self.model.warning("The tag being edited is no longer open");
            return;
        };
        // As for the color and function popups: an element added or removed
        // while the picker was open can shift the path onto another element.
        if opened_at.is_some_and(|stamp| stamp != doc.layout_stamp()) {
            self.model.warning("Change tag reference: the tag's blocks changed while the picker was open, so nothing was written. Open it again.");
            return;
        }
        let ops = DeferredOps {
            pending: vec![PendingFieldEdit {
                path: field_path.to_owned(),
                input: input.clone(),
            }],
            ..DeferredOps::default()
        };
        let applied = self.apply_doc_ops(kit, tag_key, "Change tag reference", ops, UndoStep::Own);
        if applied.is_some() {
            // `insert_clean` from upstream: the picked reference is now the
            // document's value, so the draft starts unmodified rather than
            // looking like an uncommitted edit.
            self.views[self.model.kits[kit].id]
                .edit_buffers
                .insert_clean(format!("{tag_key}|{field_path}"), input);
            self.invalidate_tag_caches_in(kit, tag_key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::{LooseKit, app};

    /// A colour picker a function editor opened closes with that editor, so
    /// its pick can never land in the next editor's draft. A picker that
    /// writes the tag itself stays.
    #[test]
    fn a_function_editors_colour_picker_closes_with_it() {
        let mut app = app();
        let kit_id = app.model.kits[0].id;
        let ctx = egui::Context::default();
        let picker = MaterialColorPopup::new("color", 1.0, 0.5, 0.0, 1.0)
            .with_function_draft_color(FunctionDraftColorTarget::Logical(0), 0xff);
        app.dialogs.open(ColorPopupWindow { popup: Some(picker), kit: kit_id, opened_at: None, live: None });
        app.apply_editor_command(EditorCommand::CloseFunctionDraftColorPicker, &ctx);
        assert!(app.dialogs.get::<ColorPopupWindow>().is_none());

        let field = MaterialColorPopup::new("tint", 1.0, 0.5, 0.0, 1.0).with_write("a tag", "tint");
        app.dialogs.open(ColorPopupWindow { popup: Some(field), kit: kit_id, opened_at: None, live: None });
        app.apply_editor_command(EditorCommand::CloseFunctionDraftColorPicker, &ctx);
        assert!(app.dialogs.get::<ColorPopupWindow>().is_some(), "a field's picker is not the editor's");
    }

    /// A pick made after the tag's blocks changed shape is refused: its path
    /// could now name another element.
    #[test]
    fn a_reference_pick_after_the_blocks_changed_is_refused() {
        let kit = LooseKit::new("picker-stale-layout", "halo3_mcc");
        kit.write_mcc("crate", "model", |_| {});
        let mut app = app();
        kit.install(&mut app);
        let key = kit.open(&mut app, "crate.model");
        let kit_id = app.model.kits[0].id;
        let opened = app.model.kits[0].parsed_tags[&key].layout_stamp();
        app.apply_picked_tag_reference(
            kit_id,
            &key,
            "render model",
            Some(crate::core::document::LayoutStamp { revision: opened.revision.wrapping_add(1), ..opened }),
            "objects\\crate.render_model".to_owned(),
        );
        assert!(app.model.status.text().contains("blocks changed"), "{}", app.model.status);
        assert!(!app.model.kits[0].parsed_tags[&key].dirty.is_set(), "nothing was written");
    }

    /// A colour picked on a string cell right after typing in it lands: the
    /// typed text goes to the tag in the frame the swatch is clicked, and the
    /// picker's OK, sent through the same command a real OK sends, is not
    /// refused for the layout move that text made.
    #[test]
    fn a_colour_picked_after_typing_in_a_string_cell_is_written() {
        use blam_tags::string_list::{StringListEdit, apply_string_list_edits, read_string_list};
        use crate::core::document::ops::StringListOp;
        use crate::core::game::GameId;
        let kit = LooseKit::new("picker-typed-string", "halo3_mcc");
        kit.write_mcc("ui\\menu", "multilingual_unicode_string_list", |tag| {
            let list = read_string_list(tag).unwrap();
            let mut entry = list.new_entry();
            entry.id = Some("go".to_owned());
            entry.texts[0] = Some("<color argb=#FF00FF00>go".to_owned());
            apply_string_list_edits(tag, Some(GameId::Halo3), &[StringListEdit::Insert { at: 0, entries: vec![entry] }]).unwrap();
        });
        let ctx = egui::Context::default();
        let set_text = |text: &str| DeferredOps {
            string_list_ops: vec![StringListOp { game: Some(GameId::Halo3), edit: StringListEdit::SetText { index: 0, language: 0, text: text.to_owned() } }],
            ..DeferredOps::default()
        };
        let pick = |app: &mut Baboon, key: &str, opened_at| {
            let kit_id = app.model.kits[0].id;
            app.apply_editor_command(EditorCommand::ApplyPopupOps {
                opened_from: Some(kit_id),
                opened_at: Some(opened_at),
                tag_key: key.to_owned(),
                label: "Edit color",
                ops: set_text("<color argb=#FFFF0000>go!"),
            }, &ctx);
        };
        let text_now = |app: &Baboon, key: &str| read_string_list(app.model.kits[0].parsed_tags[key].tag()).unwrap().entries[0].texts[0].clone();
        for adjusted in [false, true] {
            let mut app = app();
            kit.install(&mut app);
            let key = kit.open(&mut app, "ui\\menu.multilingual_unicode_string_list");
            // The pane's frame: the typed text is queued, the picker opens.
            let stamp = app.model.kits[0].parsed_tags[&key].layout_stamp();
            let typed = set_text("<color argb=#FF00FF00>go!");
            let opened_at = if adjusted { crate::app::editor::pane::colour_popup_layout_stamp(stamp, &typed, true) } else { stamp };
            app.apply_doc_ops(0, &key, "Edit", typed, UndoStep::Coalesce);
            pick(&mut app, &key, opened_at);
            if adjusted {
                assert_eq!(text_now(&app, &key).as_deref(), Some("<color argb=#FFFF0000>go!"), "{}", app.model.status);
            } else {
                // The stamp read before the frame's own text was applied is
                // what refused the pick.
                assert!(app.model.status.text().contains("blocks changed"), "{}", app.model.status);
            }
        }
    }
}
