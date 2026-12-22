//! What the tag editor asks of the app between frames: Campaign Evolved sound
//! bindings, TSV paste, field docs, and confirming destructive block edits.

use super::*;
use std::fmt::Write as _;

use crate::app::kits::KitStamp;
use crate::app::shell::WorkerMessage;
use crate::core::source::ce_audio::{self, CeSoundBinding, CeSounds};

impl Baboon {
    /// The Wwise media the Campaign Evolved `sound` tag at `tag_key` binds to,
    /// as its page lists them. `None` until a worker has found them, and for
    /// every other game and kind of tag.
    ///
    /// The page asks every frame; one job runs per tag, since it walks package
    /// imports and parses several cooked packages. An unbound tag gets an empty
    /// binding, so stubs are not walked again.
    pub(in crate::app) fn ce_sound_binding_for_key(
        &mut self,
        kit_index: usize,
        tag_key: &str,
        ctx: &egui::Context,
    ) -> Option<Arc<CeSoundBinding>> {
        let kit = &self.model.kits[kit_index];
        let entry = kit.entry_for_key(tag_key)?;
        if !is_sound_group(entry.group_tag) {
            return None;
        }
        let walk = egui::Id::unique(("ce_sound_walk", kit.id, kit.generation, tag_key));
        if let Some(bound) = self.views[kit.id].caches.ce_sound_bindings.get(tag_key) {
            ctx.data_mut(|data| data.remove::<bool>(walk));
            return Some(bound.clone());
        }
        let TagEntryLocation::Container { rel_path, .. } = &entry.location else {
            return None;
        };
        let package = ce_audio::tag_package_for_rel_path(rel_path)?;
        let sounds = CeSounds::of(&kit.source.as_ref()?.source)?;

        // Keep the mark until dispatch has installed the answer, including
        // the interval between the worker sending it and the next frame.
        if ctx.data_mut(|data| std::mem::replace(data.get_temp_mut_or_default::<bool>(walk), true)) {
            return None;
        }

        let stamp = KitStamp { kit: kit.id, generation: kit.generation };
        let key = tag_key.to_owned();
        let failed_key = key.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let binding = ce_audio::resolve_sound_binding(&sounds, &package);
                WorkerMessage::CeSoundBound { stamp, key, binding }
            },
            move |panic| {
                eprintln!("campaign evolved: finding the audio of {failed_key} stopped: {panic}");
                WorkerMessage::CeSoundBound { stamp, key: failed_key, binding: Arc::default() }
            },
        );
        None
    }

    /// Apply pasted TSV (header row = field names, one data row per element) to
    /// the target block's EXISTING elements, cell-by-cell via `apply_field_edit`.
    /// Rows beyond the current element count are reported and ignored (no
    /// structural changes — fully covered by undo). Returns a status summary.
    pub(in crate::app) fn apply_tsv_paste(&mut self) {
        // The document is looked up in the active kit below, and two workspaces
        // of the same game share a key space, so a paste answered after a
        // switch could land in the wrong game's tag rather than simply missing.
        let Some(kit) = self.dialogs.get::<TsvPasteState>().map(|paste| paste.kit) else {
            return;
        };
        if !self.focus_navigation_kit(kit) {
            self.set_tsv_paste_status("The workspace this paste came from is closed.");
            return;
        }
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some(paste) = self.dialogs.get::<TsvPasteState>() else {
            return;
        };
        let tag_key = paste.tag_key.clone();
        let block_path = paste.block_path.clone();
        let text = paste.text.clone();
        let opened_at = paste.opened_at;

        // Pasted references are written `path.extension`, and which group an
        // extension names depends on the game, so each is spelled out with
        // this kit's group before it is parsed.
        let game = self.model.kits[self.model.active]
            .source
            .as_ref()
            .and_then(|source| source.game);
        let Some(doc) = self.model.kits[self.model.active].parsed_tags.get_mut(&tag_key) else {
            self.set_tsv_paste_status("Tag is no longer open.");
            return;
        };
        if opened_at.is_some_and(|stamp| stamp != doc.layout_stamp()) {
            self.set_tsv_paste_status("The tag changed shape since this was opened. Close it and choose Update Entries from TSV again.");
            return;
        }
        let Some(block) = doc
            .tag()
            .root()
            .field_path(&block_path)
            .and_then(|field| field.as_block())
        else {
            self.set_tsv_paste_status("Block no longer resolves in this tag.");
            return;
        };
        let element_count = block.len();
        let columns = block_leaf_columns(&block); // (clean, full) per leaf field

        let mut lines = text.lines();
        let Some(header_line) = lines.next() else {
            self.set_tsv_paste_status("Nothing to paste.");
            return;
        };
        // Map each pasted column index → the full field name to write.
        let header_to_full = map_tsv_header_to_fields(header_line, &columns);
        if header_to_full.iter().all(Option::is_none) {
            self.set_tsv_paste_status("No pasted column headers matched this block's fields.");
            return;
        }

        let mut edits = Vec::new();
        let mut data_rows = 0usize;
        let mut skipped_rows = 0usize;
        for (row_index, line) in tsv_data_rows(lines) {
            data_rows += 1;
            if row_index >= element_count {
                skipped_rows += 1;
                continue;
            }
            for (col_index, cell) in line.split('\t').enumerate() {
                if let Some(Some(full)) = header_to_full.get(col_index) {
                    let is_reference = block
                        .element(row_index)
                        .and_then(|element| element.field_path(full))
                        .is_some_and(|field| field.field_type() == TagFieldType::TagReference);
                    let input = if is_reference {
                        tag_reference_input_in_game(cell.trim(), game).into_owned()
                    } else {
                        cell.trim().to_owned()
                    };
                    edits.push(PendingFieldEdit {
                        path: format!("{block_path}[{row_index}]/{full}"),
                        input,
                    });
                }
            }
        }

        if edits.is_empty() {
            self.set_tsv_paste_status("No editable cells matched.");
            return;
        }
        let applied_rows = data_rows.saturating_sub(skipped_rows);
        let active = self.model.active;
        let ops = DeferredOps {
            pending: edits,
            ..DeferredOps::default()
        };
        let Some(applied) = self.apply_doc_ops(active, &tag_key, "Update Entries from TSV", ops, UndoStep::Own)
        else {
            return;
        };

        let summary =
            tsv_paste_summary(&applied.outcomes, applied_rows, skipped_rows, element_count);
        self.model.info(summary.clone());
        self.set_tsv_paste_status(&summary);
    }

    pub(in crate::app) fn set_tsv_paste_status(&mut self, message: &str) {
        if let Some(paste) = self.dialogs.get_mut::<TsvPasteState>() {
            paste.status = Some(message.to_owned());
        }
    }

    /// The documentation overlay (help/units + explanations) for `entry`'s
    /// group, parsed once from its definition JSON and cached. `None` when
    /// the definitions can't be located (e.g. non-loose sources). Resolved
    /// against `kit_index` rather than the active kit — in a split the two
    /// panes can be different games, whose definitions and group naming differ.
    pub(in crate::app) fn def_docs_for_entry(
        &mut self,
        kit_index: usize,
        entry: &TagEntry,
    ) -> Option<std::sync::Arc<DefDocs>> {
        self.def_docs_for_group(kit_index, entry.group_tag)
    }

    /// [`Self::def_docs_for_entry`] by the entry's group alone, for a caller
    /// that holds the entry by borrow from the kit.
    pub(in crate::app) fn def_docs_for_group(
        &mut self,
        kit_index: usize,
        group_tag: u32,
    ) -> Option<std::sync::Arc<DefDocs>> {
        let source = self.model.kits[kit_index].source.as_ref()?;
        let root = match &source.source {
            TagSource::LooseFolder {
                definitions_root, ..
            } => definitions_root.clone(),
            _ => return None,
        };
        let game = source.game?;
        let group = self.model.kits[kit_index]
            .names
            .name_for(group_tag)
            .or_else(|| group_tag_to_extension(group_tag))?
            .to_owned();
        // Cache key is the group's own JSON path; the docs themselves merge the
        // whole `parent_tag` inheritance chain (object-family fields live in
        // parent files).
        let path = root.join(game.as_str()).join(format!("{group}.json"));
        if let Some(docs) = self.help.def_docs_cache.get(&path) {
            return Some(docs.clone());
        }
        let docs = std::sync::Arc::new(build_def_docs(&root, game, &group));
        self.help.def_docs_cache.insert(path, docs.clone());
        Some(docs)
    }

    /// Apply the confirmed block delete or delete-all. The op is applied to
    /// the active kit's document, and two workspaces of the same game share a
    /// key space, so it returns to the kit the confirmation was raised in
    /// first: answered after a switch, it could otherwise delete from the
    /// wrong game's tag.
    pub(in crate::app) fn apply_block_confirm(&mut self) {
        let confirm_kit = self
            .dialogs
            .get::<BlockConfirm>()
            .and_then(|confirm| confirm.kit);
        let routed = confirm_kit.is_some_and(|kit| self.focus_navigation_kit(kit));
        if routed && self.refuse_read_only_edit(self.model.active) {
            self.dialogs.close::<BlockConfirm>();
            return;
        }
        // The element index it holds names another element once the block
        // has changed shape since the confirm was raised.
        let moved = self.dialogs.get::<BlockConfirm>().is_some_and(|confirm| {
            confirm.opened_at.is_some_and(|stamp| {
                self.model.kits[self.model.active]
                    .parsed_tags
                    .get(&confirm.tag_key)
                    .is_some_and(|doc| doc.layout_stamp() != stamp)
            })
        });
        if routed && moved {
            self.dialogs.close::<BlockConfirm>();
            self.model.warning("The block changed after the delete was asked for, so nothing was deleted. Ask again.");
            return;
        }
        if !routed && self.dialogs.close::<BlockConfirm>().is_some() {
            // Its workspace has closed: the tag it would delete from is gone.
            self.model.warning(super::block_table_window::WORKSPACE_CLOSED);
            return;
        }
        if let Some(confirm) = self.dialogs.close::<BlockConfirm>()
            && routed
        {
            let deletes_model_variant = confirm.path == "variants"
                && matches!(confirm.kind, BlockEdit::Delete(_))
                && self.model.kits[self.model.active]
                    .parsed_tags
                    .get(&confirm.tag_key)
                    .is_some_and(|doc| doc.tag().header.group_tag.to_be_bytes() == *b"hlmt");
            let ops = DeferredOps {
                block_ops: vec![BlockOp {
                    path: confirm.path,
                    kind: confirm.kind,
                }],
                ..DeferredOps::default()
            };
            let active = self.model.active;
            let applied =
                self.apply_doc_ops(active, &confirm.tag_key, "Block edit", ops, UndoStep::Own);
            let variant_deleted = deletes_model_variant
                && applied.is_some_and(|applied| applied.status.is_some());
            if variant_deleted
                && let Some(preview) = self.views[self.model.kits[self.model.active].id]
                    .caches.model_previews
                    .get_mut(&confirm.tag_key)
            {
                // The edit loads the object again. A deleted variant's picks
                // are not the user's: start at the default.
                preview.object.selected_variant = None;
                preview.object.next_picks = Default::default();
            }
        }
    }
}

/// The block delete/delete-all confirmation, while one is pending.
impl Dialog for BlockConfirm {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let confirm = &*self;
        let ctx = cx.egui;
        let message = confirm.message.clone();
        let confirm_label = confirm.confirm_label.clone();
        let mut do_apply = false;
        let mut do_cancel = false;
        WindowHeader::new("Confirm").show(ctx, |window| window
            .id(egui::Id::unique("editor_confirm_window"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(window_width(ctx, 420.0)),
            |ui| {
                ui.label(RichText::new(message).color(text_dark()));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    // Delete, Delete All and Replace all discard entries.
                    let icon = if confirm_label == "Replace" { ButtonIcon::Replace } else { ButtonIcon::Garbage };
                    if accent_icon_text_button(ui, ButtonAccent::Destructive, icon, &confirm_label, true)
                        .clicked()
                    {
                        do_apply = true;
                    }
                    if ui
                        .add(egui::Button::new("Cancel").min_size(Vec2::new(80.0, 24.0)))
                        .clicked()
                    {
                        do_cancel = true;
                    }
                });
            });
        // Left open for the apply, which takes it back from the host.
        if do_apply {
            cx.send(EditorCommand::ApplyBlockConfirm);
        }
        !do_cancel
    }
}

/// What a TSV paste did, counted from the per-cell outcomes. It used to count
/// the cells it tried, so a paste whose cells all failed to parse still said
/// every one of them was pasted.
pub(in crate::app) fn tsv_paste_summary(
    outcomes: &[FieldEditOutcome],
    applied_rows: usize,
    skipped_rows: usize,
    element_count: usize,
) -> String {
    let failed: Vec<&FieldEditOutcome> = outcomes
        .iter()
        .filter(|outcome| outcome.result.is_err())
        .collect();
    let pasted = outcomes.len() - failed.len();
    let mut summary = if failed.is_empty() {
        format!("Updated {pasted} cell(s) across {applied_rows} row(s)")
    } else {
        format!(
            "Updated {pasted} of {} cell(s) across {applied_rows} row(s)",
            outcomes.len()
        )
    };
    if let Some(first) = failed.first() {
        let error = first
            .result
            .as_ref()
            .err()
            .map(String::as_str)
            .unwrap_or("");
        let _ = write!(summary, " — {} failed; first: {} = \"{}\": {error}",
            failed.len(),
            first.path,
            first.input);
    }
    if skipped_rows > 0 {
        let _ = write!(summary, " — {skipped_rows} extra row(s) ignored (block has {element_count} elements; add more first)");
    }
    summary
}

/// The data rows of a TSV paste (the lines after its header) with the
/// element each one writes. A blank line writes nothing but still takes its
/// element's place: Copy Block as TSV writes an element whose only cell is
/// empty as a blank line, and the rows after it must land where they came
/// from. So a blank line in a paste leaves its element as it is.
fn tsv_data_rows<'a>(lines: impl Iterator<Item = &'a str>) -> impl Iterator<Item = (usize, &'a str)> {
    lines.enumerate().filter(|(_, line)| !line.trim().is_empty())
}

/// Map a pasted TSV header to field paths: `columns` pairs each field's
/// clean name with its full path, and a header no field matches maps to `None`.
///
/// Each field takes one column. Two fields of one name export two identical
/// headers, so the nth such header maps to the nth such field; matching each
/// to the first wrote the second column over the first field and never wrote
/// the second.
pub(in crate::app) fn map_tsv_header_to_fields(
    header_line: &str,
    columns: &[(String, String)],
) -> Vec<Option<String>> {
    let mut taken = vec![false; columns.len()];
    header_line
        .split('\t')
        .map(|raw| {
            let clean = raw.trim();
            let index = columns
                .iter()
                .enumerate()
                .position(|(index, (col_clean, _))| !taken[index] && col_clean.eq_ignore_ascii_case(clean))?;
            taken[index] = true;
            Some(columns[index].1.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A delete confirmed after its workspace closed deletes nothing and
    /// says why, rather than closing without a word.
    #[test]
    fn a_block_confirm_from_a_closed_workspace_says_so() {
        let mut app = crate::app::loose_fixture::app();
        app.dialogs.open(BlockConfirm {
            kit: Some(crate::app::kits::kit::KitId(u64::MAX)),
            opened_at: None,
            tag_key: "gone".to_owned(),
            path: "regions".to_owned(),
            kind: BlockEdit::Delete(0),
            message: String::new(),
            confirm_label: "Delete".to_owned(),
        });
        app.apply_block_confirm();
        assert!(app.dialogs.get::<BlockConfirm>().is_none());
        assert_eq!(app.model.status, super::super::block_table_window::WORKSPACE_CLOSED);
    }

    #[test]
    fn a_blank_tsv_line_leaves_its_element_and_keeps_later_rows_in_place() {
        let rows: Vec<_> = tsv_data_rows("a\n\nc\n".lines()).collect();
        assert_eq!(rows, vec![(0, "a"), (2, "c")]);
    }

    #[test]
    fn header_maps_case_insensitively_reordered_and_ignores_unknown() {
        let columns = vec![
            ("material name".to_owned(), "material name^".to_owned()),
            ("sweetener mode".to_owned(), "sweetener mode".to_owned()),
        ];
        // Reordered, mixed case, plus an unknown column.
        let mapped = map_tsv_header_to_fields("Sweetener Mode\tbogus\tmaterial name", &columns);
        assert_eq!(
            mapped,
            vec![
                Some("sweetener mode".to_owned()),
                None,
                Some("material name^".to_owned()),
            ]
        );
    }

    /// Two fields of one name export two identical headers: each maps to its
    /// own field, in order, rather than both to the first.
    #[test]
    fn repeated_headers_map_to_repeated_fields_in_order() {
        let columns = vec![
            ("scale".to_owned(), "scale#2".to_owned()),
            ("scale".to_owned(), "scale#5".to_owned()),
        ];
        let mapped = map_tsv_header_to_fields("scale\tscale\tscale", &columns);
        assert_eq!(mapped, vec![Some("scale#2".to_owned()), Some("scale#5".to_owned()), None]);
    }

    fn outcome(path: &str, input: &str, result: Result<(), String>) -> FieldEditOutcome {
        FieldEditOutcome {
            path: path.to_owned(),
            input: input.to_owned(),
            result,
        }
    }

    /// The summary counts cells that applied, and names what failed. It used
    /// to count every cell it tried.
    #[test]
    fn a_tsv_paste_reports_the_cells_that_failed() {
        let outcomes = [
            outcome("regions[0]/name", "hull", Ok(())),
            outcome(
                "regions[1]/lod",
                "high",
                Err("expected i16 value".to_owned()),
            ),
        ];
        let summary = tsv_paste_summary(&outcomes, 2, 0, 2);
        assert_eq!(
            summary,
            "Updated 1 of 2 cell(s) across 2 row(s) — 1 failed; first: regions[1]/lod = \"high\": expected i16 value"
        );
        let clean = tsv_paste_summary(&outcomes[..1], 1, 3, 1);
        assert_eq!(
            clean,
            "Updated 1 cell(s) across 1 row(s) — 3 extra row(s) ignored (block has 1 elements; add more first)"
        );
    }
}
