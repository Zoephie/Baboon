//! The block draw: a block's header, its selected element, its size label and the actions its control returns.

use super::*;

/// The selected element's label for a block header, kept per document
/// revision: the label is a field walk or the game's label rules, and every
/// block header on screen needs one every frame although it changes only with
/// an edit or a new selection. A context without a revision builds it each
/// time.
pub(super) fn selected_element_label(
    ui: &Ui,
    edit: &FieldEditContext<'_>,
    path: &str,
    count: usize,
    selected: usize,
    build: impl FnOnce() -> String,
) -> String {
    if edit.document_revision == (0, 0) {
        return build();
    }
    let id = edit.widget_id(("selected_element_label", path));
    let key = (edit.document_revision, count, selected);
    if let Some((cached_key, label)) = ui.data(|data| data.get_temp::<(((u64, u64), usize, usize), String)>(id))
        && cached_key == key
    {
        return label;
    }
    let label = build();
    ui.data_mut(|data| data.insert_temp(id, (key, label.clone())));
    label
}

pub(in crate::app) fn draw_foundation_block(
    ui: &mut Ui,
    name: &str,
    block: TagBlock<'_>,
    scope: FieldScope<'_>,
    edit: &mut FieldEditContext<'_>,
) {
    let FieldScope { names, depth, expert_mode, path_prefix } = scope;
    let count = block.len();
    let sel = block_selected_index(ui, edit, path_prefix, count);
    let labeler = BlockLabeler::new(edit, names);
    let selected_label = if count == 0 {
        "NONE".to_owned()
    } else {
        selected_element_label(ui, edit, path_prefix, count, sel, || labeler.label(path_prefix, block, sel))
    };

    let block_default_open = edit.default_open(depth == 0 || is_priority_section(name));
    let open_override = edit.resolve_open(path_prefix, block_default_open);
    // A clipboard is compatible when it came from the same group + block schema
    // position AND holds elements of the same on-disk size. Element subscripts
    // are stripped so which parent block element is selected doesn't matter —
    // the block's shape is identical across siblings. A size mismatch means a
    // different struct version; surfacing it as `VersionMismatch` keeps a
    // cross-version paste out of the menu (the engine would reject it after the
    // click anyway) and prevents version corruption until upgrade/downgrade.
    let paste_gate = clipboard_paste_gate(edit, path_prefix, Some(block.element_size()));
    let block_size_label = edit
        .show_block_sizes
        .then(|| format_block_size_label(count, block.element_size()));
    let actions = draw_foundation_block_control(
        ui,
        BlockControl {
            name,
            selected_label: &selected_label,
            selected_index: sel,
            count,
            max_count: Some(block.definition().max_count()),
            editable: edit.editable,
            allow_structural: !edit.structure_locked, // a real block allows add/delete
            view_scope: edit.view_scope,
            tag_key: edit.tag_key,
            path_salt: path_prefix,
            depth,
            default_open: block_default_open,
            open_override,
            show_search_jump: edit.is_active_filter(),
            paste_gate,
            block_size_label: block_size_label.as_deref(),
        },
        |i| labeler.label(path_prefix, block, i),
        |ui| {
            if count == 0 {
                ui.label(
                    RichText::new("NONE / empty block")
                        .italics()
                        .color(subtle_dark()),
                );
                return;
            }
            if let Some(element) = block.element(sel) {
                let element_path = format!("{path_prefix}[{sel}]");
                draw_struct_fields_inline(
                    ui,
                    element,
                    FieldScope { depth: depth + 1, path_prefix: &element_path, ..scope },
                    edit,
                );
            }
        },
    );

    handle_block_actions(ui, edit, path_prefix, sel, count, expert_mode, &actions);
    if actions.reorganize {
        *edit.block_table_request = Some(BlockTableRequest {
            path: path_prefix.to_owned(),
            label: clean_field_name(name),
            view_scope: edit.view_scope.to_owned(),
            selected: sel,
        });
    }

    // Copy the selected element, or the whole block, onto the clipboard.
    let copy_indices: Option<Vec<usize>> = if actions.copy {
        Some(vec![sel])
    } else if actions.copy_block {
        Some((0..count).collect())
    } else {
        None
    };
    if let Some(indices) = copy_indices {
        let elements: Vec<_> = indices
            .iter()
            .filter_map(|&i| block.element_snapshot(i))
            .collect();
        if !elements.is_empty() {
            *edit.block_clip_request = Some(BlockClipboard {
                game: edit.game,
                group_tag: edit.group_tag,
                block_path: path_prefix.to_owned(),
                label: clean_field_name(name),
                element_size: Some(block.element_size()),
                whole_block: actions.copy_block,
                elements,
                id: BlockClipboard::next_id(),
            });
        }
    }

    // Copy the whole block as TSV (plaintext, Excel-friendly).
    if actions.copy_block_tsv && count > 0 {
        let tsv = block_to_tsv(&block, names);
        if !tsv.is_empty() {
            ui.copy_text(tsv);
        }
    }

    // Request the TSV-import window for this block.
    if actions.paste_tsv && count > 0 {
        *edit.tsv_paste_request = Some(TsvPasteRequest {
            block_path: path_prefix.to_owned(),
            block_label: clean_field_name(name),
            element_count: count,
        });
    }

    // Paste / replace from the clipboard. The elements are cloned only for an
    // action that was clicked: this runs for every block drawn, every frame,
    // and used to deep-copy the whole clipboard each time.
    if let Some(clip) = edit.block_clipboard
        && (actions.paste || actions.replace_element || actions.replace_block)
    {
        let elements = clip.elements.clone();
        if actions.paste {
            let at = if count == 0 { 0 } else { sel + 1 };
            edit.block_ops.push(BlockOp {
                path: path_prefix.to_owned(),
                kind: BlockOpKind::Paste {
                    at,
                    elements: elements.clone(),
                },
            });
            set_block_selected_index(ui, edit, path_prefix, at);
        }
        if actions.replace_element && count > 0 {
            edit.block_ops.push(BlockOp {
                path: path_prefix.to_owned(),
                kind: BlockOpKind::ReplaceElement {
                    at: sel,
                    elements: elements.clone(),
                },
            });
            set_block_selected_index(ui, edit, path_prefix, sel);
        }
        if actions.replace_block {
            // Destructive (clears the block) — route through the confirm modal.
            *edit.block_confirm = Some(BlockConfirm {
                // Stamped by the pane once this render returns; the field
                // renderers are shared and have no kit of their own.
                kit: None,
                opened_at: None,
                tag_key: edit.tag_key.to_owned(),
                path: path_prefix.to_owned(),
                kind: BlockOpKind::ReplaceBlock { elements },
                message: format!(
                    "Replace ALL {count} entries in this block with {} copied entries?\n\n\
                     Known block-index references to the old entries will be cleared. \
                     Indices inside the copied entries keep their copied values and may need review.",
                    edit.block_clipboard.map_or(0, |c| c.elements.len())
                ),
                confirm_label: "Replace".to_owned(),
            });
        }
    }
}

pub(in crate::app) fn format_block_size_label(count: usize, element_size: usize) -> String {
    let total = count.saturating_mul(element_size);
    format!(
        "{} x {} B = {}",
        count,
        element_size,
        format_byte_count(total)
    )
}

pub(in crate::app) fn format_byte_count(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f32 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", bytes as f32 / (1024.0 * 1024.0))
    } else {
        // A bulk container extraction is measured in gigabytes, and "8734.2 MiB"
        // is a number the reader has to divide themselves.
        format!("{:.1} GiB", bytes as f32 / (1024.0 * 1024.0 * 1024.0))
    }
}

/// Translate header button clicks into block selection changes / deferred ops.
pub(in crate::app) fn handle_block_actions(
    ui: &Ui,
    edit: &mut FieldEditContext<'_>,
    path: &str,
    sel: usize,
    count: usize,
    expert_mode: bool,
    actions: &BlockHeaderActions,
) {
    if let Some(new_sel) = actions.new_selection {
        set_block_selected_index(ui, edit, path, new_sel);
    }
    if actions.add {
        edit.block_ops.push(BlockOp {
            path: path.to_owned(),
            kind: BlockOpKind::Add,
        });
        // Select the new (appended) element next frame.
        set_block_selected_index(ui, edit, path, count);
    }
    if actions.insert {
        edit.block_ops.push(BlockOp {
            path: path.to_owned(),
            kind: BlockOpKind::Insert(sel),
        });
        set_block_selected_index(ui, edit, path, sel);
    }
    if actions.duplicate {
        edit.block_ops.push(BlockOp {
            path: path.to_owned(),
            kind: BlockOpKind::Duplicate(sel),
        });
        set_block_selected_index(ui, edit, path, sel + 1);
    }
    if actions.delete && count > 0 {
        if expert_mode {
            edit.block_ops.push(BlockOp {
                path: path.to_owned(),
                kind: BlockOpKind::Delete(sel),
            });
            // The selection stays put, as after a confirmed delete: the
            // element that moves into its place is shown (or the new last
            // one, as the stored index is clamped).
        } else {
            *edit.block_confirm = Some(BlockConfirm {
                // Stamped by the pane once this render returns; the field
                // renderers are shared and have no kit of their own.
                kit: None,
                opened_at: None,
                tag_key: edit.tag_key.to_owned(),
                path: path.to_owned(),
                kind: BlockOpKind::Delete(sel),
                message: format!("Delete element {sel} of {count} from this block?"),
                confirm_label: "Delete".to_owned(),
            });
        }
    }
    if actions.delete_all && count > 0 {
        *edit.block_confirm = Some(BlockConfirm {
            // Stamped by the pane once this render returns; the field
            // renderers are shared and have no kit of their own.
            kit: None,
            opened_at: None,
            tag_key: edit.tag_key.to_owned(),

            path: path.to_owned(),
            kind: BlockOpKind::DeleteAll,
            message: format!("Delete ALL {count} elements from this block?"),
            confirm_label: "Delete".to_owned(),
        });
    }
}
