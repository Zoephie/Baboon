//! The block-index row: a field that names an element of another block.

use super::*;
use crate::app::ui_kit::wheel::{combo_scroll_next_i64, dropdown_wheel_delta};

/// The dropdown label of every element of `target`: what the block-index
/// picker labels each row, a row at a time.
#[cfg(test)]
pub(in crate::app) fn block_index_target_labels(
    root: Option<TagStruct<'_>>,
    target: &BlockIndexTarget,
    names: &TagNameIndex,
) -> Vec<String> {
    let block = root
        .and_then(|root| root.field_path(&target.path))
        .and_then(|field| field.as_block());
    (0..target.len)
        .map(|index| {
            block_element_dropdown_label(
                block.as_ref().and_then(|b| b.element(index)),
                names,
                index,
            )
        })
        .collect()
}

/// The block a block-index field points into, or whose elements a
/// block-flags field's bits stand for: found the same way for both.
pub(in crate::app) fn block_index_target_options(
    tag_struct: &TagStruct<'_>,
    field: &TagField<'_>,
    root: Option<TagStruct<'_>>,
    struct_path: &str,
    targets: &blam_tags::index_targets::IndexTargets,
) -> Option<BlockIndexTarget> {
    let definition = field.definition();
    if definition.block_index_target().is_none()
        && definition.block_flags_target().is_none()
        && !matches!(field.field_type(), TagFieldType::CustomCharBlockIndex | TagFieldType::CustomShortBlockIndex | TagFieldType::CustomLongBlockIndex)
    {
        return None;
    }
    let path = append_field_path_for(if root.is_some() { struct_path } else { "" }, field);
    targets.resolve(root.unwrap_or(*tag_struct), &path)
}

/// A block-index field rendered like Foundation: a dropdown of the target
/// block's elements with a leading `<none>` (value −1), plus a "go to" button
/// that scrolls to the referenced element.
#[allow(clippy::too_many_arguments)]
/// What a block-index row shows for a value naming no element: `<none>` for
/// an unset (negative) index, and the stored number marked out of range for
/// one past the end of its block, which would otherwise read as unset.
pub(super) fn unresolved_block_index_text(current: i64) -> String {
    if current < 0 {
        "<none>".to_owned()
    } else {
        format!("{current}. (out of range)")
    }
}

pub(in crate::app) fn draw_foundation_block_index_row(
    ui: &mut Ui,
    meta: &FieldDisplayMeta,
    current: i64,
    target: &BlockIndexTarget,
    depth: usize,
    path: &str,
    edit: &mut FieldEditContext<'_>,
) {
    let target_block_path = target.path.as_str();
    let editable = edit.can_edit(meta);
    let in_range = current >= 0 && (current as usize) < target.len;
    // Only the selected element's label is needed to draw a closed combo. The
    // rest used to be built here too, every frame, for every block-index field
    // on screen: one recursive walk per element of the target block.
    let root = edit.root;
    let default_names = TagNameIndex::default();
    let names = edit.names.unwrap_or(&default_names);
    let labeler = BlockLabeler::new(edit, names);
    let target_label = |block: Option<TagBlock<'_>>, index: usize| match block {
        Some(block) => labeler.label(target_block_path, block, index),
        None => format!("{index}."),
    };
    let selected_text = if in_range {
        selected_element_label(ui, edit, &format!("{path}=>{target_block_path}"), target.len, current as usize, || {
            let block = root
                .and_then(|root| root.field_path(target_block_path))
                .and_then(|field| field.as_block());
            target_label(block, current as usize)
        })
    } else {
        unresolved_block_index_text(current)
    };

    let breakpoint = foundation_field_breakpoint(ui, depth, 180.0 + 32.0, "");
    foundation_field_row_at(ui, meta, depth, breakpoint, |ui| {
        let value_width = 300.0_f32.min((ui.available_size_before_wrap().x - 32.0).max(1.0));

        if editable {
            let mut new_index: Option<i64> = None;
            let block = std::cell::OnceCell::new();
            // The field's own id, as the enum dropdown's: an id from the
            // row's place in the layout moved when culling restored a row
            // of the same label above it (the trigger takes focus), so the
            // click went to that row's dropdown, or to none.
            let popup_id = edit.widget_id(("block_index", path, target.len));
            let (response, selection, popup_open) = searchable_block_selector_with_none(
                ui,
                popup_id,
                &selected_text,
                if in_range {
                    current as usize
                } else {
                    usize::MAX
                },
                target.len,
                value_width,
                &|index| {
                    let block = block.get_or_init(|| {
                        root.and_then(|root| root.field_path(target_block_path))
                            .and_then(|field| field.as_block())
                    });
                    target_label(*block, index)
                },
                Some("<none>"),
            );
            if let Some(index) = selection {
                new_index = Some(if index == usize::MAX {
                    -1
                } else {
                    index as i64
                });
            }
            let wheel_delta = dropdown_wheel_delta(ui, &response, popup_open);
            if let Some(delta) = wheel_delta
                && let Some(next) = combo_scroll_next_i64(current, -1, target.len as i64 - 1, delta)
                {
                    new_index = Some(next);
                }
            if let Some(index) = new_index {
                edit.pending.push(PendingFieldEdit {
                    path: path.to_owned(),
                    input: index.to_string(),
                });
            }
        } else {
            foundation_input_cell(ui, &selected_text, value_width);
        }

        // "Go to" the referenced element: scroll to the target block and select
        // the element (reuses the 3.4 jump-to-block scroll mechanism).
        // The readable breadcrumb, as the parent jump shows, rather than the
        // positional `name#ordinal` path the target resolves to.
        let go_to_tooltip = format!("Go to referenced element\n{} \u{203A} {current}", breadcrumb_for_path(target_block_path));
        let go_to = icon_button(
            ui,
            ButtonIcon::JumpTo,
            &go_to_tooltip,
            in_range,
            text_dark(),
        );
        let go_to = if in_range {
            go_to
        } else if current < 0 {
            go_to.on_disabled_hover_text("No referenced element (index is <none>)")
        } else {
            go_to.on_disabled_hover_text(format!(
                "No referenced element: {current} is past the end of {target_block_path} ({} elements)",
                target.len
            ))
        };
        #[cfg(test)]
        ui.data_mut(|data| data.insert_temp(egui::Id::unique((
            "block_index_jump_test", edit.tag_key, strip_field_ordinals(path),
        )), go_to.rect));
        if go_to.clicked() {
            // The pane treats its scoped navigation request as a reason to
            // render offscreen destinations, even when selection is unchanged.
            let jump_id = parent_block_jump_id(edit.view_scope, edit.tag_key);
            ui.data_mut(|d| d.insert_temp(jump_id, target_block_path.to_owned()));
            // The target can sit in an element of an ancestor block other than
            // the one shown (a squad's initial task in `ai objectives[1]` while
            // `ai objectives` shows element 0): select those elements too, or
            // the jump never lands and its request holds the headers open.
            for (ancestor, index) in crate::app::references::ancestor_block_indices(target_block_path) {
                set_block_selected_index(ui, edit, &ancestor, index);
            }
            set_block_selected_index(ui, edit, target_block_path, current as usize);
            ui.ctx().request_repaint();
        }
    });
}
