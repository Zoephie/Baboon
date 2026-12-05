//! Tag-reference rows, validation, and path selection.

use super::*;
use crate::core::tag_path_completion::Wanted;
use std::borrow::Cow;

pub(in crate::app) fn tag_reference_catalog_for_source(
    source: &LoadedSourceData,
    expert_mode: bool,
) -> Option<TagReferenceCatalog<'_>> {
    matches!(&source.source, TagSource::IoStoreContainerSet { .. }).then_some(TagReferenceCatalog {
        entries: &source.entries,
        revision: source.entries.revision(),
        group_tree: &source.group_tree,
        expert_mode,
    })
}

/// Whether the picker offers a tag of `candidate_group`: one of
/// `allowed_groups` (already expanded to their descendants), or any group
/// when the schema allows none, as the tool takes any for such a field.
pub(super) fn tag_reference_picker_group_allowed(
    allowed_groups: &[u32],
    candidate_group: u32,
    expert_mode: bool,
) -> bool {
    expert_mode || allowed_groups.is_empty() || allowed_groups.contains(&candidate_group)
}

#[cfg(test)]
pub(super) fn tag_reference_catalog_entry_matches(entry: &TagEntry, filter: &str) -> bool {
    crate::app::browser::entry_matches(entry, filter)
}

pub(in crate::app) fn draw_tag_reference_catalog_picker_contents(
    ui: &mut Ui,
    picker_id: egui::Id,
    catalog: TagReferenceCatalog<'_>,
    picker: &mut TagReferencePickerState,
) -> Option<String> {
    let search = ui.add(
        crate::app::ui_kit::singleline_text_edit(&mut picker.search)
            .hint_text(placeholder_text("Search tag names or groups"))
            .desired_width(f32::INFINITY),
    );
    search.on_hover_text(
        "Searches tag filenames, friendly group names, and four-character group codes",
    );
    if catalog.expert_mode {
        ui.label(
            RichText::new("Expert mode: showing all tag groups")
                .color(expert_mode_text())
                .small(),
        );
    }
    ui.separator();

    let query = picker.search.trim();
    let groups = tag_reference_picker_matches(catalog, &picker.allowed_groups, query, &mut picker.matches);
    if groups.is_empty() {
        ui.label(
            RichText::new("No compatible tags match this search")
                .color(subtle_dark())
                .small(),
        );
        return None;
    }

    // One list of rows, a heading per group and, under an open one, a row
    // per match, so only the rows in view are drawn. A search opens every
    // group while it lasts; otherwise each opens and closes on a click.
    let searching = !query.is_empty();
    let ctx = ui.ctx().clone();
    let mut states = groups
        .iter()
        .map(|(label, _)| {
            let id = picker_id.with(("group", label));
            egui::collapsing_header::CollapsingState::load_with_default_open(&ctx, id, false)
        })
        .collect::<Vec<_>>();
    // Where each group's heading row is, and how many rows it takes.
    let mut starts = Vec::with_capacity(groups.len());
    let mut rows = 0usize;
    for ((_, matching), state) in groups.iter().zip(&states) {
        starts.push(rows);
        rows += 1 + if searching || state.is_open() { matching.len() } else { 0 };
    }
    let row_height = (ui.text_style_height(&egui::TextStyle::Body) + 2.0 * ui.spacing().button_padding.y)
        .max(ui.spacing().interact_size.y);
    let indent = ui.spacing().indent;
    let mut picked = None;
    // `show_rows` sizes its content from the spacing in force here, so zero
    // it first or a list that fits still scrolls.
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, row_height, rows, |ui, visible| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for row in visible {
                let group = starts.partition_point(|&start| start <= row) - 1;
                let (label, matching) = &groups[group];
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), row_height),
                    if searching { Sense::hover() } else { Sense::click() },
                );
                let Some(entry_offset) = (row - starts[group]).checked_sub(1) else {
                    // The group's heading, with the open/closed arrow.
                    let state = &mut states[group];
                    if response.clicked() {
                        state.toggle(ui);
                        state.store(&ctx);
                    }
                    let openness = if searching { 1.0 } else { state.openness(&ctx) };
                    let mut icon_rect = rect;
                    icon_rect.set_width(indent);
                    let (mut icon, _) = ui.spacing().icon_rectangles(icon_rect);
                    icon.set_center(icon_rect.center());
                    egui::collapsing_header::paint_default_icon(ui, openness, &response.clone().with_new_rect(icon));
                    ui.painter().text(
                        egui::pos2(rect.left() + indent, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        format!("{label} ({})", matching.len()),
                        egui::TextStyle::Body.resolve(ui.style()),
                        ui.style().interact(&response).text_color(),
                    );
                    continue;
                };
                let Some(entry) = matching.get(entry_offset).and_then(|&index| catalog.entries.get(index)) else {
                    continue;
                };
                let mut cell = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                cell.add_space(indent);
                if cell
                    .selectable_label(false, &entry.display_path)
                    .on_hover_text(&entry.display_path)
                    .clicked()
                {
                    picked = Some(entry_reference_input(entry));
                }
            }
        });
    picked
}

/// The picker's matching tags by group, from `matches` while the query,
/// groups and catalog are the ones it was found for, otherwise found afresh
/// and kept there.
fn tag_reference_picker_matches<'m>(
    catalog: TagReferenceCatalog<'_>,
    allowed_groups: &[u32],
    query: &str,
    matches: &'m mut TagReferencePickerMatches,
) -> &'m [(String, Vec<usize>)] {
    // Keyed on the catalog's revision, not its entries' address and count: a
    // rename (remove, then insert sorted) keeps both, and the picker then listed,
    // and picked, whatever had moved into the cached indices.
    let key = (query.to_owned(), allowed_groups.to_vec(), catalog.expert_mode, catalog.revision);
    if matches.key.as_ref() != Some(&key) {
        let search = crate::app::browser::ScopedSearchQuery::new(query);
        matches.groups = catalog
            .group_tree
            .children
            .iter()
            .filter_map(|group_node| {
                let matching = group_node
                    .entries
                    .iter()
                    .copied()
                    .filter(|&index| {
                        catalog.entries.get(index).is_some_and(|entry| {
                            tag_reference_picker_group_allowed(
                                allowed_groups,
                                entry.group_tag,
                                catalog.expert_mode,
                            ) && search.tags_only(entry)
                        })
                    })
                    .collect::<Vec<_>>();
                (!matching.is_empty()).then(|| (group_node.label.clone(), matching))
            })
            .collect();
        matches.key = Some(key);
    }
    &matches.groups
}

/// [`reference_target_missing`], answered from egui memory for up to the
/// recheck interval (a second) at a time.
///
/// Reference rows are redrawn every frame, and each one checked its target
/// with a filesystem stat every time: dozens of stats a frame on a tag full
/// of references, and a stall per frame on a slow or network drive. A file
/// created or deleted outside shows up within the recheck interval.
pub(in crate::app) fn reference_target_missing_cached(
    ui: &Ui,
    names: Option<&TagNameIndex>,
    tags_root: Option<&Path>,
    group_tag: u32,
    rel_path: &str,
) -> bool {
    let Some(root) = tags_root else {
        return false;
    };
    crate::app::ui_kit::file_cache::recheck_cached(
        ui.ctx(),
        ("reference_target_missing", root, group_tag, rel_path),
        || reference_target_missing(names, tags_root, group_tag, rel_path),
    )
}

pub(in crate::app) fn reference_target_missing(
    names: Option<&TagNameIndex>,
    tags_root: Option<&Path>,
    group_tag: u32,
    rel_path: &str,
) -> bool {
    let Some(root) = tags_root else {
        return false;
    };
    let Some(ext) = names
        .and_then(|names| names.name_for(group_tag))
        .or_else(|| blam_tags::paths::group_tag_to_extension(group_tag))
    else {
        return false;
    };
    let mut rel = rel_path.to_owned();
    if !ext.is_empty()
        && let Some(stripped) = rel
            .strip_suffix(&format!(".{ext}"))
            .or_else(|| rel.strip_suffix(&format!(".{}", ext.to_ascii_uppercase())))
        {
            rel = stripped.to_owned();
        }
    if rel.trim().is_empty() {
        return false;
    }
    !blam_tags::paths::resolve_tag_path(root, &rel, ext).exists()
}

/// Resolve the current contents of a tag-reference input to the source entry
/// understood by the shared asynchronous thumbnail service. This deliberately
/// accepts the live draft rather than only the committed tag value, so a pasted
/// or typed bitmap reference begins previewing as soon as it becomes valid.
pub(super) fn bitmap_reference_hover_entry(
    entries: Option<&[TagEntry]>,
    tags_root: Option<&Path>,
    names: Option<&TagNameIndex>,
    input: &str,
    committed: Option<&(u32, String)>,
) -> Option<TagEntry> {
    let (group_tag, path) = parse_tag_reference(input)
        .ok()
        .and_then(|reference| reference.group_tag_and_name)
        .or_else(|| committed.cloned())?;
    if group_tag != u32::from_be_bytes(*b"bitm") {
        return None;
    }
    let mut rel_path = sanitize_ref_path(&path);
    if rel_path.to_ascii_lowercase().ends_with(".bitmap") {
        rel_path.truncate(rel_path.len() - ".bitmap".len());
    }
    if rel_path.is_empty() {
        return None;
    }

    if let Some(entry) = entries.and_then(|entries| {
        entries.iter().find(|entry| {
            entry.group_tag == group_tag && entry_rel_path(entry).eq_ignore_ascii_case(&rel_path)
        })
    }) {
        return Some(entry.clone());
    }

    let root = tags_root?;
    let path = blam_tags::paths::resolve_tag_path(root, &rel_path, "bitmap");
    // Spelled as the folder scan spells the file, so a reference in another
    // letter case finds the thumbnail cached under the scan's key rather than
    // loading it again under a second one.
    if let Some(names) = names
        && let Ok(Some(entry)) = crate::core::source::loose_file_entry(root, &path, names)
    {
        return Some(entry);
    }
    Some(TagEntry {
        key: file_entry_key(&path),
        display_path: format!("{rel_path}.bitmap"),
        group_tag,
        group_name: names
            .and_then(|names| names.name_for(group_tag))
            .map(str::to_owned),
        location: TagEntryLocation::LooseFile(path),
    })
}

pub(in crate::app) fn draw_foundation_tag_reference_row(
    ui: &mut Ui,
    meta: &FieldDisplayMeta,
    value: &str,
    target: Option<&(u32, String)>,
    // `Some(verb)` for references to a geometry tag (render/collision/physics
    // model or animation graph): shows an Import button that runs `tool <verb>`.
    import_verb: Option<&'static str>,
    depth: usize,
    path: &str,
    edit: &mut FieldEditContext<'_>,
    value_width: f32,
) {
    let suffix = "tag reference";
    let buffer_key = format!("{}|{}", edit.tag_key, path);
    let id = edit.widget_id(("tag_ref", &buffer_key));
    let droppable = edit.can_edit(meta);
    let draft = edit.buffers.draft_mut(&buffer_key, value);

    let hierarchy = group_hierarchy(edit.definitions_root, edit.game);
    let accepted = tag_reference_accepted_groups(meta, &hierarchy);
    let mut rejected = (draft.text.trim() != value.trim()).then(|| {
        tag_reference_input_ops(path, &draft.text, accepted.as_deref(), edit.names, edit.game).err().map(|reason| {
            let wrong_type = parse_tag_reference(&tag_reference_input_in_game(&draft.text, edit.game))
                .ok().and_then(|reference| reference.group_tag_and_name)
                .is_some_and(|(group, _)| hierarchy.name(group).is_some()
                    || edit.names.and_then(|names| names.name_for(group)).is_some()
                    || blam_tags::paths::group_tag_to_extension(group).is_some());
            (if wrong_type { "wrong tag type" } else { "invalid reference" }, reason)
        })
    }).flatten();
    // The kit's folders and tags of the groups the field takes, offered
    // under the box once its text has been changed.
    let completion = TagPathCompletion::for_kit(
        edit.tag_reference_catalog.map(|catalog| catalog.entries),
        edit.tags_root,
        edit.names,
        Wanted::Tags(accepted.as_deref()),
        edit.game,
    );
    // Escape in an open list only closes it.
    if rejected.is_some() && ui.memory(|memory| memory.has_focus(id) || memory.had_focus_last_frame(id))
        && !completion_list_open(ui, id)
        && ui.input(|input| input.key_pressed(egui::Key::Escape))
    {
        draft.set_clean(value);
        rejected = None;
    }
    // A prefix of an accepted extension can itself be another group's FOURCC
    // (e.g. `.mode` while typing `.model`). Keep that draft neutral until submit
    // or blur, while complete incompatible extensions still warn immediately.
    let editing_draft = draft.changed && ui.memory(|memory| memory.has_focus(id));
    let unfinished_extension = editing_draft && rejected.is_some() && tag_path::split_extension(&tag_path::from_input(draft.text.trim())).is_some_and(|(_, extension)| {
        let prefix = extension.to_ascii_lowercase();
        accepted.as_ref().is_some_and(|groups| groups.iter().any(|group| {
            hierarchy.name(*group)
                .or_else(|| edit.names.and_then(|names| names.name_for(*group)))
                .or_else(|| blam_tags::paths::group_tag_to_extension(*group))
                .is_some_and(|name| name.len() > prefix.len() && name.to_ascii_lowercase().starts_with(&prefix))
        }))
    });
    if rejected.as_ref().is_some_and(|(label, _)| *label == "invalid reference" || unfinished_extension)
        && editing_draft
    {
        rejected = None;
    }
    // No label (a window naming the field itself): no type caption either,
    // and the box takes what its buttons leave of the row.
    let bare = meta.label.is_empty();
    let stacked = bare || stacked_field_row(ui);
    let row_response = foundation_field_row(ui, meta, depth, |ui| {
            let value_width = if stacked {
                let caption = if bare { 0.0 } else { foundation_caption_space(ui, suffix) };
                (ui.available_size_before_wrap().x - 4.0 * (ICON_BUTTON_SIZE.x + ui.spacing().item_spacing.x)
                    - caption - 2.0).max(1.0)
            } else { value_width };
            let editable = droppable;
            let has_ref = target.is_some();
            let icon_group =
                tag_reference_value_icon_group(meta, target, &draft.text, edit.game);
            // A non-empty reference whose target file is absent on disk.
            let missing = target.as_ref().is_some_and(|(group, rel)| {
                reference_target_missing_cached(ui, edit.names, edit.tags_root, *group, rel)
            });
            let is_bitmap_reference = icon_group == Some(u32::from_be_bytes(*b"bitm"));
            let icon = tag_icon(icon_group, edit.game);
            let value_response = if editable {
                let offer = Offer::new(draft.changed, &draft.text);
                let (response, picked) = foundation_tag_reference_text_edit_cell(
                    ui,
                    &mut draft.text,
                    value_width,
                    id,
                    icon,
                    missing,
                    rejected.as_ref().map(|(label, reason)| (*label, reason.as_str())),
                    completion.as_ref().map(|completion| (completion, &offer)),
                );

                if response.changed() { ui.ctx().request_repaint(); }

                // The box holds the picked row's text already.
                match picked {
                    Some(Picked::Folder) => draft.changed = true,
                    Some(Picked::Tag { group_tag, path: tag }) => {
                        ui.ctx().request_repaint();
                        commit_tag_reference_input(
                            edit.pending,
                            edit.status.as_deref_mut(),
                            path,
                            &format_tag_reference_input(group_tag, &tag),
                            accepted.as_deref(),
                            edit.names,
                            edit.game,
                        );
                        draft.mark_committed();
                    }
                    None => {}
                }
                draft.note_response(&response);
                if draft.should_commit(ui, &response) {
                    ui.ctx().request_repaint();
                    let input = draft.text.trim().to_owned();
                    commit_tag_reference_input(
                        edit.pending,
                        edit.status.as_deref_mut(),
                        path,
                        &input,
                        accepted.as_deref(),
                        edit.names,
                        edit.game,
                    );
                }
                draft.keep_commit(|| {
                    let (path, accepted, game) = (path.to_owned(), accepted.clone(), edit.game);
                    // Named with this kit's index now: the commit may run at
                    // Save, where it is not at hand.
                    let label = accepted.as_deref().map(|accepted| accepted_groups_label(accepted, edit.names)).unwrap_or_default();
                    DraftCommit::new(edit.tag_key, vec![buffer_key.clone()], move |texts| {
                        checked_reference_ops(&path, texts[0], accepted.as_deref(), game, |_| label.clone())
                    })
                });
                response
            } else if !has_ref {
                foundation_tag_reference_input_cell_colored(
                    ui,
                    "(no reference)",
                    value_width,
                    subtle_dark(),
                    Some("This reference is empty"),
                    icon,
                    false,
                    true,
                )
            } else if missing {
                foundation_tag_reference_input_cell_colored(
                    ui,
                    value,
                    value_width,
                    invalid_value_text(),
                    Some("Referenced tag not found on disk"),
                    icon,
                    true,
                    true,
                )
            } else {
                foundation_tag_reference_input_cell_colored(
                    ui,
                    value,
                    value_width,
                    text_dark(),
                    None,
                    icon,
                    false,
                    !is_bitmap_reference,
                )
            };
            // Resolve only the field under the pointer. Looking every bitmap
            // reference up in a large source index on every frame would turn a
            // purely visual affordance into editor-wide work.
            if value_response.hovered()
                && is_bitmap_reference
                && let Some(entry) = bitmap_reference_hover_entry(
                    edit.bitmap_hover_entries,
                    edit.tags_root,
                    edit.names,
                    &draft.text,
                    if draft.changed { None } else { target },
                )
                && let Some(Some(texture)) = bitmap_hover_texture(ui, &entry)
            {
                paint_bitmap_hover_preview(ui, &value_response, &texture, &entry.display_path);
            }
            let browse_clicked = if let Some(catalog) = edit.tag_reference_catalog {
                if editable && !catalog.entries.is_empty() {
                    if foundation_header_button_clicked(ui, "...", true) {
                        *edit.tag_reference_picker = Some(TagReferencePickerState {
                            tag_key: edit.tag_key.to_owned(),
                            field_path: path.to_owned(),
                            allowed_groups: hierarchy.expand(&meta.tag_reference_allowed),
                            search: String::new(),
                            matches: Default::default(),
                        });
                    }
                } else {
                    let _ = foundation_header_button_clicked(ui, "...", false);
                }
                false
            } else {
                foundation_header_button_clicked(ui, "...", editable && edit.tags_root.is_some())
            };
            // Open: load the referenced tag through the active source (loose
            // folder or mounted Campaign Evolved catalog).
            if foundation_header_button_clicked(ui, "Open", target.is_some())
                && let Some(&(group_tag, ref rel_path)) = target {
                    // Alt-click opens the referenced tag in a floating window.

                    let float = ui.input(|i| i.modifiers.alt);
                    *edit.open_request = Some(OpenTagRequest {
                        group_tag,
                        rel_path: rel_path.clone(),
                        float,
                    });
                }
            // Import: only for geometry references (render/collision/physics model,
            // animation graph). Runs the matching `tool` command in the background.
            if let (Some(verb), Some((_, rel_path))) = (import_verb, target.as_ref()) {
                if foundation_header_button_clicked(ui, "Import", edit.tags_root.is_some()) {
                    *edit.tool_import = Some(ToolImportRequest {
                        verb,
                        source_dir: model_source_dir(rel_path),
                    });
                }
            } else {
                let _ = foundation_header_button_clicked(ui, "Import", false);
            }
            if browse_clicked
                && let Some(tags_root) = edit.tags_root {
                    let start_ref = target.as_ref().map(|(_, rel_path)| rel_path.as_str());
                    match choose_tag_reference_input(
                        tags_root,
                        start_ref,
                        accepted.as_deref(),
                        edit.names,
                        edit.definitions_root,
                        edit.game,
                    ) {
                        Ok(Some(input)) => {
                            draft.set_clean(input.clone());
                            edit.pending.push(PendingFieldEdit {
                                path: path.to_owned(),
                                input,
                            });
                        }
                        Ok(None) => {}
                        Err(error) => {
                            if let Some(status) = edit.status.as_deref_mut() {
                                *status = error;
                            }
                        }
                    }
                }
            let draft_text = draft.text.trim();
            let can_clear = has_ref
                || (!draft_text.is_empty() && !draft_text.eq_ignore_ascii_case("none"));
            if foundation_header_button_clicked(ui, "Clear", editable && can_clear) {
                draft.set_clean("");
                // Clicking Clear may blur the text edit and queue its draft
                // first. Clear supersedes that edit; an already-empty stored
                // reference needs no mutation when only a draft was discarded.
                edit.pending.retain(|pending| pending.path != path);
                if has_ref {
                    edit.pending.push(PendingFieldEdit {
                        path: path.to_owned(),
                        input: "NONE".to_owned(),
                    });
                }
            }
            if !bare {
                ui.label(RichText::new(suffix).color(subtle_dark()).small());
            }
        })
        .response;

    // Drag-and-drop: drop a tag from the browser onto this row to set the
    // reference. Accept only when the field is editable and the dropped group
    // is one the reference takes.
    if droppable {
        // A tag path names a tag only in its own kit: one dragged from
        // another kit's browser would point at nothing here, or at an
        // unrelated tag that happens to share the path.
        let own_kit = edit.kit;
        let accepts = |payload: &DraggedTagRef| {
            payload.fits_kit(own_kit)
                && accepted
                    .as_ref()
                    .is_none_or(|accepted| accepted.contains(&payload.group_tag))
        };
        if let Some(drag) = crate::app::browser::drag_move::hovered_tag(&row_response) {
            let color = match drag {
                crate::app::browser::drag_move::TagDrag::Tag(payload) if accepts(&payload) => accept_text(),
                _ => reference_missing_text(),
            };
            ui.painter()
                .rect_stroke(
                    row_response.rect,
                    3.0,
                    Stroke::new(1.5_f32, color),
                    egui::StrokeKind::Middle,
                );
        }
        if let Some(payload) = crate::app::browser::drag_move::released_tag(&row_response)
            && accepts(&payload) {
                draft.set_clean(payload.input.clone());
                edit.pending.push(PendingFieldEdit {
                    path: path.to_owned(),
                    input: payload.input.clone(),
                });
            }
    }
}

/// The groups a reference takes: those its schema allows and every group
/// descended from them, or `None` — any group — when the schema lists none,
/// as the tool does for such a field.
pub(super) fn tag_reference_accepted_groups(
    meta: &FieldDisplayMeta,
    hierarchy: &GroupHierarchy,
) -> Option<Vec<u32>> {
    (!meta.tag_reference_allowed.is_empty()).then(|| hierarchy.expand(&meta.tag_reference_allowed))
}

/// A group's file extension, or its four-character code.
fn group_extension(group: u32, names: Option<&TagNameIndex>) -> String {
    names
        .and_then(|names| names.name_for(group))
        .or_else(|| blam_tags::paths::group_tag_to_extension(group))
        .map(str::to_owned)
        .unwrap_or_else(|| format_group_tag(group))
}

/// How a message names the groups a reference takes: `object (biped,
/// crate, …)`, or just `bitmap`.
fn accepted_groups_label(accepted: &[u32], names: Option<&TagNameIndex>) -> String {
    let Some((&first, rest)) = accepted.split_first() else {
        return "any".to_owned();
    };
    let first = group_extension(first, names);
    if rest.is_empty() {
        return first;
    }
    let shown: Vec<String> = rest
        .iter()
        .take(6)
        .map(|&group| group_extension(group, names))
        .collect();
    let more = if rest.len() > shown.len() {
        ", \u{2026}"
    } else {
        ""
    };
    format!("{first} ({}{more})", shown.join(", "))
}

pub(super) fn commit_tag_reference_input(
    pending: &mut Vec<PendingFieldEdit>,
    status: Option<&mut String>,
    path: &str,
    input: &str,
    accepted: Option<&[u32]>,
    names: Option<&TagNameIndex>,
    game: Option<GameId>,
) {
    match tag_reference_input_ops(path, input, accepted, names, game) {
        Ok(ops) => pending.extend(ops.pending),
        Err(error) => {
            if let Some(status) = status {
                *status = error;
            }
        }
    }
}

/// The edit setting the reference at `path` to `input`, or why it is
/// refused: a group the field doesn't take, or text that isn't a reference.
pub(super) fn tag_reference_input_ops(
    path: &str,
    input: &str,
    accepted: Option<&[u32]>,
    names: Option<&TagNameIndex>,
    game: Option<GameId>,
) -> Result<DeferredOps, String> {
    checked_reference_ops(path, input, accepted, game, |accepted| accepted_groups_label(accepted, names))
}

/// [`tag_reference_input_ops`] with the refusal's group names from `label`,
/// for a commit that runs later without the kit's name index at hand: it
/// takes the label built while drawing, so a save-time refusal names the
/// groups as the row did.
fn checked_reference_ops(
    path: &str,
    input: &str,
    accepted: Option<&[u32]>,
    game: Option<GameId>,
    label: impl FnOnce(&[u32]) -> String,
) -> Result<DeferredOps, String> {
    let input = tag_reference_input_in_game(input, game);
    let input = input.as_ref();
    let parsed = parse_tag_reference(input).map_err(|error| format!("Invalid tag reference: {error}"))?;
    if let Some(accepted) = accepted
        && !tag_reference_group_allowed(&parsed, accepted)
    {
        return Err(format!("Reference must be a {} tag", label(accepted)));
    }
    Ok(field_edit_ops(path, input))
}

/// A typed `path.extension` reference spelled out as `GROUP:path`, with the
/// group the tag's game gives that extension. An extension is a group's name,
/// and games name different groups alike: `.shader` is Halo CE's `shdr`,
/// Halo 2's `shad` and Halo 3's `rmsh`, `.model` Halo CE's `mode` and
/// everyone else's `hlmt`. Left as typed when it already names its group, is
/// empty or `none`, or the game has no group by that name.
pub(in crate::app) fn tag_reference_input_in_game(
    input: &str,
    game: Option<GameId>,
) -> Cow<'_, str> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") || trimmed.contains(':') {
        return Cow::Borrowed(input);
    }
    let typed = tag_path::from_input(trimmed);
    let Some((path, extension)) = tag_path::split_extension(&typed) else {
        return Cow::Borrowed(input);
    };
    match crate::app::help::bundled_group_hierarchy(game).group_named(extension) {
        Some(group_tag) => Cow::Owned(format_tag_reference_input(group_tag, path)),
        None => Cow::Borrowed(input),
    }
}

pub(super) fn tag_reference_value_icon_group(
    meta: &FieldDisplayMeta,
    target: Option<&(u32, String)>,
    input: &str,
    game: Option<GameId>,
) -> Option<u32> {
    if let Ok(parsed) = parse_tag_reference(&tag_reference_input_in_game(input, game))
        && let Some((group, _)) = parsed.group_tag_and_name
    {
        return Some(group);
    }
    if let Some((group, _)) = target {
        return Some(*group);
    }
    let allowed: &[u32] = &meta.tag_reference_allowed;
    match (
        input.trim().is_empty() || input.eq_ignore_ascii_case("none"),
        allowed,
    ) {
        (true, [group]) => Some(*group),
        _ => None,
    }
}

/// Strip the trailing NUL terminator (and surrounding whitespace) from an
/// on-disk tag-reference path so it resolves as a real file path.
pub(in crate::app) fn sanitize_ref_path(path: &str) -> String {
    path.replace('\u{0}', "").trim().to_owned()
}

/// The `tool` verb to (re)import the geometry tag a reference points at, or
/// `None` for any other group. Matched on the resolved group name so it's
/// independent of fourcc byte order.
pub(in crate::app) fn geometry_import_verb(
    names: &TagNameIndex,
    group_tag: u32,
) -> Option<&'static str> {
    // Prefer the loaded name index, but fall back to the library's built-in
    // group→extension table so the button still appears if definitions failed
    // to load for this source.
    let group_name = names
        .name_for(group_tag)
        .or_else(|| blam_tags::paths::group_tag_to_extension(group_tag))?;
    geometry_import_verb_for_group_name(group_name)
}

pub(in crate::app) fn geometry_import_verb_for_group_name(
    group_name: &str,
) -> Option<&'static str> {
    match group_name {
        "render_model" => Some("render"),
        "collision_model" => Some("collision"),
        "physics_model" => Some("physics"),
        "model_animation_graph" => Some("model-animations-uncompressed"),
        _ => None,
    }
}

/// The `tool` source directory for a geometry tag reference: the parent of the
/// tag path. e.g. `objects\characters\masterchief\masterchief` →
/// `objects\characters\masterchief` (the dir `tool render` expects).
pub(in crate::app) fn model_source_dir(rel_path: &str) -> String {
    tag_path::parent(rel_path).unwrap_or(rel_path).to_owned()
}

pub(in crate::app) fn tag_reference_start_dir(tags_root: &Path, rel_path: &str) -> PathBuf {
    let cleaned = sanitize_ref_path(rel_path);
    if cleaned.is_empty() || cleaned.eq_ignore_ascii_case("NONE") {
        return tags_root.to_path_buf();
    }

    let candidate = tags_root.join(tag_path::to_relative(&cleaned));
    candidate
        .parent()
        .filter(|parent| parent.is_dir())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| tags_root.to_path_buf())
}

pub(in crate::app) fn choose_tag_reference_input(
    tags_root: &Path,
    start_ref: Option<&str>,
    accepted: Option<&[u32]>,
    names: Option<&TagNameIndex>,
    definitions_root: Option<&Path>,
    game: Option<GameId>,
) -> Result<Option<String>, String> {
    let start_dir = start_ref
        .map(|rel_path| tag_reference_start_dir(tags_root, rel_path))
        .unwrap_or_else(|| tags_root.to_path_buf());
    let mut dialog = rfd::FileDialog::new()
        .set_title("Select Tag Reference")
        .set_directory(start_dir);
    if let Some((name, extensions)) = tag_reference_dialog_filter(accepted, names) {
        dialog = dialog.add_filter(name, &extensions);
    }
    let picked = dialog.pick_file();
    let Some(picked) = picked else {
        return Ok(None);
    };
    let rel = tag_reference_relative_path(&picked, tags_root)?;
    let extension = rel
        .extension()
        .and_then(|ext| ext.to_str())
        .ok_or_else(|| "Selected tag file has no extension".to_owned())?;
    let group_tag = tag_reference_group_for_extension(extension, accepted, names, definitions_root, game)?;
    let path = tag_path::relative_tag_path(&rel.with_extension(""));
    Ok(Some(format_tag_reference_input(group_tag, &path)))
}

/// The browse dialog's filter: named for what the schema allows, over every
/// extension the reference takes — an `object` field lists .biped, .weapon,
/// .scenery and the rest. `None` when nothing narrows it.
pub(super) fn tag_reference_dialog_filter(
    accepted: Option<&[u32]>,
    names: Option<&TagNameIndex>,
) -> Option<(String, Vec<String>)> {
    let accepted = accepted.filter(|accepted| !accepted.is_empty())?;
    let mut extensions: Vec<String> = Vec::new();
    for &group in accepted {
        let extension = group_extension(group, names);
        if !extensions.contains(&extension) {
            extensions.push(extension);
        }
    }
    Some((group_extension(accepted[0], names), extensions))
}

/// The group a picked file's `extension` names, checked against what the field
/// takes.
///
/// An extension is a group's name in *some* game, and games name different groups
/// alike — `.shader` is Campaign Evolved's `shdr`, Halo 2's `shad` and Halo 3's
/// `rmsh`. So the answer is asked of this game's definitions first. The kit's index
/// comes second, and used to come first: it is merged from every game's
/// `_meta.json` with first-write-wins over folders in name order, so it answers
/// Halo 2 for all of them, which is the same accident the game removes.
pub(super) fn tag_reference_group_for_extension(
    extension: &str,
    accepted: Option<&[u32]>,
    names: Option<&TagNameIndex>,
    definitions_root: Option<&Path>,
    game: Option<GameId>,
) -> Result<u32, String> {
    if let Some(accepted) = accepted.filter(|accepted| !accepted.is_empty()) {
        if let Some(&group) = accepted
            .iter()
            .find(|&&group| group_extension(group, names).eq_ignore_ascii_case(extension))
        {
            return Ok(group);
        }
        return Err(format!(
            "Selected tag must be a {} tag",
            accepted_groups_label(accepted, names)
        ));
    }

    let from_game = group_hierarchy(definitions_root, game)
        .group_named(extension)
        // A kit with no definitions folder of its own still has the bundled ones.
        .or_else(|| crate::app::help::bundled_group_hierarchy(game).group_named(extension));
    from_game
        .or_else(|| names.and_then(|names| names.group_tag_for(extension)))
        .or_else(|| extension_to_group_tag(extension))
        .ok_or_else(|| format!("Unknown tag extension: {extension}"))
}

pub(in crate::app) fn format_tag_reference_input(group_tag: u32, path: &str) -> String {
    format!("{}:{path}", format_group_tag(group_tag))
}

pub(super) fn tag_reference_group_allowed(reference: &TagReferenceData, accepted: &[u32]) -> bool {
    reference
        .group_tag_and_name
        .as_ref()
        .is_none_or(|(group, _)| accepted.contains(group))
}

pub(in crate::app) fn tag_reference_relative_path(
    picked: &Path,
    tags_root: &Path,
) -> Result<PathBuf, String> {
    if let Ok(relative) = picked.strip_prefix(tags_root) {
        return Ok(relative.to_path_buf());
    }
    // The dialog and the kit can spell one folder differently: a verbatim
    // `\\?\` root, other letter case, a symlink or a `..`. Ask the disk
    // whether the file is under the root, keeping the root as given.
    crate::core::source::path_on_root(tags_root, picked)
        .ok()
        .flatten()
        .and_then(|on_root| on_root.strip_prefix(tags_root).ok().map(Path::to_path_buf))
        .ok_or_else(|| "Selected file must be inside the tags folder".to_owned())
}

pub(in crate::app) fn tag_reference_relative_path_with_extension(
    picked: &Path,
    tags_root: &Path,
) -> Result<String, String> {
    let rel = tag_reference_relative_path(picked, tags_root)?;
    if rel.extension().and_then(|ext| ext.to_str()).is_none() {
        return Err("Selected tag file has no extension".to_owned());
    }
    Ok(tag_path::relative_tag_path(&rel))
}

/// A flag label taken as written: no markup read out of it, never advanced.
fn plain_option_meta(label: &str) -> FieldDisplayMeta {
    FieldDisplayMeta {
        label: label.into(),
        unit: None,
        range: None,
        help: None,
        tag_reference_allowed: std::sync::Arc::from(Vec::new()),
        read_only: false,
        advanced: false,
        slider: None,
    }
}

/// What an expert sees for a flags row with no option to show: the mask, and
/// "none set" only when it is zero; set bits that have no names are said to
/// be that, rather than contradicting the mask.
fn unnamed_flags_text(raw: u64) -> String {
    if raw == 0 {
        format!("0x{raw:04X} (none set)")
    } else {
        format!("0x{raw:04X} (bits without names)")
    }
}

pub(in crate::app) fn draw_foundation_flags_row(
    ui: &mut Ui,
    meta: &FieldDisplayMeta,
    raw: u64,
    flag_names: &[(u32, String)],
    field: TagField<'_>,

    _depth: usize,
    path: &str,
    edit: &mut FieldEditContext<'_>,
) {
    let options = match field.options() {
        Some(blam_tags::TagOptions::Flags(options)) => options,
        _ => Vec::new(),
    };
    // An engine option's name is marked up as a field's is; `!` options are
    // listed only in expert mode, as Foundation does. A hidden bit keeps its
    // value. Without options the names are a block-flags field's element
    // labels, which are data, not markup: shown as written.
    let display_flags = if options.is_empty() {
        flag_names
            .iter()
            .map(|(bit, name)| {
                let is_set = 1u64.checked_shl(*bit).is_some_and(|mask| raw & mask != 0);
                (*bit, plain_option_meta(name), is_set)
            })
            .collect::<Vec<_>>()
    } else {
        options
            .iter()
            .map(|option| (option.bit, field_display_meta(option.name), option.is_set))
            .filter(|(_, option, _)| !option.advanced || edit.expert_mode)
            .collect::<Vec<_>>()
    };

    let stacked = stacked_field_row(ui);
    let row_width = ui.available_width();
    let label_height = if stacked { 26.0 } else { 0.0 };
    let panel_width = if stacked { (row_width - FOUNDATION_LABEL_INSET).max(1.0) }
        else { (row_width - FOUNDATION_LABEL_WIDTH - 40.0).clamp(360.0, 760.0) };
    let panel_height = flag_panel_height(display_flags.len(), edit.expert_mode);
    let total_height = panel_height.max(32.0) + label_height;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(row_width, total_height), Sense::hover());

    // The label cell every other row uses (help cue, gutter, hover docs), level
    // with the first flag; the panel starts where other rows' values do.
    let mut label_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_size(
                rect.left_top() + Vec2::new(0.0, 4.0),
                Vec2::new(FOUNDATION_LABEL_WIDTH, 24.0),
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    if stacked {
        foundation_stacked_label_cell(&mut label_ui, &meta.label, meta.help.as_deref());
    } else {
        foundation_label_cell(&mut label_ui, &meta.label, meta.help.as_deref());
    }

    let flags_rect = egui::Rect::from_min_size(
        rect.left_top() + Vec2::new(if stacked { FOUNDATION_LABEL_INSET }
            else { FOUNDATION_LABEL_WIDTH + ui.spacing().item_spacing.x }, label_height),
        Vec2::new(panel_width, panel_height),
    );
    crate::app::ui_kit::read_only_input_scope(ui, !edit.can_edit(meta), |ui| {
        paint_flag_panel(ui, flags_rect);

        if display_flags.is_empty() {
            paint_findable_text(
                ui,
                flags_rect.left_center() + Vec2::new(8.0, 0.0),
                Align2::LEFT_CENTER,
                &if edit.expert_mode { unnamed_flags_text(raw) } else { "No visible flags".to_owned() },
                FontId::proportional(12.5),
                text_dark(),
                FindTargetKind::Value,
            );
        } else {
            let mut next_mask = raw;
            for (index, (bit, option, is_set)) in display_flags.iter().enumerate() {
                let id = ui.make_persistent_id((edit.view_scope, edit.tag_key, path, "flag", *bit));
                let response = draw_flag_option(ui, flags_rect, index, id,
                    &option.label, option.help.as_deref(), *is_set, edit.can_edit(meta));

                if response.clicked()
                    && let Some(bit_mask) = 1u64.checked_shl(*bit) {
                        if *is_set {
                            next_mask &= !bit_mask;
                        } else {
                            next_mask |= bit_mask;
                        }
                        edit.pending.push(PendingFieldEdit {
                            path: path.to_owned(),
                            input: next_mask.to_string(),
                        });
                    }
            }

            if edit.expert_mode {
                paint_findable_text(
                    ui,
                    flags_rect.left_bottom() + Vec2::new(8.0, -5.0),
                    Align2::LEFT_BOTTOM,
                    &format!("0x{raw:04X}"),
                    FontId::proportional(11.5),
                    subtle_dark(),
                    FindTargetKind::Value,
                );
            }
        }

    });
}

#[cfg(test)]
mod tests {
    use crate::core::format::TagNameIndexExt as _;
    use super::*;

    /// A block-flags label is an element's name, so `#` or `!` in it is
    /// part of the name, not field markup.
    #[test]
    fn a_block_flags_label_is_shown_as_written() {
        let meta = plain_option_meta("!weapon #2");
        assert_eq!(&*meta.label, "!weapon #2");
        assert!(!meta.advanced && meta.help.is_none());
    }

    #[test]
    fn a_flags_mask_with_unnamed_bits_does_not_read_none_set() {
        assert_eq!(unnamed_flags_text(0), "0x0000 (none set)");
        assert_eq!(unnamed_flags_text(3), "0x0003 (bits without names)");
    }
    use crate::app::editor::{model_source_dir, sanitize_ref_path};

    #[test]
    fn rejected_reference_draft_is_marked_wrong_tag_type_in_its_field() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let mut sinks = EditSinks::default();
        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "tag");
        edit.editable = true;
        edit.game = Some(GameId::Halo3);
        let mut meta = field_display_meta("bitmap");
        meta.tag_reference_allowed = std::sync::Arc::from(vec![u32::from_be_bytes(*b"bitm")]);
        let draft = edit.buffers.draft_mut("tag|bitmap", "NONE");
        draft.text = "objects\\wrong.model".to_owned();
        draft.changed = true;
        let output = crate::app::run_ui_test(&ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 200.0))),
            ..Default::default()
        }, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                draw_foundation_tag_reference_row(ui, &meta, "NONE", None, None, 0, "bitmap", &mut edit, 320.0);
            });
        });
        assert!(edit.pending.is_empty(), "a mismatched type must not enter the document");
        let commits = edit.buffers.take_uncommitted(DraftFlush::All);
        assert!(commits[0].1.as_ref().is_err_and(|message| message.contains("bitmap")));
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text() == "wrong tag type")),
            "the rejected reference needs a persistent in-field warning");
    }

    #[test]
    fn typing_an_accepted_extension_does_not_flash_another_fourcc_type() {
        for (group, extension) in [(b"hlmt", "model"), (b"scnr", "scenario")] {
            let ctx = egui::Context::default();
            ctx.set_global_style(foundation_style());
            let mut sinks = EditSinks::default();
            let mut edit = FieldEditContext::read_only(&mut sinks, "test", "tag");
            edit.editable = true;
            edit.game = Some(GameId::Halo3);
            let mut meta = field_display_meta("reference");
            meta.tag_reference_allowed = std::sync::Arc::from(vec![u32::from_be_bytes(*group)]);
            let key = "tag|reference".to_owned();
            let id = edit.widget_id(("tag_ref", &key));
            for length in 1..=extension.len() {
                let draft = edit.buffers.draft_mut(&key, "NONE");
                draft.text = format!("objects\\example.{}", &extension[..length]);
                draft.changed = true;
                ctx.memory_mut(|memory| memory.request_focus(id));
                let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                    draw_foundation_tag_reference_row(ui, &meta, "NONE", None, None, 0, "reference", &mut edit, 320.0);
                });
                assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text() == "wrong tag type")), "{extension}, prefix length {length}");
            }
        }
    }

    #[test]
    fn reference_warnings_wait_for_unfinished_typing_but_show_wrong_types_immediately() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let mut sinks = EditSinks::default();
        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "tag");
        edit.editable = true;
        edit.game = Some(GameId::Halo3);
        let mut meta = field_display_meta("bitmap");
        meta.tag_reference_allowed = std::sync::Arc::from(vec![u32::from_be_bytes(*b"bitm")]);
        let key = "tag|bitmap".to_owned();
        let id = edit.widget_id(("tag_ref", &key));
        let frame = |edit: &mut FieldEditContext<'_>, events| {
            crate::app::run_ui_test(&ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 200.0))),
                events, ..Default::default()
            }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_foundation_tag_reference_row(ui, &meta, "NONE", None, None, 0, "bitmap", edit, 320.0);
                });
            })
        };
        let has_warning = |output: &egui::FullOutput, label| output.shapes.iter().any(|shape|
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label));
        frame(&mut edit, Vec::new());
        ctx.memory_mut(|memory| memory.request_focus(id));
        for (text, expected) in [
            ("objects\\partial", None),
            ("objects\\partial.bi", None),
            ("objects\\partial.bitm", None),
            ("objects\\wrong.model", Some("wrong tag type")),
            ("objects\\correct.bitmap", None),
            ("objects\\partial", None),
        ] {
            let draft = edit.buffers.draft_mut(&key, "NONE");
            draft.text = text.to_owned();
            draft.changed = true;
            let output = frame(&mut edit, Vec::new());
            assert_eq!(has_warning(&output, "wrong tag type"), expected == Some("wrong tag type"), "{text}");
            assert!(!has_warning(&output, "invalid reference"), "unfinished typing must stay neutral: {text}");
        }
        ctx.memory_mut(|memory| memory.surrender_focus(id));
        let output = frame(&mut edit, Vec::new());
        assert!(has_warning(&output, "invalid reference"), "leaving invalid text must show a warning");
        // A rejected submit remains marked on refocus until typing resumes.
        edit.buffers.take_uncommitted(DraftFlush::All);
        ctx.memory_mut(|memory| memory.request_focus(id));
        let output = frame(&mut edit, Vec::new());
        assert!(has_warning(&output, "invalid reference"));
        let output = frame(&mut edit, vec![egui::Event::Key {
            key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(!has_warning(&output, "invalid reference"));
        assert_eq!(edit.buffers.draft_mut(&key, "NONE").text, "NONE");
    }

    const SKY: u32 = u32::from_be_bytes(*b"sky ");
    const BITMAP: u32 = u32::from_be_bytes(*b"bitm");

    /// A Halo 2 reference row over a loose tags folder holding a sky and a
    /// bitmap of one name, driven frame by frame as the app drives it.
    struct CompletionRow<'a> {
        ctx: egui::Context,
        edit: FieldEditContext<'a>,
        meta: FieldDisplayMeta,
        key: String,
        id: egui::Id,
        time: f64,
    }

    impl CompletionRow<'_> {
        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            self.time += 1.0 / 60.0;
            let (meta, edit) = (&self.meta, &mut self.edit);
            crate::app::run_ui_test(&self.ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 500.0))),
                time: Some(self.time),
                focused: true,
                events,
                ..Default::default()
            }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_foundation_tag_reference_row(ui, meta, "NONE", None, None, 0, "sky", edit, 320.0);
                });
            })
        }

        /// Focus the box holding `text`, typed (the cursor at its end), and
        /// draw it for two frames: the list paints nothing on the frame it
        /// opens, and takes its keys from the frame after.
        fn type_text(&mut self, text: &str) -> egui::FullOutput {
            let draft = self.edit.buffers.draft_mut(&self.key, "NONE");
            draft.text = text.to_owned();
            draft.changed = true;
            let mut state = egui::TextEdit::load_state(&self.ctx, self.id).unwrap_or_default();
            let end = egui::text::CCursor::new(text.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
            egui::TextEdit::store_state(&self.ctx, self.id, state);
            self.ctx.memory_mut(|memory| memory.request_focus(self.id));
            self.frame(Vec::new());
            self.frame(Vec::new())
        }

        fn press(&mut self, key: egui::Key) -> egui::FullOutput {
            self.frame(vec![egui::Event::Key {
                key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE,
            }])
        }

        /// Slide the pointer onto `pos` over three frames, then press and
        /// release there.
        fn click(&mut self, pos: egui::Pos2) -> egui::FullOutput {
            for step in 1..=3 {
                self.frame(vec![egui::Event::PointerMoved(pos - Vec2::new(0.0, (3 - step) as f32 * 2.0))]);
            }
            for pressed in [true, false] {
                self.frame(vec![egui::Event::PointerButton {
                    pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
                }]);
            }
            self.frame(Vec::new())
        }

        fn text(&mut self) -> String {
            self.edit.buffers.draft_mut(&self.key, "NONE").text.clone()
        }

        fn focused(&self) -> bool {
            self.ctx.memory(|memory| memory.has_focus(self.id))
        }

        /// What a refused commit wrote to the status line.
        fn status(&self) -> &str {
            self.edit.status.as_deref().map_or("", String::as_str)
        }
    }

    /// The picker's cached matches follow the catalog's revision. A rename
    /// changes an entry in place -- the list keeps its address and length, which
    /// the cache used to be keyed on -- and the picker went on listing (and
    /// picking) whatever now sat at the cached index.
    #[test]
    fn the_pickers_matches_follow_an_entry_changed_in_place() {
        let entry = |path: &str| TagEntry {
            key: format!("ce:{path}"),
            group_name: Some("weapon".to_owned()),
            location: TagEntryLocation::LooseFile(path.into()),
            display_path: path.to_owned(),
            group_tag: u32::from_be_bytes(*b"weap"),
        };
        let mut entries = crate::core::source::RevisedEntries::from(vec![
            entry("objects\\w\\pistol.weapon"),
            entry("objects\\w\\rifle.weapon"),
        ]);
        let group_tree = crate::core::source::build_group_tree(&entries);
        let weapons = [u32::from_be_bytes(*b"weap")];
        let mut cache = TagReferencePickerMatches::default();
        let found = |entries: &crate::core::source::RevisedEntries, cache: &mut TagReferencePickerMatches| {
            let catalog = TagReferenceCatalog {
                entries,
                revision: entries.revision(),
                group_tree: &group_tree,
                expert_mode: false,
            };
            tag_reference_picker_matches(catalog, &weapons, "rifle", cache)
                .iter()
                .flat_map(|(_, indices)| indices.iter().map(|&index| entries[index].display_path.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(found(&entries, &mut cache), ["objects\\w\\rifle.weapon"]);
        let (address, length) = (entries.as_ptr(), entries.len());
        entries[1].display_path = "objects\\w\\carbine.weapon".to_owned();
        assert_eq!((entries.as_ptr(), entries.len()), (address, length), "the rename kept the list where it was");
        assert!(found(&entries, &mut cache).is_empty(), "the renamed tag is still listed as a match");
    }

    /// The Campaign Evolved picker draws only the rows in view, finds its
    /// matches once per search, and picks the row clicked.
    #[test]
    fn tag_reference_picker_draws_only_the_rows_in_view() {
        let entry = |path: String, group: &[u8; 4]| TagEntry {
            key: format!("ce:{path}"),
            group_name: path.rsplit_once('.').map(|(_, ext)| ext.to_owned()),
            location: TagEntryLocation::LooseFile(path.clone().into()),
            display_path: path,
            group_tag: u32::from_be_bytes(*group),
        };
        let mut entries: Vec<TagEntry> =
            (0..5000).map(|index| entry(format!("objects\\m\\model_{index:04}.model"), b"hlmt")).collect();
        entries.push(entry("objects\\w\\rifle.weapon".to_owned(), b"weap"));
        let group_tree = crate::core::source::build_group_tree(&entries);
        let catalog = TagReferenceCatalog { entries: &entries, revision: 0, group_tree: &group_tree, expert_mode: false };
        let mut picker = TagReferencePickerState {
            tag_key: "t".to_owned(),
            field_path: "model".to_owned(),
            allowed_groups: vec![u32::from_be_bytes(*b"hlmt")],
            search: String::new(),
            matches: Default::default(),
        };
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let mut time = 0.0;
        let mut frame = |picker: &mut TagReferencePickerState, events: Vec<egui::Event>| {
            time += 1.0 / 60.0;
            let mut picked = None;
            let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 400.0))),
                time: Some(time),
                events,
                ..Default::default()
            }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    picked = draw_tag_reference_catalog_picker_contents(
                        ui,
                        egui::Id::unique("picker"),
                        catalog,
                        picker,
                    );
                });
            });
            (output, picked)
        };
        let texts = |output: &egui::FullOutput| -> Vec<String> {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(shown) => Some(shown.galley.text().to_owned()),
                    _ => None,
                })
                .collect()
        };

        // Closed groups: one heading, and only for the group the field takes.
        let (output, _) = frame(&mut picker, Vec::new());
        let shown = texts(&output);
        assert!(shown.iter().any(|text| text.ends_with("(5000)")), "{shown:?}");
        assert!(!shown.iter().any(|text| text.contains("rifle") || text.contains("model_")), "{shown:?}");
        let key = picker.matches.key.clone();

        // A search opens its groups, drawing just the rows that fit.
        picker.search = "model_1".to_owned();
        let (output, _) = frame(&mut picker, Vec::new());
        let rows: Vec<String> = texts(&output).into_iter().filter(|text| text.contains("model_1")).collect();
        assert!(texts(&output).iter().any(|text| text.ends_with("(1000)")));
        assert!(!rows.is_empty() && rows.len() < 40, "{} rows drawn", rows.len());
        assert_ne!(picker.matches.key, key, "a new search finds afresh");

        // The same search is answered from the kept matches.
        let before = picker.matches.groups[0].1.as_ptr();
        let (output, _) = frame(&mut picker, Vec::new());
        assert_eq!(picker.matches.groups[0].1.as_ptr(), before);

        let at = drawn_at(&output, "objects\\m\\model_1000.model").expect("first match drawn");
        frame(&mut picker, vec![egui::Event::PointerMoved(at)]);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut picker, vec![press(true)]);
        let (_, picked) = frame(&mut picker, vec![press(false)]);
        assert_eq!(picked.as_deref(), Some(entry_reference_input(&entries[1000]).as_str()));
    }

    /// Where `text` is drawn, if it is.
    fn drawn_at(output: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(shown) if shown.galley.text() == text => Some(shown.pos + shown.galley.size() * 0.5),
            _ => None,
        })
    }

    /// Run `test` on a row whose field takes `allowed` (any group if empty),
    /// over a tags folder holding `altis\sky\snow\snow` as a sky and as a
    /// bitmap, `snowflake.bitmap` beside them, and `altis\sky\snowy.sky`.
    fn with_completion_row(name: &str, allowed: &[u32], test: impl FnOnce(&mut CompletionRow<'_>)) {
        let root = std::env::temp_dir().join(format!("baboon-ref-completion-{name}-{}", std::process::id()));
        let snow = root.join("altis").join("sky").join("snow");
        std::fs::create_dir_all(&snow).unwrap();
        for file in ["snow.sky", "snow.bitmap", "snowflake.bitmap"] {
            std::fs::write(snow.join(file), []).unwrap();
        }
        std::fs::write(root.join("altis").join("sky").join("snowy.sky"), []).unwrap();
        let names = crate::core::format::TagNameIndex::load_game(
            &crate::core::bundled::locate_definitions_root(),
            GameId::Halo2,
        )
        .unwrap();
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        egui_extras::install_image_loaders(&ctx);
        let mut status = String::new();
        let mut sinks = EditSinks::default();
        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "tag");
        edit.status = Some(&mut status);
        edit.editable = true;
        edit.game = Some(GameId::Halo2);
        edit.tags_root = Some(&root);
        edit.names = Some(&names);
        let mut meta = field_display_meta("sky");
        meta.tag_reference_allowed = allowed.to_vec().into();
        let key = "tag|sky".to_owned();
        let id = edit.widget_id(("tag_ref", &key));
        let mut row = CompletionRow { ctx, edit, meta, key, id, time: 0.0 };
        row.frame(Vec::new());
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&mut row)));
        drop(row);
        std::fs::remove_dir_all(&root).unwrap();
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
    }

    /// A pasted path without an extension lists the tags of that name the
    /// field takes, and only those; with no group named, every one.
    #[test]
    fn a_pasted_path_lists_the_tags_of_that_name_the_field_takes() {
        for (allowed, listed, not_listed) in [
            (vec![SKY], vec!["snow.sky"], vec!["snow.bitmap", "snowflake.bitmap"]),
            (vec![BITMAP], vec!["snow.bitmap", "snowflake.bitmap"], vec!["snow.sky"]),
            (vec![], vec!["snow.sky", "snow.bitmap", "snowflake.bitmap"], vec![]),
        ] {
            with_completion_row("lists", &allowed, |row| {
                let output = row.type_text(r"altis\sky\snow\snow");
                for label in &listed {
                    assert!(drawn_at(&output, label).is_some(), "{allowed:?} lists {label}");
                }
                for label in &not_listed {
                    assert!(drawn_at(&output, label).is_none(), "{allowed:?} must not list {label}");
                }
                assert!(row.edit.pending.is_empty(), "listing applies nothing");
            });
        }
    }

    /// Nothing is completed by itself: leaving the box with a path that has
    /// no extension applies nothing and warns, even though only one tag
    /// matches it.
    #[test]
    fn an_extensionless_path_is_not_applied_on_leaving_the_box() {
        with_completion_row("blur", &[SKY], |row| {
            let output = row.type_text(r"altis\sky\snow\snow");
            assert!(drawn_at(&output, "snow.sky").is_some(), "the one matching tag is offered");
            row.ctx.memory_mut(|memory| memory.surrender_focus(row.id));
            let output = row.frame(Vec::new());
            assert!(row.edit.pending.is_empty(), "the path was applied without being picked");
            assert!(drawn_at(&output, "invalid reference").is_some());
            assert!(drawn_at(&output, "snow.sky").is_none(), "the list closes with the box");
            assert_eq!(row.text(), r"altis\sky\snow\snow", "the text stays in the box");
        });
    }

    /// Enter picks the highlighted row, which applies the tag it names with
    /// its group.
    #[test]
    fn enter_applies_the_highlighted_tag() {
        with_completion_row("enter", &[SKY], |row| {
            row.type_text(r"altis\sky\snow\snow");
            let output = row.press(egui::Key::Enter);
            let inputs: Vec<_> = row.edit.pending.iter().map(|edit| edit.input.as_str()).collect();
            assert_eq!(inputs, [r"sky:altis\sky\snow\snow"]);
            assert_eq!(row.text(), r"altis\sky\snow\snow.sky");
            assert!(drawn_at(&output, "invalid reference").is_none());
        });
    }

    /// Clicking a row applies its tag, and the click doesn't first commit
    /// the half-typed text by taking focus from the box.
    #[test]
    fn clicking_a_row_applies_its_tag_without_committing_the_typing() {
        with_completion_row("click", &[], |row| {
            let output = row.type_text(r"altis\sky\snow\snow");
            let bitmap = drawn_at(&output, "snow.bitmap").expect("the bitmap is offered");
            row.click(bitmap);
            let inputs: Vec<_> = row.edit.pending.iter().map(|edit| edit.input.as_str()).collect();
            assert_eq!(inputs, [r"bitm:altis\sky\snow\snow"], "only the picked tag is applied");
            assert_eq!(row.text(), r"altis\sky\snow\snow.bitmap");
            assert_eq!(row.status(), "", "the typing was committed (and refused) before the pick");
            assert!(row.focused(), "the click took focus from the box");
        });
        // A click anywhere else does take focus, and commits what is typed.
        with_completion_row("click-elsewhere", &[], |row| {
            row.type_text(r"altis\sky\snow\snow");
            let output = row.click(egui::pos2(900.0, 400.0));
            assert!(!row.focused());
            assert!(row.status().contains("Invalid tag reference"), "{}", row.status());
            assert!(drawn_at(&output, "invalid reference").is_some());
            assert!(row.edit.pending.is_empty());
        });
    }

    /// Focusing a box doesn't cover what is below it: the list waits for the
    /// text to be changed.
    #[test]
    fn the_list_waits_for_the_text_to_change() {
        with_completion_row("unchanged", &[SKY], |row| {
            row.edit.buffers.draft_mut(&row.key, "NONE").text = r"altis\sky\snow\snow".to_owned();
            row.ctx.memory_mut(|memory| memory.request_focus(row.id));
            row.frame(Vec::new());
            let output = row.frame(Vec::new());
            assert!(row.focused());
            assert!(drawn_at(&output, "snow.sky").is_none(), "the list opened on focus alone");
            let output = row.type_text(r"altis\sky\snow\snow");
            assert!(drawn_at(&output, "snow.sky").is_some(), "the list opens once the text changes");
        });
    }

    /// Picking a folder puts it and a separator in the box and typing goes
    /// on there: nothing is applied and the box keeps focus.
    #[test]
    fn picking_a_folder_continues_typing_inside_it() {
        with_completion_row("folder", &[SKY], |row| {
            let output = row.type_text(r"altis\sky\sn");
            assert!(drawn_at(&output, "snowy.sky").is_some());
            row.press(egui::Key::Enter);
            assert_eq!(row.text(), "altis\\sky\\snow\\", "the folder sorts first and is picked");
            assert!(row.edit.pending.is_empty());
            assert!(row.focused());
            // The list closes on the frame a row is picked, and paints
            // nothing on the frame it reopens.
            row.frame(Vec::new());
            let output = row.frame(Vec::new());
            assert!(drawn_at(&output, "snow.sky").is_some(), "the folder's own tags are listed next");
        });
    }

    /// The list opens on the typing itself, and is painted on the next
    /// frame: no further input or repaint is needed for it to show.
    #[test]
    fn typing_opens_the_list_at_once() {
        with_completion_row("typing", &[SKY], |row| {
            row.edit.buffers.draft_mut(&row.key, "NONE").text.clear();
            row.ctx.memory_mut(|memory| memory.request_focus(row.id));
            row.frame(Vec::new());
            row.frame(vec![egui::Event::Text(r"altis\sky\snow\snow".to_owned())]);
            assert_eq!(row.text(), r"altis\sky\snow\snow");
            let output = row.frame(Vec::new());
            assert!(drawn_at(&output, "snow.sky").is_some(), "the list waited a frame to open");
        });
    }

    /// The first Escape only closes the list; the next restores the stored
    /// value, as Escape in the box always has.
    #[test]
    fn escape_closes_the_list_before_it_restores_the_value() {
        with_completion_row("escape", &[SKY], |row| {
            row.type_text(r"altis\sky\snow\snow");
            let output = row.press(egui::Key::Escape);
            assert!(drawn_at(&output, "snow.sky").is_none(), "the list closes");
            assert_eq!(row.text(), r"altis\sky\snow\snow", "the typing is kept");
            assert!(row.focused());
            row.press(egui::Key::Escape);
            assert_eq!(row.text(), "NONE", "the second Escape restores the stored value");
            assert!(row.edit.pending.is_empty());
        });
    }

    #[test]
    fn rejected_reference_draft_keeps_the_previous_reference_when_other_edits_are_saved() {
        use crate::app::loose_fixture::{
            LooseKit, edit_field, group_tag, real_of, reference_of, set_reference,
        };
        let fixture = LooseKit::new("rejected-reference-save", "halo3_mcc");
        let render_model = group_tag("halo3_mcc", "render_model");
        fixture.write_mcc("objects\\example", "model", |tag| {
            set_reference(tag, "render model", render_model, "objects\\previous");
        });
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "objects\\example.model");
        let id = app.model.kits[0].id;
        let draft_key = format!("{key}|render model");
        let draft = app.views[id].edit_buffers.draft_mut(&draft_key, "objects\\previous.render_model");
        draft.text = "objects\\wrong.bitmap".to_owned();
        draft.changed = true;
        draft.keep_commit(|| DraftCommit::new(&key, vec![draft_key.clone()], move |texts| {
            tag_reference_input_ops("render model", texts[0], Some(&[render_model]), None, Some(GameId::Halo3))
        }));
        app.commit_drafts(DraftFlush::All);
        assert!(!app.model.kits[0].parsed_tags[&key].dirty.is_set());
        assert!(app.model.status.contains("render_model"));
        edit_field(&mut app, &key, "disappear distance", "12.5");
        app.save_tag_by_key(&key).expect("other valid changes still save");
        let saved = blam_tags::TagFile::read(fixture.path("objects\\example.model")).unwrap();
        assert_eq!(reference_of(&saved, "render model").as_deref(), Some("objects\\previous"));
        assert_eq!(real_of(&saved, "disappear distance"), Some(12.5));
        let draft = app.views[id].edit_buffers.draft_mut(&draft_key, "objects\\previous.render_model");
        assert_eq!(draft.text, "objects\\wrong.bitmap", "the rejected draft stays visible until corrected or discarded");
    }

    #[test]
    fn missing_reference_status_does_not_shift_row_actions() {
        let root = crate::core::test_kits::unique_temp_dir("reference-error-layout");
        std::fs::create_dir_all(root.join("objects")).unwrap();
        std::fs::write(root.join("objects/present.bitmap"), []).unwrap();
        let mut suffix_positions = Vec::new();
        for name in ["present", "missing"] {
            let ctx = egui::Context::default();
            ctx.set_global_style(foundation_style());
            {
                let mut sinks = EditSinks::default();
                let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
                edit.editable = true;
                edit.tags_root = Some(root.as_path());
                let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 200.0))),
                    ..Default::default()
                }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        draw_foundation_tag_reference_row(ui, &field_display_meta("bitmap"),
                            &format!("objects\\{name}.bitmap"), Some(&(u32::from_be_bytes(*b"bitm"), format!("objects\\{name}"))),
                            None, 0, "bitmap", &mut edit, 320.0);
                    });
                });
                let x = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "tag reference" => Some(text.pos.x),
                    _ => None,
                }).expect("reference row actions were drawn");
                suffix_positions.push(x);
            }
        }
        assert_eq!(suffix_positions[0], suffix_positions[1], "error status must stay inside the field rather than moving its action buttons");
    }

    // Foundation unit tests.

    /// A read-only flags row leaves the cursor below its panel, so the next
    /// field starts under it. Its `read-only` hint was drawn in a scope at the
    /// panel's top, which pulled the cursor back up and laid the next field
    /// over the flags.
    #[test]
    fn read_only_flags_row_keeps_the_next_field_below_it() {
        let tag = blam_tags::TagFile::new(locate_definitions_root().join("halo3_mcc/damage_effect.json")).unwrap();
        let root = tag.root();
        let field = root
            .fields_all()
            .find(|field| field.value().as_ref().and_then(flag_value_parts).is_some_and(|(_, names)| names.len() >= 2)
                || matches!(field.options(), Some(blam_tags::TagOptions::Flags(options)) if options.len() >= 2))
            .expect("a flags field with several options");
        let (raw, names) = field.value().as_ref().and_then(flag_value_parts).unwrap_or_default();
        let mut meta = field_display_meta(field.name());
        meta.read_only = true;
        let ctx = egui::Context::default();
        let mut moved = 0.0;
        crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            super::with_test_edit_context(|edit| {
                let before = ui.cursor().top();
                draw_foundation_flags_row(ui, &meta, raw, &names, field, 0, "flags", edit);
                moved = ui.cursor().top() - before;
            });
        });
        assert!(moved > 50.0, "the cursor moved {moved}px past a flags panel of several rows");
    }

    /// A flags row lines up with every other row: its label where theirs are
    /// painted, its panel where their values start.
    #[test]
    fn flags_row_lines_up_with_other_rows() {
        let tag = blam_tags::TagFile::new(locate_definitions_root().join("halo3_mcc/damage_effect.json")).unwrap();
        let root = tag.root();
        let field = root
            .fields_all()
            .find(|field| matches!(field.options(), Some(blam_tags::TagOptions::Flags(options)) if options.len() >= 2))
            .expect("a flags field with several options");
        let mut meta = field_display_meta(field.name());
        meta.label = std::sync::Arc::from("flagsrow");
        meta.read_only = true;
        let ctx = egui::Context::default();
        let mut value_left = 0.0;
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            ui.horizontal(|ui| {
                foundation_label_cell(ui, "otherrow", None);
                value_left = ui.allocate_exact_size(Vec2::new(100.0, 24.0), Sense::hover()).0.left();
            });
            super::with_test_edit_context(|edit| {
                draw_foundation_flags_row(ui, &meta, 0, &[], field, 1, "flags", edit);
            });
        });
        let mut text_x = std::collections::HashMap::new();
        let mut panels = Vec::new();
        for clipped in &output.shapes {
            match &clipped.shape {
                egui::Shape::Text(text) => {
                    text_x.insert(text.galley.text().to_owned(), text.pos.x);
                }
                egui::Shape::Rect(rect) if rect.rect.height() > 40.0 && rect.fill == foundation_input().gamma_multiply(0.5) => panels.push(rect.rect.left()),
                _ => {}
            }
        }
        assert_eq!(text_x.get("flagsrow"), text_x.get("otherrow"), "labels: {text_x:?}");
        assert!(text_x.contains_key("flagsrow"));
        assert_eq!(panels.first().copied(), Some(value_left), "panel left vs value left");
    }

    /// An option's name is marked up as a field's is. CE's weapon flags showed
    /// `prevents crouching*#NOT YET BACKPORTED from H3` and `unused0!` as written;
    /// Foundation shows `prevents crouching`, and lists `!` options only in
    /// expert mode.
    #[test]
    fn flags_row_shows_option_names_as_foundation_does() {
        let tag = blam_tags::TagFile::new(locate_definitions_root().join("haloce_mcc/weapon.json")).unwrap();
        let root = tag.root();
        let field = root
            .fields_all()
            .find(|field| {
                matches!(field.options(), Some(blam_tags::TagOptions::Flags(options))
                    if options.iter().any(|option| option.name.contains('#'))
                        && options.iter().any(|option| option.name.contains('!')))
            })
            .expect("the CE weapon flags, with `#` and `!` options");
        let meta = field_display_meta(field.name());
        let painted = |expert_mode: bool| {
            let ctx = egui::Context::default();
            let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                super::with_test_edit_context(|edit| {
                    edit.expert_mode = expert_mode;
                    draw_foundation_flags_row(ui, &meta, 0, &[], field, 0, "flags", edit);
                });
            });
            output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };

        let normal = painted(false);
        assert!(normal.iter().any(|text| text == "prevents crouching"), "{normal:?}");
        assert!(normal.iter().all(|text| !text.contains(['#', '!', '*'])), "{normal:?}");
        assert!(!normal.iter().any(|text| text == "unused0"), "{normal:?}");

        assert!(normal.iter().all(|text| !text.starts_with("0x")), "normal mode hides raw flag values: {normal:?}");

        let expert = painted(true);
        assert!(expert.iter().any(|text| text.starts_with("0x")), "expert mode retains raw flag values: {expert:?}");
        assert!(expert.iter().any(|text| text == "unused0"), "{expert:?}");
        assert!(expert.len() > normal.len(), "expert mode lists the `!` options too");
    }

    #[test]
    fn ce_collision_geometry_reference_uses_loaded_game_extension() {
        let definitions_root = locate_definitions_root();
        let ce_names = TagNameIndex::load_game(&definitions_root, GameId::HaloCe).unwrap();
        let h3_names = TagNameIndex::load_game(&definitions_root, GameId::Halo3).unwrap();
        let coll = parse_group_tag("coll").unwrap();
        let root = std::env::temp_dir().join(format!(
            "baboon_ce_collision_reference_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("weapons").join("assault rifle")).unwrap();
        let rel = "weapons\\assault rifle\\assault rifle";
        std::fs::write(
            root.join("weapons")
                .join("assault rifle")
                .join("assault rifle.model_collision_geometry"),
            [],
        )
        .unwrap();

        assert!(!reference_target_missing(
            Some(&ce_names),
            Some(&root),
            coll,
            rel
        ));
        assert!(reference_target_missing(
            Some(&h3_names),
            Some(&root),
            coll,
            rel
        ));
        assert!(reference_target_missing(None, Some(&root), coll, rel));
        std::fs::write(
            root.join("weapons")
                .join("assault rifle")
                .join("assault rifle.collision_model"),
            [],
        )
        .unwrap();
        assert!(!reference_target_missing(
            Some(&h3_names),
            Some(&root),
            coll,
            rel
        ));

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A reference row's "missing on disk" check is answered from memory for a
    /// second, not by a stat every frame, and still notices a file
    /// that disappears once that interval has passed.
    #[test]
    fn reference_rows_recheck_their_target_every_second() {
        let root = std::env::temp_dir().join(format!(
            "baboon-ref-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("objects")).unwrap();
        let file = root.join("objects/crate.bitmap");
        std::fs::write(&file, []).unwrap();
        let bitmap = u32::from_be_bytes(*b"bitm");
        let ctx = egui::Context::default();
        let check_at = |time: f64| {
            let mut missing = None;
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        missing = Some(reference_target_missing_cached(
                            ui,
                            None,
                            Some(&root),
                            bitmap,
                            "objects\\crate",
                        ));
                    });
                },
            );
            missing.unwrap()
        };

        assert!(!check_at(10.0));
        std::fs::remove_file(&file).unwrap();
        let within = check_at(10.5);
        let after = check_at(11.5);

        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            !within,
            "within the interval the remembered answer stands (no stat)"
        );
        assert!(after, "after it, the missing file is noticed");
    }

    /// Clear queues an edit only when a reference is stored; a draft alone is
    /// discarded, and nothing is written for an empty reference.
    #[test]
    fn reference_clear_only_queues_an_edit_for_a_stored_reference() {
        for (value, draft_text, has_reference) in [
            ("", None, false),
            ("NONE", None, false),
            ("  none  ", None, false),
            ("NONE", Some("mode:objects/draft"), false),
            ("mode:objects/test", None, true),
        ] {
            let ctx = egui::Context::default();
            ctx.set_fonts(foundation_fonts());
            ctx.set_global_style(foundation_style());
            with_test_edit_context(|edit| {
                let path = "model";
                if let Some(text) = draft_text {
                    let draft = edit.buffers.draft_mut(&format!("{}|{path}", edit.tag_key), value);
                    draft.text = text.to_owned();
                    draft.changed = true;
                }
                let frame = |events, edit: &mut FieldEditContext<'_>| {
                    crate::app::run_ui_test(&ctx, egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 200.0))),
                        events, ..Default::default()
                    }, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            draw_foundation_tag_reference_row(
                                ui, &field_display_meta(path), value,
                                has_reference.then(|| (u32::from_be_bytes(*b"mode"), "objects/test".to_owned())).as_ref(),
                                None, 0, path, edit, 300.0,
                            );
                        });
                    })
                };
                let output = frame(Vec::new(), edit);
                let suffix = output.shapes.iter().find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(shape) if shape.galley.text() == "tag reference" => Some(shape),
                    _ => None,
                }).expect("reference row suffix");
                // Clear is the square button immediately before the suffix.
                let pos = egui::pos2(
                    suffix.pos.x - ctx.global_style().spacing.item_spacing.x - ICON_BUTTON_SIZE.x * 0.5,
                    suffix.pos.y + suffix.galley.size().y * 0.5,
                );
                let pointer = |pressed| egui::Event::PointerButton {
                    pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
                };
                frame(vec![egui::Event::PointerMoved(pos), pointer(true)], edit);
                frame(vec![pointer(false)], edit);
                frame(Vec::new(), edit);
                assert_eq!(edit.pending.len(), usize::from(has_reference), "value {value:?}, draft {draft_text:?}");
                if has_reference {
                    assert_eq!(edit.pending[0].input, "NONE");
                }
                if draft_text.is_some() {
                    let draft = edit.buffers.draft_mut(&format!("{}|{path}", edit.tag_key), value);
                    assert!(!draft.changed);
                    assert!(draft.text.is_empty() || draft.text.eq_ignore_ascii_case("none"));
                }
            });
        }
    }

    #[test]
    fn tag_reference_picker_paths_must_be_under_tags_root() {
        let tags_root = PathBuf::from("tags");
        let picked = tags_root
            .join("objects")
            .join("characters")
            .join("brute")
            .join("bitmaps")
            .join("mask.bitmap");

        assert_eq!(
            tag_reference_relative_path_with_extension(&picked, &tags_root).unwrap(),
            r"objects\characters\brute\bitmaps\mask.bitmap"
        );

        let outside = PathBuf::from("data")
            .join("objects")
            .join("characters")
            .join("brute")
            .join("bitmaps")
            .join("mask.tif");
        assert_eq!(
            tag_reference_relative_path_with_extension(&outside, &tags_root).unwrap_err(),
            "Selected file must be inside the tags folder"
        );
    }

    #[test]
    fn a_picked_tag_under_a_root_spelled_another_way_is_accepted() {
        let directory = std::env::temp_dir().join(format!("baboon-tag-picker-{}", uuid::Uuid::new_v4()));
        let folder = directory.join("tags").join("objects");
        std::fs::create_dir_all(&folder).unwrap();
        let picked = folder.join("thing.weapon");
        std::fs::write(&picked, b"").unwrap();
        // The same folder, reached through a `..`: no plain prefix of the pick.
        let tags_root = directory.join("tags").join("objects").join("..");
        let result = tag_reference_relative_path_with_extension(&picked, &tags_root);
        let _ = std::fs::remove_dir_all(&directory);
        assert_eq!(result.unwrap(), r"objects\thing.weapon");
    }

    #[test]
    fn bitmap_hover_resolves_a_loaded_entry_from_reference_text() {
        let bitmap_group = parse_group_tag("bitm").unwrap();
        let entry = TagEntry {
            key: "bitmap-key".to_owned(),
            display_path: "ui\\hud\\scope.bitmap".to_owned(),
            group_tag: bitmap_group,
            group_name: Some("bitmap".to_owned()),
            location: TagEntryLocation::LooseFile(PathBuf::from("tags/ui/hud/scope.bitmap")),
        };

        let resolved = bitmap_reference_hover_entry(
            Some(std::slice::from_ref(&entry)),
            None,
            None,
            r"ui\hud\scope.bitmap",
            None,
        )
        .unwrap();

        assert_eq!(resolved.key, entry.key);
    }

    #[test]
    fn bitmap_hover_synthesizes_an_unvisited_loose_entry() {
        let root = PathBuf::from("tags");
        let resolved =
            bitmap_reference_hover_entry(None, Some(&root), None, r"ui\hud\scope.bitmap", None)
                .unwrap();

        assert_eq!(resolved.display_path, "ui\\hud\\scope.bitmap");
        assert!(matches!(
            resolved.location,
            TagEntryLocation::LooseFile(path) if path == root.join("ui").join("hud").join("scope.bitmap")
        ));
    }

    /// A reference in another letter case resolves to the key the folder
    /// scan gives the file, so its thumbnail is cached once.
    #[test]
    fn bitmap_hover_takes_the_scans_key_for_a_reference_in_another_case() {
        let kit = crate::app::loose_fixture::LooseKit::new("bitmap-hover-case", "halo3_mcc");
        kit.write_mcc(r"ui\Hud\Scope", "bitmap", |_| {});
        if !kit.root.join("ui").join("hud").join("scope.bitmap").exists() {
            eprintln!("skip: this file system tells letter case apart, so the reference names no file");
            return;
        }
        let names = kit.names();
        let resolved = bitmap_reference_hover_entry(None, Some(&kit.root), Some(&names), r"ui\hud\scope.bitmap", None)
            .unwrap();
        assert_eq!(resolved.key, kit.key(r"ui\Hud\Scope.bitmap"));
    }

    #[test]
    fn non_bitmap_references_do_not_request_bitmap_hovers() {
        assert!(
            bitmap_reference_hover_entry(
                None,
                Some(Path::new("tags")),
                None,
                r"ui\hud\scope.shader",
                None,
            )
            .is_none()
        );
    }

    #[test]
    fn tag_reference_group_validator_allows_none_and_matching_group() {
        let render_model = parse_group_tag("mode").unwrap();
        let collision_model = parse_group_tag("coll").unwrap();
        let empty = TagReferenceData {
            group_tag_and_name: None,
        };
        let matching = TagReferenceData {
            group_tag_and_name: Some((render_model, r"objects\foo\foo".to_owned())),
        };
        let mismatched = TagReferenceData {
            group_tag_and_name: Some((collision_model, r"objects\foo\foo".to_owned())),
        };

        assert!(tag_reference_group_allowed(&empty, &[render_model]));
        assert!(tag_reference_group_allowed(&matching, &[render_model]));
        assert!(!tag_reference_group_allowed(&mismatched, &[render_model]));
    }

    #[test]
    fn empty_schema_constrained_reference_keeps_its_required_group() {
        let structure_design = parse_group_tag("sddt").unwrap();
        let meta = FieldDisplayMeta {
            label: std::sync::Arc::from("structure design"),
            unit: None,
            range: None,
            help: None,
            tag_reference_allowed: std::sync::Arc::from(vec![structure_design]),
            read_only: false,
            advanced: false,
            slider: None,
        };

        assert_eq!(
            tag_reference_accepted_groups(&meta, &GroupHierarchy::default()),
            Some(vec![structure_design])
        );
    }

    /// The schema decides what a reference takes: an `object` field takes
    /// every object type, and a field whose schema lists no group takes any,
    /// as in the tool. The group it points at now has no say: it once
    /// narrowed a list-less Halo CE shader reference to its current type.
    #[test]
    fn the_schema_decides_the_accepted_groups() {
        let hierarchy = group_hierarchy(Some(&locate_definitions_root()), Some(GameId::HaloReach));
        let object = parse_group_tag("obje").unwrap();
        let meta = |allowed| FieldDisplayMeta {
            label: std::sync::Arc::from("object"),
            unit: None,
            range: None,
            help: None,
            tag_reference_allowed: std::sync::Arc::from(allowed),
            read_only: false,
            advanced: false,
            slider: None,
        };
        let accepted = tag_reference_accepted_groups(&meta(vec![object]), &hierarchy).unwrap();
        for group in ["scen", "weap"] {
            assert!(accepted.contains(&parse_group_tag(group).unwrap()), "{group}");
        }
        assert_eq!(tag_reference_accepted_groups(&meta(Vec::new()), &hierarchy), None);
    }

    /// A Halo CE model's shader reference allows `shader`, as tool.exe
    /// declares it, and so takes every shader type: changing a shader_model
    /// to a shader_environment needs no clearing first. The definitions
    /// carried no groups for any Halo CE or Halo 2 reference before.
    #[test]
    fn a_halo_ce_model_shader_takes_every_shader_type() {
        let definitions_root = locate_definitions_root();
        let hierarchy = group_hierarchy(Some(&definitions_root), Some(GameId::HaloCe));
        let docs =
            crate::app::help::field_docs::build_def_docs(&definitions_root, GameId::HaloCe, "gbxmodel");
        let allowed: std::sync::Arc<[u32]> = docs
            .all_entries()
            .find_map(|entry| match entry {
                DefEntry::Field {
                    clean_name,
                    tag_reference_allowed,
                    ..
                } if clean_name == "shader" => Some(tag_reference_allowed.clone()),
                _ => None,
            })
            .expect("no shader field in gbxmodel");
        assert_eq!(&allowed[..], [parse_group_tag("shdr").unwrap()]);
        let meta = FieldDisplayMeta {
            label: std::sync::Arc::from("shader"),
            unit: None,
            range: None,
            help: None,
            tag_reference_allowed: allowed,
            read_only: false,
            advanced: false,
            slider: None,
        };
        let accepted = tag_reference_accepted_groups(&meta, &hierarchy).unwrap();
        for group in ["shdr", "soso", "senv", "schi", "swat"] {
            assert!(accepted.contains(&parse_group_tag(group).unwrap()), "{group}");
        }
        assert!(!accepted.contains(&parse_group_tag("bitm").unwrap()));
    }

    /// Issue #46: Reach's multiplayer object type list `object` field allows
    /// `object`, and must take every object type — a `.weapon` picked in the
    /// browse dialog, a typed `weap:` reference — while still refusing what
    /// is not an object.
    #[test]
    fn an_object_reference_takes_every_object_type() {
        let definitions_root = locate_definitions_root();
        let names = TagNameIndex::load_game(&definitions_root, GameId::HaloReach).unwrap();
        let hierarchy = group_hierarchy(Some(&definitions_root), Some(GameId::HaloReach));
        let docs = crate::app::help::field_docs::build_def_docs(
            &definitions_root,
            GameId::HaloReach,
            "multiplayer_object_type_list",
        );
        let allowed: std::sync::Arc<[u32]> = docs
            .all_entries()
            .find_map(|entry| match entry {
                DefEntry::Field {
                    clean_name,
                    tag_reference_allowed,
                    ..
                } if clean_name == "object" => Some(tag_reference_allowed.clone()),
                _ => None,
            })
            .expect("no object field in the multiplayer object type list");
        assert_eq!(&allowed[..], [parse_group_tag("obje").unwrap()]);
        let meta = FieldDisplayMeta {
            label: std::sync::Arc::from("object"),
            unit: None,
            range: None,
            help: None,
            tag_reference_allowed: allowed,
            read_only: false,
            advanced: false,
            slider: None,
        };
        let accepted = tag_reference_accepted_groups(&meta, &hierarchy).unwrap();
        for (extension, group) in [
            ("biped", "bipd"),
            ("weapon", "weap"),
            ("scenery", "scen"),
            ("vehicle", "vehi"),
        ] {
            assert_eq!(
                tag_reference_group_for_extension(
                    extension,
                    Some(&accepted),
                    Some(&names),
                    Some(&definitions_root),
                    Some(crate::core::game::GameId::HaloReach),
                ),
                Ok(parse_group_tag(group).unwrap()),
                "{extension}"
            );
        }
        // The browse dialog filters on all of them, under the schema's name.
        let (filter_name, extensions) =
            tag_reference_dialog_filter(Some(&accepted), Some(&names)).unwrap();
        assert_eq!(filter_name, "object");
        for extension in [
            "biped",
            "weapon",
            "scenery",
            "vehicle",
            "equipment",
            "crate",
        ] {
            assert!(
                extensions.iter().any(|e| e == extension),
                "the dialog hides .{extension}"
            );
        }
        assert!(!extensions.iter().any(|e| e == "bitmap"));
        let refused = tag_reference_group_for_extension(
            "bitmap",
            Some(&accepted),
            Some(&names),
            Some(&definitions_root),
            Some(crate::core::game::GameId::HaloReach),
        );
        assert!(
            refused
                .as_ref()
                .is_err_and(|message| message.starts_with("Selected tag must be a object (")),
            "{refused:?}"
        );

        let mut pending = Vec::new();
        commit_tag_reference_input(
            &mut pending,
            None,
            "object types[0]/object",
            "weap:objects\\weapons\\rifle\\assault_rifle\\assault_rifle",
            Some(&accepted),
            Some(&names),
            Some(GameId::HaloReach),
        );
        assert_eq!(pending.len(), 1, "a typed weapon reference was refused");
    }

    /// The catalog picker offers what the schema allows, or every group when
    /// it allows none: the group the reference points at now has no say.
    #[test]
    fn catalog_picker_offers_the_schema_groups_or_any() {
        let animation = parse_group_tag("jmad").unwrap();
        let biped = parse_group_tag("bipd").unwrap();
        let vehicle = parse_group_tag("vehi").unwrap();
        let weapon = parse_group_tag("weap").unwrap();

        assert!(tag_reference_picker_group_allowed(&[animation], animation, false));
        assert!(!tag_reference_picker_group_allowed(&[animation], weapon, false));
        assert!(tag_reference_picker_group_allowed(&[biped, vehicle], vehicle, false));
        assert!(!tag_reference_picker_group_allowed(&[biped, vehicle], weapon, false));
        assert!(tag_reference_picker_group_allowed(&[], animation, false));
        assert!(tag_reference_picker_group_allowed(&[], weapon, false));
        assert!(tag_reference_picker_group_allowed(&[animation], weapon, true));
    }

    #[test]
    fn catalog_picker_searches_names_and_groups_not_parent_folders() {
        let model = parse_group_tag("mode").unwrap();
        let weapon = parse_group_tag("weap").unwrap();
        let parent_only = TagEntry {
            key: "ublock:model".to_owned(),
            display_path: "objects\\characters\\elite\\garbage\\hg_arm.render_model".to_owned(),
            group_tag: model,
            group_name: Some("render_model".to_owned()),
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: "Tags/objects/characters/elite/garbage/hg_arm-render_model.ubulk"
                    .to_owned(),
            },
        };
        let rifle = TagEntry {
            key: "ublock:weapon".to_owned(),
            display_path: "objects\\weapons\\rifle\\battle_rifle.weapon".to_owned(),
            group_tag: weapon,
            group_name: Some("weapon".to_owned()),
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: "Tags/objects/weapons/rifle/battle_rifle-weapon.ubulk".to_owned(),
            },
        };

        assert!(!tag_reference_catalog_entry_matches(&parent_only, "elite"));
        assert!(tag_reference_catalog_entry_matches(&rifle, "rifle"));
        assert!(tag_reference_catalog_entry_matches(&rifle, "weapon"));
        assert!(tag_reference_catalog_entry_matches(&rifle, "WEAP"));
    }

    #[test]
    fn catalog_picker_is_exposed_only_for_iostore_sources() {
        let container_source = LoadedSourceData {
            label: "Campaign Evolved".to_owned(),
            source: TagSource::IoStoreContainerSet {
                root: PathBuf::from("C:/CampaignEvolved/Content/Paks"),
                containers: Vec::new(),
                index: std::sync::Arc::new(crate::core::source::ContainerTagIndex::default()),
                packages: std::sync::Arc::new(crate::core::source::ContainerPackageIndex::default()),
                shipped: std::sync::Arc::new(crate::core::source::ShippedTagIndex::default()),
            },
            names: TagNameIndex::default(),
            game: Some(GameId::CampaignEvolved),
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        };
        let catalog = tag_reference_catalog_for_source(&container_source, true)
            .expect("container source should expose a catalog");
        assert!(catalog.expert_mode);

        let loose_source = LoadedSourceData {
            label: "H3EK".to_owned(),
            source: TagSource::LooseFolder {
                root: PathBuf::from("C:/H3EK/tags"),
                game: Some(GameId::Halo3),
                definitions_root: PathBuf::from("C:/H3EK/definitions"),
            },
            names: TagNameIndex::default(),
            game: Some(GameId::Halo3),
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        };
        assert!(tag_reference_catalog_for_source(&loose_source, true).is_none());
    }

    #[test]
    fn picker_resolves_structure_design_from_loaded_game_definitions() {
        let definitions_root = locate_definitions_root();
        for game in ["halo3_mcc", "halo3odst_mcc", "haloreach_mcc", "halo4_mcc"] {
            let names = TagNameIndex::load_game(&definitions_root, GameId::from_id(game).unwrap()).unwrap();
            let structure_design = parse_group_tag("sddt").unwrap();
            assert_eq!(
                tag_reference_group_for_extension(
                    "structure_design",
                    Some(&[structure_design]),
                    Some(&names),
                    Some(&definitions_root),
                    GameId::from_id(game),
                )
                .unwrap(),
                structure_design,
                "{game}"
            );
        }
    }

    #[test]
    fn tag_reference_value_icon_prefers_typed_or_committed_group() {
        let render_model = parse_group_tag("mode").unwrap();
        let collision_model = parse_group_tag("coll").unwrap();
        let biped = parse_group_tag("bipd").unwrap();
        let vehicle = parse_group_tag("vehi").unwrap();
        let bitmap = parse_group_tag("bitm").unwrap();
        let target = (collision_model, r"objects\foo\foo".to_owned());
        let meta = |allowed| FieldDisplayMeta {
            label: std::sync::Arc::from("reference"),
            unit: None,
            range: None,
            help: None,
            tag_reference_allowed: std::sync::Arc::from(allowed),
            read_only: false,
            advanced: false,
            slider: None,
        };

        assert_eq!(
            tag_reference_value_icon_group(
                &meta(vec![render_model]),
                Some(&target),
                r"objects\foo\foo.bitmap",
                Some(GameId::Halo3)
            ),
            Some(bitmap)
        );
        assert_eq!(
            tag_reference_value_icon_group(
                &meta(vec![render_model]),
                Some(&target),
                r"objects\foo\foo",
                Some(GameId::Halo3)
            ),
            Some(collision_model)
        );
        assert_eq!(
            tag_reference_value_icon_group(&meta(vec![render_model]), None, "NONE", None),
            Some(render_model)
        );
        assert_eq!(
            tag_reference_value_icon_group(&meta(vec![biped, vehicle]), None, "NONE", None),
            None
        );
    }

    /// A typed `path.extension` reference names the group the tag's game
    /// gives that extension, not whichever game's was loaded first: `.shader`
    /// is Halo CE's `shdr`, Halo 2's `shad` and Reach's `rmsh`.
    #[test]
    fn a_typed_reference_takes_its_group_from_the_tags_game() {
        let typed = r"levels\a\shaders\floor.shader";
        for (game, group) in [
            (GameId::HaloCe, "shdr"),
            (GameId::Halo2, "shad"),
            (GameId::HaloReach, "rmsh"),
        ] {
            assert_eq!(
                tag_reference_input_in_game(typed, Some(game)),
                format!(r"{group}:levels\a\shaders\floor"),
                "{game:?}"
            );
        }
        assert_eq!(
            tag_reference_input_in_game(r"a\b.model", Some(GameId::HaloCe)),
            r"mode:a\b"
        );
        assert_eq!(
            tag_reference_input_in_game(r"a\b.model", Some(GameId::HaloReach)),
            r"hlmt:a\b"
        );
        // Typed `/` is a separator, and a dot in a folder is not an extension.
        assert_eq!(
            tag_reference_input_in_game("a.weapon/b.model", Some(GameId::HaloReach)),
            r"hlmt:a.weapon\b"
        );
        // Already naming its group, empty, none, no such group, or no
        // extension in the name: as typed.
        for input in [r"weap:a\b", "", "NONE", r"a\b.not_a_group", r"a.model\b"] {
            assert_eq!(
                tag_reference_input_in_game(input, Some(GameId::HaloCe)),
                input
            );
        }

        // A Halo CE field that takes shaders takes a typed `.shader`.
        let shader = u32::from_be_bytes(*b"shdr");
        let ops =
            tag_reference_input_ops("shader", typed, Some(&[shader]), None, Some(GameId::HaloCe))
                .expect("a typed Halo CE shader reference is a shader");
        assert_eq!(ops.pending.len(), 1);
        assert_eq!(ops.pending[0].input, r"shdr:levels\a\shaders\floor");
    }

    #[test]
    fn a_later_reference_commit_names_the_groups_it_was_given() {
        let collision = u32::from_be_bytes(*b"coll");
        let Err(refused) = checked_reference_ops("collision", r"a\b.bitmap", Some(&[collision]), Some(GameId::HaloCe), |_| "model_collision_geometry".to_owned()) else {
            panic!("a bitmap is not a collision model");
        };
        assert_eq!(refused, "Reference must be a model_collision_geometry tag");
    }

    #[test]
    fn tag_ref_path_helpers() {
        // Null terminator stripped so the ref resolves on disk.
        assert_eq!(
            sanitize_ref_path("objects\\characters\\masterchief\\masterchief\u{0}"),
            "objects\\characters\\masterchief\\masterchief"
        );
        // tool source dir is the parent of the tag path.
        assert_eq!(
            model_source_dir("objects\\characters\\masterchief\\masterchief"),
            "objects\\characters\\masterchief"
        );
        assert_eq!(model_source_dir("solo"), "solo");
    }
}
