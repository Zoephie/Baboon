//! The shader reference cell.

use super::*;

/// How one kind of tag-reference cell differs from the others.
pub(super) struct ShaderReferenceCell<'a> {
    /// Prefix for the cell's widget ids.
    pub(super) id: &'static str,
    /// What Open opens, and what a drop must be.
    pub(super) group_tag: u32,
    /// The referenced tag's extension, as the cell may spell it.
    pub(super) extension: &'a str,
    pub(super) browse_extensions: &'a [&'a str],
    /// Show the referenced bitmap beside the path.
    pub(super) thumbnail: bool,
    /// The cell text a dropped tag becomes.
    pub(super) drop_value: fn(&DraggedTagRef) -> String,
    /// A browsed file's path, as the cell text.
    pub(super) normalize: fn(&std::path::Path, Option<&std::path::Path>) -> Result<String, String>,
}

/// How a reference cell's text becomes edits, for committing it without the
/// cell; the same edits the cell's caller makes from the text it returns.
pub(super) type ReferenceCommitOps = Box<dyn Fn(&str) -> Result<DeferredOps, String>>;

/// A tag-reference cell in the shader grid: an optional thumbnail, the path
/// in a text box, Open, "..." browse, and a drop target for a tag dragged
/// from the browser. Returns the text to commit; the caller decides how it
/// is applied.
///
/// Bitmap, shader-template and structural references were three copies of
/// this that had drifted: only the bitmap cell marked a missing target, hinted
/// an empty one, and ignored drops on a read-only tag, and only it and browse
/// updated the text box after a drop.
pub(super) fn draw_shader_reference_cell(
    ui: &mut Ui,
    edit: &mut FieldEditContext<'_>,
    value: &ShaderValueCell<'_>,
    cell: &ShaderReferenceCell<'_>,
    commit_ops: &dyn Fn(&FieldEditContext<'_>) -> ReferenceCommitOps,
) -> Option<String> {
    let ShaderValueCell { rect, buffer_key, row_edit, hint, .. } = *value;
    let current = row_edit.current.clone();
    let extension = cell.extension;
    // Browse fits its label and shared icon/text padding; every gap is 4px.
    let browse_width = ui
        .painter()
        .layout_no_wrap(
            "Browse".to_owned(),
            egui::TextStyle::Button.resolve(ui.style()),
            text_dark(),
        )
        .size()
        .x
        .ceil()
        + BUTTON_ICON_SIZE
        + BUTTON_ICON_TEXT_GAP
        + BUTTON_TEXT_PADDING_X * 2.0;
    let open_rect = egui::Rect::from_min_size(
        rect.right_top() - Vec2::new(BUTTON_HEIGHT, 0.0),
        ICON_BUTTON_SIZE,
    );
    let browse_rect = egui::Rect::from_min_size(
        open_rect.left_top() - Vec2::new(browse_width + 4.0, 0.0),
        Vec2::new(browse_width, BUTTON_HEIGHT),
    );
    // The grid shows the path with its extension; strip it so it resolves
    // like a normal tag reference.
    // In the Simplified grid a reference at its default has an empty box,
    // the default's name as its hint; its thumbnail and Open show the default.
    let default_ref = (current.is_empty())
        .then(|| hint.and_then(|hint| hint.text.clone()))
        .flatten();
    let cleaned = sanitize_ref_path(default_ref.as_deref().unwrap_or(&current));
    let open_ref = cleaned
        .strip_suffix(&format!(".{extension}"))
        .unwrap_or(&cleaned)
        .to_owned();
    let open_enabled = !open_ref.is_empty() && open_ref != "NONE";
    let thumb = (cell.thumbnail && open_enabled)
        .then(|| shader_bitmap_thumbnail(ui, edit, cell.group_tag, &open_ref))
        .flatten();
    let text_rect = egui::Rect::from_min_size(
        rect.left_top(),
        Vec2::new(
            (browse_rect.left() - rect.left() - 4.0).max(40.0),
            rect.height(),
        ),
    );
    let icon_inset = if thumb.is_some() { 28 } else { 23 };

    if shader_action_button(
        ui,
        open_rect,
        (cell.id, "open", buffer_key),
        ButtonIcon::Open,
        "",
        open_enabled,
    )
    .on_hover_text(format!(
        "Open the referenced {extension} tag (Alt: floating window)"
    ))
    .clicked()
    {
        edit.out.open_request = Some(OpenTagRequest {
            group_tag: cell.group_tag,
            rel_path: open_ref.clone(),
            float: ui.input(|i| i.modifiers.alt),
        });
    }

    let id = edit.widget_id((cell.id, "text", buffer_key));
    let mut draft = edit.buffers.take(buffer_key, &current);
    // Missing references use the same error style as the standard fields.
    let missing = open_enabled
        && reference_target_missing_cached(
            ui,
            edit.names,
            edit.tags_root,
            edit.game,
            cell.group_tag,
            &open_ref,
        );
    let text_color = if missing {
        invalid_value_text()
    } else {
        material_text()
    };
    // The kit's folders and tags of the cell's group, offered under the box
    // once its text has been changed.
    let groups = [cell.group_tag];
    let completion = TagPathCompletion::for_kit(
        edit.tag_reference_catalog.map(|catalog| catalog.entries),
        edit.tags_root,
        edit.names,
        Wanted::Tags(Some(&groups)),
        edit.game,
    );
    let offer = Offer::new(draft.changed, &draft.text);
    let mut picked = None;
    let mut commit = None;
    shader_cell_scope(ui, text_rect, |ui| {
        ui.visuals_mut().extreme_bg_color = foundation_input();
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _width: f32| {
            let full = text.as_str();
            let display = if ui.memory(|m| m.has_focus(id)) {
                full
            } else {
                shader_reference_name(full)
            };
            let font = egui::TextStyle::Body.resolve(ui.style());
            // Find matched the whole path; the matches in the name shown are marked.
            match findable_part_layout_job(ui, (full, full.len() - display.len(), display), font.clone(), text_color, grid_value_kind(ui)) {
                Some(job) => ui.fonts_mut(|fonts| fonts.layout_job(job)),
                None => ui.painter().layout_no_wrap(display.to_owned(), font, text_color),
            }
        };
        let text_edit = crate::app::ui_kit::singleline_text_edit(&mut draft.text)
                .id(id)
                .margin(egui::Margin {
                    left: icon_inset,
                    right: 4,
                    top: 2,
                    bottom: 2,
                })
                .desired_width(text_rect.width())
                .background_color(if missing { invalid_value_fill() } else { foundation_input() })
                .layouter(&mut layouter)
                .hint_text(match default_ref.as_deref() {
                    Some(default) => placeholder_text(shader_reference_name(default)),
                    None => placeholder_text("(no reference)"),
                })
                .text_color(text_color)
                .font(egui::TextStyle::Body)
                .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
                .vertical_align(egui::Align::Center);
        let resp = match &completion {
            Some(completion) => {
                text_edit
                    .show_through(ui, &mut |ui, text_edit| {
                        let (output, row) = completion.show(ui, id, text_edit, &offer);
                        picked = row;
                        output
                    })
                    .response
                    .response
            }
            None => ui.add(text_edit),
        };
        let shown = shader_reference_name(&draft.text);
        if shown != draft.text
            || ui
                .painter()
                .layout_no_wrap(
                    shown.to_owned(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    text_color,
                )
                .size()
                .x
                > text_rect.width() - icon_inset as f32 - 4.0
        {
            resp.clone().on_hover_text(draft.text.clone());
        }
        if missing {
            ui.painter().rect_stroke(
                resp.rect, ui.visuals().widgets.inactive.corner_radius,
                invalid_value_stroke(), egui::StrokeKind::Inside,
            );
            resp.clone()
                .on_hover_text(format!("Referenced {extension} not found on disk"));
        }
        // The box holds the picked row's text already. A tag becomes the
        // cell's own form of it, as a dropped one does.
        match picked.take() {
            Some(Picked::Folder) => draft.changed = true,
            Some(Picked::Tag { group_tag, path }) => {
                let value = (cell.drop_value)(&DraggedTagRef {
                    group_tag,
                    input: format_tag_reference_input(group_tag, &path),
                    rel_path: path,
                    file_path: None,
                    kit: None,
                });
                draft.set_clean(value.clone());
                commit = Some(value);
            }
            None => {}
        }
        draft.note_response(&resp);
        if shader_should_commit(ui, &mut draft, &resp, hint) {
            commit = Some(draft.text.trim().to_owned());
        }
    });
    keep_shader_commit(&mut draft, hint, || {
        let ops = commit_ops(edit);
        DraftCommit::new(edit.tag_key, vec![buffer_key.to_owned()], move |texts| {
            ops(texts[0])
        })
    });

    if let Some(texture) = &thumb {
        let thumb_rect = egui::Rect::from_min_size(
            text_rect.left_top() + Vec2::new(1.0, 1.0),
            Vec2::splat(text_rect.height() - 2.0),
        );
        ui.painter().image(
            texture.id(),
            thumb_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        // Hover → enlarged preview popup (up to native, ≤256px) + path,
        // mirroring Foundation's help-popup image.
        ui.interact(
            thumb_rect,
            ui.make_persistent_id(("shader_thumb_hover", &open_ref)),
            Sense::hover(),
        )
        .on_hover_ui(|ui| {
            bitmap_hover_preview_ui(ui, texture, &open_ref, material_muted_text());
        });
    }
    if thumb.is_none() {
        paint_tag_icon_at(
            ui,
            Some(cell.group_tag),
            edit.game,
            shader_tag_icon_rect(text_rect),
        );
    }

    // Drop a tag of the right group from the browser onto the cell, received
    // by a hover interaction laid over the text box — the structure the
    // browser's drag test drives end to end.
    if edit.editable {
        let drop = ui.interact(
            text_rect,
            ui.make_persistent_id((cell.id, "drop", buffer_key)),
            Sense::hover(),
        );
        let own_kit = edit.kit;
        let accepts = |payload: &DraggedTagRef| {
            payload.group_tag == cell.group_tag && payload.fits_kit(own_kit)
        };
        if let Some(drag) = crate::app::browser::drag_move::hovered_tag(&drop) {
            let color = match drag {
                crate::app::browser::drag_move::TagDrag::Tag(payload) if accepts(&payload) => accept_text(),
                _ => reference_missing_text(),
            };
            ui.painter().rect_stroke(
                text_rect,
                2.0,
                Stroke::new(1.5_f32, color),
                egui::StrokeKind::Inside,
            );
        }
        if let Some(payload) = crate::app::browser::drag_move::released_tag(&drop)
            && accepts(&payload)
        {
            let value = (cell.drop_value)(&payload);
            draft.set_clean(value.clone());
            commit = Some(value);
        }
    }

    if shader_action_button(
        ui,
        browse_rect,
        (cell.id, "browse", buffer_key),
        ButtonIcon::Browse,
        "Browse",
        edit.editable,
    )
    .on_hover_text(format!("Browse for a .{extension} tag file"))
    .clicked()
    {
        let mut dialog = rfd::FileDialog::new()
            .add_filter(format!("{extension} tag"), cell.browse_extensions)
            .set_title(format!("Select {extension} Tag"));
        if let Some(tags_root) = edit.tags_root {
            dialog = dialog.set_directory(tag_reference_start_dir(tags_root, &open_ref));
        }
        if let Some(path) = dialog.pick_file() {
            match (cell.normalize)(&path, edit.tags_root) {
                Ok(rel) => {
                    draft.set_clean(rel.clone());
                    commit = Some(rel);
                }
                Err(error) => {
                    if let Some(status) = edit.status.as_deref_mut() {
                        *status = Status::error(error);
                    }
                }
            }
        }
    }
    edit.buffers.put(buffer_key.to_owned(), draft);
    commit
}
