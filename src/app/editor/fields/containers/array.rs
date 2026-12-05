//! The array draw.

use super::*;

pub(in crate::app) fn draw_foundation_array(
    ui: &mut Ui,
    name: &str,
    array: blam_tags::TagArray<'_>,
    scope: FieldScope<'_>,
    edit: &mut FieldEditContext<'_>,
) {
    let FieldScope { names, depth, path_prefix, .. } = scope;
    let count = array.len();
    let sel = block_selected_index(ui, edit, path_prefix, count);
    let selected_label = if count == 0 {
        "NONE".to_owned()
    } else {
        block_element_dropdown_label(array.element(sel), names, sel)
    };
    let array_default_open = edit.default_open(depth == 0);
    let open_override = edit.resolve_open(path_prefix, array_default_open);
    // A clipboard is compatible when it came from this same array schema
    // position. Element subscripts are stripped so which parent block element is
    // selected doesn't matter — the array's shape is identical across siblings.
    // Arrays are fixed-count inline structs, not FieldSet-versioned, so there's
    // no version dimension to gate on (only group + schema position).
    let paste_gate = clipboard_paste_gate(edit, path_prefix, None);
    let actions = draw_foundation_block_control(
        ui,
        BlockControl {
            name,
            selected_label: &selected_label,
            selected_index: sel,
            count,
            max_count: None, // arrays are fixed-size — capacity gate not applicable
            editable: edit.editable,
            allow_structural: false, // arrays are fixed-size — no add/delete
            view_scope: edit.view_scope,
            tag_key: edit.tag_key,
            path_salt: path_prefix,
            depth,
            default_open: array_default_open,
            open_override,
            show_search_jump: edit.is_active_filter(),
            paste_gate,
            block_size_label: None,
        },
        |i| block_element_dropdown_label(array.element(i), names, i),
        |ui| {
            if count == 0 {
                ui.label(
                    RichText::new("NONE / empty array")
                        .italics()
                        .color(subtle_dark()),
                );
                return;
            }
            if let Some(element) = array.element(sel) {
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
    // Arrays support selection, read-only copy/TSV, and in-place replace of an
    // element (their fixed count rules out insert/delete).
    if let Some(new_sel) = actions.new_selection {
        set_block_selected_index(ui, edit, path_prefix, new_sel);
    }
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
            .filter_map(|&i| array.element_snapshot(i))
            .collect();
        if !elements.is_empty() {
            *edit.block_clip_request = Some(BlockClipboard {
                game: edit.game,
                group_tag: edit.group_tag,
                block_path: path_prefix.to_owned(),
                label: clean_field_name(name),
                // Inline arrays aren't FieldSet-versioned and expose no element-
                // size accessor — no version dimension to gate on.
                element_size: None,
                whole_block: actions.copy_block,
                elements,
                id: BlockClipboard::next_id(),
            });
        }
    }
    if actions.replace_element && count > 0
        && let Some(elements) = edit.block_clipboard.map(|clip| clip.elements.clone()) {
            edit.block_ops.push(BlockOp {
                path: path_prefix.to_owned(),
                kind: BlockOpKind::ReplaceElement { at: sel, elements },
            });
            set_block_selected_index(ui, edit, path_prefix, sel);
        }
    if actions.copy_block_tsv && count > 0 {
        let tsv = array_to_tsv(&array, names);

        if !tsv.is_empty() {
            ui.copy_text(tsv);
        }
    }
}
