//! Struct, block, array, inheritance, and container presentation.

use super::*;

#[cfg(test)]
#[path = "block_index_lookup_coverage.rs"]
mod block_index_lookup_coverage;

pub(in crate::app) fn draw_struct_fields(
    ui: &mut Ui,
    tag_struct: TagStruct<'_>,
    names: &TagNameIndex,
    depth: usize,
    expert_mode: bool,
    path_prefix: &str,
    edit: &mut FieldEditContext<'_>,
) {
    let scope = FieldScope { names, depth, expert_mode, path_prefix };
    let title = if depth == 0 {
        let cleaned = clean_field_name(tag_struct.name());
        if clean_field_key(&cleaned) == "model" {
            cleaned.to_ascii_uppercase()
        } else {
            format!("Group {}", cleaned.to_ascii_uppercase())
        }
    } else {
        clean_field_name(tag_struct.name())
    };
    let group_default_open = edit.default_open(depth <= 1);
    let open_override = edit.resolve_open(path_prefix, group_default_open);
    draw_foundation_group(
        ui,
        &title,
        // Index-stripped so the struct's open state survives paging through a
        // parent block/array's element indices (see `strip_node_indices`).
        ("struct", strip_node_indices(path_prefix), depth),
        depth,
        // The Nested containers preference's default, as every other
        // container starts from.
        group_default_open,
        open_override,
        |ui| {
            draw_fields_with_docs(
                ui,
                &tag_struct,
                scope,
                edit,
                None,
            );
        },
    );
}

pub(in crate::app) fn draw_inherited_object_fields(
    ui: &mut Ui,
    tag_struct: TagStruct<'_>,
    names: &TagNameIndex,
    expert_mode: bool,
    edit: &mut FieldEditContext<'_>,
) {
    let chain = inherited_struct_chain(tag_struct);
    if chain.len() <= 1 {
        draw_struct_fields(ui, tag_struct, names, 0, expert_mode, "", edit);
        return;
    }

    for (struct_value, path_prefix) in chain.iter().rev() {
        let title = clean_field_name(struct_value.name()).to_ascii_uppercase();
        let inherited_default_open = edit.default_open(true);
        let open_override = edit.resolve_open(path_prefix, inherited_default_open);
        draw_foundation_group(
            ui,
            &title,
            ("inherited_struct", strip_node_indices(path_prefix)),
            0,
            inherited_default_open,
            open_override,
            |ui| {
                let parent_field = inherited_parent_field_name(*struct_value);
                draw_fields_with_docs(
                    ui,
                    struct_value,
                    FieldScope { names, depth: 0, expert_mode, path_prefix },
                    edit,
                    parent_field,
                );
            },
        );
    }
}

pub(in crate::app) fn inherited_struct_chain(
    tag_struct: TagStruct<'_>,
) -> Vec<(TagStruct<'_>, String)> {
    let mut chain = vec![(tag_struct, String::new())];
    let mut current = tag_struct;
    let mut path_prefix = String::new();
    while let Some(parent_field) = inherited_parent_field(current) {
        let Some(parent_struct) = parent_field.as_struct() else {
            break;
        };
        path_prefix = append_field_path(&path_prefix, parent_field.clean_name().as_ref());
        chain.push((parent_struct, path_prefix.clone()));
        current = parent_struct;
    }
    chain
}

pub(in crate::app) fn inherited_parent_field_name(tag_struct: TagStruct<'_>) -> Option<&str> {
    inherited_parent_field(tag_struct).map(|field| field.name())
}

pub(in crate::app) fn inherited_parent_field(tag_struct: TagStruct<'_>) -> Option<TagField<'_>> {
    tag_struct
        .fields()
        .find(|field| field.as_struct().is_some() && is_inherited_parent_name(field.name()))
}

pub(in crate::app) fn is_inherited_parent_name(name: &str) -> bool {
    matches!(
        clean_field_key(name).as_str(),
        "object"
            | "unit"
            | "item"
            | "device"
            | "device machine"
            | "device control"
            | "device light fixture"
    )
}

/// Render a struct's fields, overlaying the JSON-definition docs: inject
/// explanation rows at their authored positions and attach each field's
/// help/units (recovered from the definition, since shipped tags strip them).
/// `skip_field` omits one field by name (used to hide an inherited parent).
pub(in crate::app) fn draw_fields_with_docs(
    ui: &mut Ui,
    tag_struct: &TagStruct<'_>,
    scope: FieldScope<'_>,
    edit: &mut FieldEditContext<'_>,
    skip_field: Option<&str>,
) {
    if super::hud_layout::draw_hud_struct(ui, *tag_struct, scope, edit) {
        return;
    }
    draw_fields_with_docs_inner(ui, tag_struct, scope, edit, skip_field, None);
}

/// Render original field ordinals with their definition metadata. A custom
/// presentation owns the section documentation, so it is not injected again.
pub(super) fn draw_selected_fields(
    ui: &mut Ui, tag_struct: &TagStruct<'_>, scope: FieldScope<'_>, edit: &mut FieldEditContext<'_>,
    ordinals: &[usize],
) {
    draw_fields_with_docs_inner(ui, tag_struct, scope, edit, None, Some(ordinals));
}

/// One row of a struct's fields in drawing order: a field with the metadata
/// its definition gives it, an explanation, or a section holding rows.
enum PlannedRow<'t> {
    Field(TagField<'t>, Option<FieldDisplayMeta>),
    /// The index of a [`DefEntry::Explanation`].
    Explanation(usize),
    /// The index of a [`DefEntry::SectionStart`], and what it holds.
    Section(usize, Vec<PlannedRow<'t>>),
}

/// Lay a struct's fields out against its definition entries: each field
/// takes its entry's help, units and flags, and the explanations and
/// sections the definition puts between fields go where it puts them.
fn plan_rows<'t>(
    tag_struct: &TagStruct<'t>, entries: &[DefEntry], skip_field: Option<&str>,
    selected: Option<&[usize]>,
) -> Vec<PlannedRow<'t>> {
    // A custom presentation (`selected`) owns its section documentation.
    let documented = selected.is_none();
    let mut top = Vec::new();
    // Sections still open, innermost last: each start entry and its rows.
    let mut open: Vec<(usize, Vec<PlannedRow<'t>>)> = Vec::new();
    fn push<'t>(top: &mut Vec<PlannedRow<'t>>, open: &mut [(usize, Vec<PlannedRow<'t>>)], row: PlannedRow<'t>) {
        match open.last_mut() {
            Some((_, rows)) => rows.push(row),
            None => top.push(row),
        }
    }
    let take_entries = |top: &mut Vec<PlannedRow<'t>>,
                            open: &mut Vec<(usize, Vec<PlannedRow<'t>>)>,
                            range: std::ops::Range<usize>| {
        if !documented {
            return;
        }
        for index in range {
            match &entries[index] {
                DefEntry::Explanation { .. } => push(top, open, PlannedRow::Explanation(index)),
                DefEntry::SectionStart { .. } => open.push((index, Vec::new())),
                // An end with no start is a definition's slip, and ignored.
                DefEntry::SectionEnd => {
                    if let Some((start, rows)) = open.pop() {
                        push(top, open, PlannedRow::Section(start, rows));
                    }
                }
                DefEntry::Field { .. } => {}
            }
        }
    };
    let mut cursor = 0usize;
    for field in tag_struct.fields_all() {
        if skip_field == Some(field.name()) {
            continue;
        }
        // Find this field's matching definition entry (clean names line up with
        // the engine-stripped tag name); take the entries that precede it.
        let mut meta_override = None;
        let name = field.name();
        if let Some(match_idx) = (cursor..entries.len()).find(|&i| {
            matches!(&entries[i], DefEntry::Field { clean_name, .. } if clean_name == name)
        }) {
            take_entries(&mut top, &mut open, cursor..match_idx);
            // The engine strips everything after `:` and the trailing `*`/`!`
            // markers from the field name, so unit/range/help and the read-only
            // and hidden flags are recovered from the definition here.
            meta_override = field_meta_for_entry(name, &entries[match_idx]);
            cursor = match_idx + 1;
        }
        if selected.is_some_and(|ordinals| !ordinals.contains(&field.ordinal())) {
            continue;
        }
        push(&mut top, &mut open, PlannedRow::Field(field, meta_override));
    }
    // Any entries after the last matched field, then any section left open.
    take_entries(&mut top, &mut open, cursor..entries.len());
    while let Some((start, rows)) = open.pop() {
        push(&mut top, &mut open, PlannedRow::Section(start, rows));
    }
    // A section holding everything its struct shows (an object tag's
    // `$$$ WEAPON $$$`) would only repeat the struct's own header.
    let sections = top.iter().filter(|row| matches!(row, PlannedRow::Section(..))).count();
    let lone_section = sections == 1
        && top.iter().all(|row| match row {
            PlannedRow::Section(..) => true,
            PlannedRow::Field(field, _) => !shows_as_a_row(field),
            PlannedRow::Explanation(_) => false,
        });
    if lone_section {
        let mut flattened = Vec::new();
        for row in top {
            match row {
                PlannedRow::Section(_, rows) => flattened.extend(rows),
                row => flattened.push(row),
            }
        }
        return flattened;
    }
    top
}

/// The function a struct holds when that is all it shows: one nested struct
/// that is a function, beside nothing but markers and padding.
fn lone_wrapped_function<'t>(tag_struct: TagStruct<'t>, struct_path: &str) -> Option<(StructFunction<'t>, String)> {
    let mut rows = tag_struct.fields_all().filter(shows_as_a_row);
    let field = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    struct_function(field.as_struct()?, &append_field_path_for(struct_path, &field))
}

/// Whether a field draws a row of its own: not a marker, padding, or the
/// inherited parent an object tag's struct opens with.
fn shows_as_a_row(field: &TagField<'_>) -> bool {
    !matches!(
        field.field_type(),
        TagFieldType::Terminator
            | TagFieldType::Pad
            | TagFieldType::UselessPad
            | TagFieldType::Skip
            | TagFieldType::Unknown
            | TagFieldType::Custom
    ) && !(field.as_struct().is_some() && is_inherited_parent_name(field.name()))
}

/// The paths of every field a section holds, nested sections' included.
fn section_field_paths(rows: &[PlannedRow<'_>], path_prefix: &str, out: &mut Vec<String>) {
    for row in rows {
        match row {
            PlannedRow::Field(field, _) => out.push(append_field_path_for(path_prefix, field)),
            PlannedRow::Section(_, rows) => section_field_paths(rows, path_prefix, out),
            PlannedRow::Explanation(_) => {}
        }
    }
}

fn draw_fields_with_docs_inner(
    ui: &mut Ui, tag_struct: &TagStruct<'_>, scope: FieldScope<'_>, edit: &mut FieldEditContext<'_>,
    skip_field: Option<&str>, selected: Option<&[usize]>,
) {
    let previous_row_gap = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 4.0;
    let entries: &[DefEntry] = edit
        .docs
        .map(|docs| docs.entries_for_struct(tag_struct))
        .unwrap_or(&[]);
    let rows = plan_rows(tag_struct, entries, skip_field, selected);
    let context = StructRows { tag_struct, entries, scope };
    draw_planned_rows(ui, rows, &context, edit);
    ui.spacing_mut().item_spacing.y = previous_row_gap;
}

/// What every planned row of one struct is drawn against.
struct StructRows<'a, 't> {
    tag_struct: &'a TagStruct<'t>,
    entries: &'a [DefEntry],
    scope: FieldScope<'a>,
}

fn draw_planned_rows(
    ui: &mut Ui, rows: Vec<PlannedRow<'_>>, context: &StructRows<'_, '_>, edit: &mut FieldEditContext<'_>,
) {
    let StructRows { entries, scope, .. } = *context;
    let FieldScope { depth, path_prefix, .. } = scope;
    let reference_value_width = shared_tag_reference_value_width(ui, depth);
    for row in rows {
        match row {
            PlannedRow::Explanation(index) => {
                if let DefEntry::Explanation { title, body } = &entries[index] {
                    draw_injected_explanation_row(ui, title, body, depth, path_prefix, index, edit);
                }
            }
            PlannedRow::Section(index, rows) => {
                let DefEntry::SectionStart { title, tint } = &entries[index] else {
                    continue;
                };
                // Only Find and a field link ask what a section holds.
                let mut field_paths = Vec::new();
                if edit.is_active_filter() || edit.field_nav.is_some() {
                    section_field_paths(&rows, path_prefix, &mut field_paths);
                }
                // While Find filters, a section with no match inside is gone,
                // header and all, as an empty container is.
                if edit.is_active_filter() && !field_paths.iter().any(|path| edit.field_visible(path)) {
                    continue;
                }
                let default_open = edit.default_open(true);
                let open_override = edit.section_open(&field_paths, default_open);
                let bar_fill = match tint {
                    SectionTint::Green => foundation_section_bar_green(),
                    SectionTint::Blue => foundation_section_bar_blue(),
                };
                draw_foundation_group_with_bar(
                    ui,
                    &title.clone(),
                    ("section", strip_node_indices(path_prefix), index),
                    depth,
                    default_open,
                    open_override,
                    bar_fill,
                    |ui| draw_planned_rows(ui, rows, context, edit),
                );
            }
            PlannedRow::Field(field, meta_override) => {
                draw_planned_field(ui, field, meta_override, context, reference_value_width, edit);
            }
        }
    }
}

fn draw_planned_field(
    ui: &mut Ui, field: TagField<'_>, meta_override: Option<FieldDisplayMeta>,
    context: &StructRows<'_, '_>, reference_value_width: f32, edit: &mut FieldEditContext<'_>,
) {
    let StructRows { tag_struct, scope, .. } = *context;
    let FieldScope { path_prefix, .. } = scope;
    let field_path = append_field_path_for(path_prefix, &field);
    // A row wholly out of view stands in as the space it took last time.
    if let Some((height, trailing_gap)) = edit
        .row_heights
        .as_deref_mut()
        .and_then(|heights| heights.skip(ui, &field_path))
    {
        // Allocated like a row, so the spacing after it lies outside what
        // the enclosing section measures, just as after a drawn row.
        let previous_gap = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = trailing_gap;
        ui.allocate_space(egui::vec2(0.0, height - trailing_gap));
        ui.spacing_mut().item_spacing.y = previous_gap;
        return;
    }
    let top = ui.cursor().min.y;
    if let Some(heights) = edit.row_heights.as_deref_mut() {
        heights.enter(&field_path, top);
    }
    // Resolve a block-index field's target block (sibling or ancestor) for
    // the element dropdown; `None` falls back to the numeric editor.
    let root = edit.root;
    let block_index = edit
        .index_targets
        .as_deref()
        .and_then(|targets| block_index_target_options(tag_struct, &field, root, path_prefix, targets));
    with_row_path(ui, &field_path, |ui| {
        draw_field(
            ui,
            field,
            &field_path,
            tag_struct.raw(),
            scope,
            edit,
            RowHints { meta_override, block_index, reference_value_width },
        );
    });
    let height = ui.cursor().min.y - top;
    let trailing_gap = (ui.cursor().top() - ui.min_rect().bottom()).max(0.0);
    if let Some(heights) = edit.row_heights.as_deref_mut() {
        heights.record(&field_path, height, trailing_gap);
    }
}

/// The value rows a structure-locked tag can't change. Blocks are held back at
/// their own control, since the fields inside them stay editable.
fn is_structural_value(field_type: TagFieldType) -> bool {
    matches!(
        field_type,
        TagFieldType::StringId | TagFieldType::OldStringId | TagFieldType::TagReference
    )
}

/// The display meta for a field that a documentation entry covers: the label from the
/// field's own name (which is what the engine stripped, and the one string a row has to
/// produce), and everything else shared with the definition -- an `Arc` clone, not a copy
/// of the text (the audit's WP05a-01).
fn field_meta_for_entry(name: &str, entry: &DefEntry) -> Option<FieldDisplayMeta> {
    let DefEntry::Field {
        help,
        unit,
        range,
        tag_reference_allowed,
        read_only,
        hidden,
        slider,
        ..
    } = entry
    else {
        return None;
    };
    let mut meta = field_display_meta(name);
    meta.help.clone_from(help);
    meta.unit.clone_from(unit);
    meta.range.clone_from(range);
    meta.tag_reference_allowed = tag_reference_allowed.clone();
    meta.read_only |= *read_only;
    meta.advanced |= *hidden;
    meta.slider = *slider;
    Some(meta)
}

/// Where a struct's fields are drawn: the tag's names, the nesting depth, whether expert
/// fields show, and the path the fields' own paths extend.
#[derive(Clone, Copy)]
pub(in crate::app) struct FieldScope<'a> {
    pub(in crate::app) names: &'a TagNameIndex,
    pub(in crate::app) depth: usize,
    pub(in crate::app) expert_mode: bool,
    pub(in crate::app) path_prefix: &'a str,
}

/// What the row planner learned about a field before drawing it: the definition's display
/// meta, the block a block-index field points into, and the width shared by the struct's
/// tag-reference values.
pub(in crate::app) struct RowHints {
    pub(in crate::app) meta_override: Option<FieldDisplayMeta>,
    pub(in crate::app) block_index: Option<BlockIndexTarget>,
    pub(in crate::app) reference_value_width: f32,
}

pub(in crate::app) fn draw_field(
    ui: &mut Ui,
    field: TagField<'_>,
    field_path: &str,
    parent_raw: &[u8],
    scope: FieldScope<'_>,
    edit: &mut FieldEditContext<'_>,
    hints: RowHints,
) {
    let FieldScope { names, depth, expert_mode, path_prefix } = scope;
    let RowHints { meta_override, block_index, reference_value_width: tag_reference_value_width } = hints;
    if edit.editable && edit.structure_locked && is_structural_value(field.field_type()) {
        edit.editable = false;
        draw_field(
            ui,
            field,
            field_path,
            parent_raw,
            scope,
            edit,
            RowHints { meta_override, block_index, reference_value_width: tag_reference_value_width },
        );
        edit.editable = true;
        return;
    }
    #[cfg(test)]
    FIELD_ROWS_BUILT.with(|built| built.set(built.get() + 1));
    mark_find_render_cell(ui, edit.tag_key, field_path);
    // Active (filter) field-search: hide everything that isn't a match, an
    // ancestor container of one, or inside a name-matched container.
    if !edit.field_visible(field_path) {
        return;
    }
    // `meta_override` carries help/units recovered from the JSON definition
    // (shipped tags strip them); fall back to parsing the tag's own field name.
    let meta = meta_override.unwrap_or_else(|| field_display_meta(field.name()));
    if meta.advanced && !expert_mode {
        return;
    }
    if is_internal_schema_marker_name(field.name()) {
        return;
    }
    // Field navigation is shared by reference jumps and Find. Consume the
    // one-shot target before dispatching by field type so functions, explanation
    // rows, and container headers scroll just as scalar value rows do.
    let scroll_here = edit.field_nav.is_some()
        && ui
            .data(|d| d.get_temp::<String>(field_jump_target_id(edit.tag_key)))
            .as_deref()
            == Some(field_path);
    if scroll_here {
        let target = egui::Rect::from_min_size(
            ui.cursor().min,
            Vec2::new(ui.available_width().max(1.0), 24.0),
        );
        ui.scroll_to_rect(target, Some(egui::Align::Center));
        ui.data_mut(|d| {
            d.remove::<String>(field_jump_target_id(edit.tag_key));
            if d.get_temp::<String>(jump_target_id(edit.tag_key)).as_deref() == Some(field_path) {
                d.remove::<String>(jump_target_id(edit.tag_key));
            }
        });
        ui.ctx().request_repaint();
    }
    match field.field_type() {
        TagFieldType::Terminator
        | TagFieldType::Pad
        | TagFieldType::UselessPad
        | TagFieldType::Skip
        | TagFieldType::Unknown => {
            return;
        }
        TagFieldType::Explanation => {
            // Note: shipped tags strip explanation fields from their layout, so
            // this rarely fires — explanations are normally injected from the
            // definition docs in `draw_fields_with_docs`.
            draw_foundation_explanation_row(
                ui,
                field.name(),
                field.explanation(),
                depth,
                field_path,
                edit.resolve_open(field_path, true),
            );
            return;
        }
        _ => {}
    }
    // Reference-jump glow/scroll: pulse and scroll to the field a "References to"
    // jump landed on. The input clock and temp-data are only touched while a nav
    // is actually in flight.
    let glow = edit
        .field_nav
        .is_some_and(|_| edit.field_nav_glow(field_path, ui.input(|i| i.time)));
    let glow_fill = jump_glow();
    // A function field's row is measured, culled and parsed together: see
    // `draw_foundation_function_row_for_field` for why the parse cannot happen out here.
    if field.is_function_data() {
        let is_function_row = if glow {
            egui::Frame::NONE
                .fill(glow_fill)
                .show(ui, |ui| {
                    draw_foundation_function_row_for_field(ui, &meta, &field, depth, field_path, edit)
                })
                .inner
        } else {
            draw_foundation_function_row_for_field(ui, &meta, &field, depth, field_path, edit)
        };
        if is_function_row {
            return;
        }
    }
    if let Some(value) = field_value_with_legacy_inline_old_string_id(field, parent_raw) {
        if is_hidden_value(&value) {
            return;
        }
        if glow || scroll_here {
            let fill = if glow {
                glow_fill
            } else {
                egui::Color32::TRANSPARENT
            };
            let framed = egui::Frame::NONE.fill(fill).show(ui, |ui| {
                draw_foundation_value_row(
                    ui,
                    field,
                    &meta,
                    field.type_name(),
                    &value,
                    names,
                    depth,
                    field_path,
                    edit,
                    block_index.as_ref(),
                    tag_reference_value_width,
                );
            });
            if scroll_here {
                ui.scroll_to_rect(framed.response.rect, Some(egui::Align::Center));
                ui.data_mut(|d| d.remove::<String>(field_jump_target_id(edit.tag_key)));
                ui.ctx().request_repaint();
            }
        } else {
            draw_foundation_value_row(
                ui,
                field,
                &meta,
                field.type_name(),
                &value,
                names,
                depth,
                field_path,
                edit,
                block_index.as_ref(),
                tag_reference_value_width,
            );
        }
        return;
    }

    if let Some(nested) = field.as_struct() {
        if !edits_inline(edit) {
            // Halo 2 HUD functions keep their row under the section's own heading.
            if let Some((function_view, data_path)) = inline_mapping_function_from_struct(nested, field_path) {
                draw_foundation_inline_function_row(
                    ui,
                    &inline_function_label(field.name(), path_prefix),
                    function_view,
                    depth,
                    &data_path,
                    edit,
                );
                return;
            }
        } else if let Some((function, data_path)) =
            struct_function(nested, field_path).or_else(|| lone_wrapped_function(nested, field_path))
        {
            // A function in a struct of its own (an object's default function, a HUD
            // animation's, a sound effect's), or in a struct that only wraps one (a screen
            // effect's distance falloff around its Mapping): one group under the outer
            // name, editing in place as a particle property does.
            draw_field_struct_group(ui, &field, field_path, path_prefix, depth, edit, |ui, edit| {
                if !draw_struct_function_box(ui, &function, &data_path, depth + 1, edit) {
                    // Bytes that are not a function show as the fields they are.
                    draw_struct_fields_inline(ui, nested, FieldScope { depth: depth + 1, path_prefix: field_path, ..scope }, edit);
                }
            });
            return;
        }
        if let Some(property) = variable_function_property(nested, field_path) {
            draw_field_struct_group(ui, &field, field_path, path_prefix, depth, edit, |ui, edit| {
                draw_variable_function_property(ui, property, FieldScope { depth: depth + 1, path_prefix: field_path, ..scope }, edit);
            });
            return;
        }
        // Guerilla lays out these HUD wrappers inline. Their unnamed and
        // placeholder struct names are not user-facing section headings;
        // the definition's explanation fields supply the useful sections.
        if is_h2_hud_function_tag(edit.game, edit.group_tag)
            && (meta.label.trim().is_empty()
                || matches!(nested.definition().name(),
                    "hud_widget_effect_function_struct_2" | "scalar_function_struct_2"
                        | "screen_effect_bonus_struct_2"))
        {
            draw_struct_fields_inline(ui, nested, FieldScope { path_prefix: field_path, ..scope }, edit);
            return;
        }
        draw_field_struct_group(ui, &field, field_path, path_prefix, depth, edit, |ui, edit| {
            draw_struct_fields_inline(ui, nested, FieldScope { depth: depth + 1, path_prefix: field_path, ..scope }, edit);
        });
    } else if let Some(block) = field.as_block() {
        draw_foundation_block(
            ui,
            field.name(),
            block,
            FieldScope { path_prefix: field_path, ..scope },
            edit,
        );
    } else if let Some(array) = field.as_array() {
        draw_foundation_array(
            ui,
            field.name(),
            array,
            FieldScope { path_prefix: field_path, ..scope },
            edit,
        );
    } else if let Some(resource) = field.as_resource() {
        draw_resource(
            ui,
            field.name(),
            resource,
            FieldScope { path_prefix: field_path, ..scope },
            edit,
        );
    } else {
        draw_foundation_text_row(ui, field.name(), "unavailable", field.type_name(), depth);
    }
}

pub(in crate::app) fn draw_struct_fields_inline(
    ui: &mut Ui,
    tag_struct: TagStruct<'_>,
    scope: FieldScope<'_>,
    edit: &mut FieldEditContext<'_>,
) {
    draw_fields_with_docs(
        ui,
        &tag_struct,
        scope,
        edit,
        None,
    );
}

pub(in crate::app) fn draw_foundation_explanation_row(
    ui: &mut Ui,
    name: &str,
    body: Option<&str>,
    depth: usize,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    open_override: Option<bool>,
) {
    // `name` is the explanation's title (often a section header like
    // "$$$ WEAPON $$$", sometimes empty); `body` is its text, read straight
    // from the loaded layout (the schema `definition`), with a hardcoded
    // fallback for the few explanations whose text isn't in the definition.
    //
    // Section titles use an underline; explanations add a subtly tinted,
    // wrapped body beneath the same collapsible heading.
    let title = clean_field_name(name);
    let body = body
        .map(str::to_owned)
        .or_else(|| known_explanation_text(name))
        .unwrap_or_default();
    let has_body = !body.trim().is_empty();
    if title.is_empty() && !has_body {
        return;
    }
    let header = if title.is_empty() {
        "(explanation)".to_owned()
    } else {
        title
    };
    draw_foundation_collapsing_header(
            ui,
            &header,
            ("foundation_explanation", id_salt),
            depth,
            true,
            open_override,
            foundation_section_bar(),
            FindTargetKind::Documentation,
            has_body,
            has_body.then_some(ButtonIcon::Doc),
            |ui| {
                if has_body {
                    Frame::NONE
                        .fill(foundation_documentation_bg())
                        .inner_margin(egui::Margin::same(20))
                        .show(ui, |ui| {
                            // The box spans the full parent width (Foundation's
                            // border is Width=Auto in a stretch StackPanel).
                            ui.set_min_width(ui.available_width());
                            // Wrap to the current pane width while retaining the
                            // definition's explicit line breaks and Find highlights.
                            // egui caches this layout until its text/style/width changes.
                            let galley = findable_wrapped_galley(
                                ui,
                                body.trim_end(),
                                FontId::monospace(12.0),
                                text_dark(),
                                FindTargetKind::Documentation,
                            );
                            ui.add(egui::Label::new(galley));
                        });
                }
            },
        );
}

pub(super) fn draw_injected_explanation_row(
    ui: &mut Ui,
    title: &str,
    body: &str,
    depth: usize,
    path_prefix: &str,
    entry_index: usize,
    edit: &FieldEditContext<'_>,
) {
    let path = documentation_path(path_prefix, entry_index);
    if !edit.field_visible(&path) {
        return;
    }
    let scroll_here = edit.field_nav.is_some()
        && ui
            .data(|data| data.get_temp::<String>(field_jump_target_id(edit.tag_key)))
            .as_deref()
            == Some(path.as_str());
    if scroll_here {
        let target = egui::Rect::from_min_size(
            ui.cursor().min,
            Vec2::new(ui.available_width().max(1.0), 28.0),
        );
        ui.scroll_to_rect(target, Some(egui::Align::Center));
        ui.data_mut(|data| {
            data.remove::<String>(field_jump_target_id(edit.tag_key));
            if data.get_temp::<String>(jump_target_id(edit.tag_key)).as_deref() == Some(path.as_str()) {
                data.remove::<String>(jump_target_id(edit.tag_key));
            }
        });
        ui.ctx().request_repaint();
    }
    mark_find_render_cell(ui, edit.tag_key, &path);
    draw_foundation_explanation_row(
        ui,
        title,
        Some(body),
        depth,
        &path,
        edit.resolve_open(&path, true),
    );
}

pub(super) fn known_explanation_text(name: &str) -> Option<String> {
    (clean_field_key(name) == "screen flash").then(|| {
        "There are seven screen flash types:\n\nNONE: DST'= DST\nLIGHTEN: DST'= DST(1 - A) + C\nDARKEN: DST'= DST(1 - A) - C\nMAX: DST'= MAX[DST(1 - C), (C - A)(1-DST)]\nMIN: DST'= MIN[DST(1 - C), (C + A)(1-DST)]\nTINT: DST'= DST(1 - C) + (A*PIN[2C - 1, 0, 1] + A)(1-DST)\nINVERT: DST'= DST(1 - C) + A)\n\nIn the above equations C and A represent the color and alpha of the screen flash, DST represents the color in the framebuffer before the screen flash is applied, and DST' represents the color after the screen flash is applied.".to_owned()
    })
}

pub(super) fn visible_container_title(name: &str, path_prefix: &str) -> String {
    if is_internal_placeholder_name(name) {
        path_prefix
            .rsplit('/')
            .next()
            .map(strip_index_suffix)
            .filter(|parent| !parent.is_empty())
            .map(clean_field_name)
            .unwrap_or_else(|| "function".to_owned())
    } else {
        clean_field_name(name)
    }
}

pub(in crate::app) fn foundation_block_title(name: &str) -> String {
    display_field_name(name)
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn inline_function_label(name: &str, path_prefix: &str) -> String {
    if is_internal_placeholder_name(name) {
        "function".to_owned()
    } else {
        visible_container_title(name, path_prefix)
    }
}

fn is_internal_placeholder_name(name: &str) -> bool {
    matches!(
        internal_marker_key(name).as_str(),
        "dirty whore" | "whore function" | "hide group id" | "end hide group id"
    )
}

pub(super) fn is_internal_schema_marker_name(name: &str) -> bool {
    // Asked of every field row on every frame. The exact test parses the name
    // as a field path, which was a fifth of a frame's allocations; a name
    // that doesn't contain a marker's words at all can't be one.
    if !contains_marker_words(name) {
        return false;
    }
    matches!(
        internal_marker_key(name).as_str(),
        "hide group id" | "end hide group id" | "whore function"
    )
}

/// Whether `name` contains "hide group id" or "whore function", in any case
/// and with `_` for a space, without allocating.
fn contains_marker_words(name: &str) -> bool {
    let name = name.as_bytes();
    [b"hide group id".as_slice(), b"whore function".as_slice()].iter().any(|words| {
        name.windows(words.len()).any(|window| {
            window.iter().zip(words.iter()).all(|(&have, &want)| {
                have.eq_ignore_ascii_case(&want) || (have == b'_' && want == b' ')
            })
        })
    })
}

fn internal_marker_key(name: &str) -> String {
    clean_field_key(name).replace('_', " ")
}

fn strip_index_suffix(segment: &str) -> &str {
    segment.split_once('[').map_or(segment, |(name, _)| name)
}

/// A struct field's own group: titled with the field, and open by default. A struct is a
/// single fixed sub-structure (not a paginated collection like a block or array), so it
/// shows expanded, as in Foundation and Guerilla. The user can still collapse it, and that
/// choice persists: its open state is keyed without element indices (see
/// `strip_node_indices`).
fn draw_field_struct_group<'e>(
    ui: &mut Ui,
    field: &TagField<'_>,
    field_path: &str,
    path_prefix: &str,
    depth: usize,
    edit: &mut FieldEditContext<'e>,
    body: impl FnOnce(&mut Ui, &mut FieldEditContext<'e>),
) {
    let default_open = edit.default_open(true);
    let open_override = edit.resolve_open(field_path, default_open);
    draw_foundation_group(
        ui,
        &visible_container_title(field.name(), path_prefix),
        ("field_struct", strip_node_indices(field_path)),
        depth + 1,
        default_open,
        open_override,
        |ui| body(ui, edit),
    );
}

/// Where a struct keeps its function, found without parsing it: the parse waits until the
/// row showing it is on screen (see `draw_struct_function_box`), as a function field's
/// does (the audit's WP05a-03).
pub(super) enum StructFunction<'t> {
    /// A Halo 2 `mapping_function`'s `data` byte-block, read out. Always the H2 encoding.
    Halo2(Vec<u8>),
    /// An H3+ function blob, as its field holds it.
    Blob(&'t [u8]),
}

impl StructFunction<'_> {
    /// The bytes the function is stored as: what its row's height is keyed on.
    pub(super) fn bytes(&self) -> &[u8] {
        match self {
            Self::Halo2(bytes) => bytes,
            Self::Blob(bytes) => bytes,
        }
    }

    /// The function, or `None` when the bytes do not parse as one.
    ///
    /// Empty bytes (a new element) open as what creating a function gives, and nothing is
    /// written unless it is edited. For Halo 2 that is a zeroed header, an identity: what
    /// the engine grows the block to on its first edit. For a blob it is the editor's own
    /// default rather than what the runtime would make of no bytes: `ensure_valid` repairs a
    /// short blob to 32 *zeroes*, an identity clamped to 0..0, which is not what creating one
    /// gives you. New elements are seeded at creation now; this is for tags an earlier build
    /// wrote that way, and it keeps the two paths showing the same thing.
    pub(super) fn parse(&self) -> Option<TagFunction> {
        match self {
            Self::Halo2(bytes) if bytes.is_empty() => {
                Some(TagFunction::H2(H2Function::new(FunctionType::Identity)))
            }
            Self::Halo2(bytes) => h2_tag_function(bytes),
            Self::Blob([]) => TagFunction::parse(&blam_tags::default_function_definition_bytes(
                blam_tags::io::Endian::Le,
            ))
            .ok(),
            Self::Blob(bytes) => TagFunction::parse(bytes).ok(),
        }
    }
}

/// The function a struct holds directly, and the write path of its bytes: a Halo 2
/// `mapping_function`'s byte-block, or the first data field the definition says holds a
/// function. Nothing is parsed.
pub(super) fn struct_function<'t>(
    tag_struct: TagStruct<'t>,
    struct_path: &str,
) -> Option<(StructFunction<'t>, String)> {
    if let Some(bytes) = halo2_function_bytes_from_struct(tag_struct) {
        return Some((StructFunction::Halo2(bytes), append_field_path(struct_path, "data")));
    }
    let field = tag_struct
        .fields_all()
        .find(|field| field.field_type() == TagFieldType::Data && field.is_function_data())?;
    Some((StructFunction::Blob(field.as_data()?), append_field_path(struct_path, field.name())))
}

/// [`struct_function`], parsed: for the rows that need the function itself up front.
pub(super) fn inline_mapping_function_from_struct(
    tag_struct: TagStruct<'_>,
    struct_path: &str,
) -> Option<(FunctionView, String)> {
    let (function, data_path) = struct_function(tag_struct, struct_path)?;
    Some((FunctionView::from_function(function.parse()?), data_path))
}

pub(in crate::app) fn draw_foundation_group(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    depth: usize,
    default_open: bool,
    // `Some(open)` forces the open-state this frame (Search-fields filter);
    // `None` leaves the node's stored / default state untouched.
    open_override: Option<bool>,
    add_contents: impl FnOnce(&mut Ui),
) {
    draw_foundation_group_with_bar(ui, title, id_salt, depth, default_open, open_override,
        foundation_section_bar(), add_contents);
}

/// A [`draw_foundation_group`] whose header bar is `bar_fill`: a section of
/// fields the game's own editor colours.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn draw_foundation_group_with_bar(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    depth: usize,
    default_open: bool,
    open_override: Option<bool>,
    bar_fill: Color32,
    add_contents: impl FnOnce(&mut Ui),
) {
    draw_foundation_collapsing_header(
            ui,
            title,
            id_salt,
            depth,
            default_open,
            open_override,
            bar_fill,
            FindTargetKind::Label,
            true,
            None,
            |ui| {
                Frame::NONE
                    .fill(foundation_group_bg())
                    .corner_radius(foundation_body_rounding())
                    .inner_margin(foundation_body_margin())
                    .show(ui, add_contents);
            },
        );
}

/// Space before a header: 8pt from whatever is above, counting a gap a
/// preceding container already left.
fn add_foundation_header_spacing(ui: &mut Ui) {
    // A preceding container may already have left an 8pt gap. Count that
    // space as well as the normal row gap rather than adding them together.
    let existing_gap = (ui.cursor().top() - ui.min_rect().bottom())
        .max(ui.spacing().item_spacing.y);
    ui.add_space((8.0 - existing_gap).max(0.0));
}

fn finish_foundation_container_spacing(ui: &mut Ui, rect: egui::Rect) {
    // Advance with an 8pt trailing gap without including it in the container's
    // measured bounds, so the next heading can reuse the same gap.
    let previous_gap = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 8.0;
    ui.advance_cursor_after_rect(rect);
    ui.spacing_mut().item_spacing.y = previous_gap;
}

pub(in crate::app) const FOUNDATION_CONTAINER_RADIUS: f32 = 5.0;

/// The gap between a container header's chevron and its title: the same
/// as between the chevron and the header's left edge.
pub(in crate::app) const HEADER_TITLE_GAP: f32 = 8.0;

/// The middle of the chevron before a container title painted in `title`: where a test
/// clicks to open or close it, since the title itself is only a label.
#[cfg(test)]
pub(in crate::app) fn header_chevron_center(title: egui::Rect) -> egui::Pos2 {
    egui::pos2(title.left() - HEADER_TITLE_GAP - ICON_BUTTON_SIZE.x / 2.0, title.center().y)
}

fn foundation_header_rounding(joined_to_body: bool) -> egui::CornerRadius {
    if joined_to_body {
        egui::CornerRadius {
            nw: (FOUNDATION_CONTAINER_RADIUS) as u8,
            ne: (FOUNDATION_CONTAINER_RADIUS) as u8,
            sw: 0,
            se: 0,
        }
    } else {
        egui::CornerRadius::same((FOUNDATION_CONTAINER_RADIUS) as u8)
    }
}

fn foundation_body_rounding() -> egui::CornerRadius {
    egui::CornerRadius {
        nw: 0,
        ne: 0,
        sw: (FOUNDATION_CONTAINER_RADIUS) as u8,
        se: (FOUNDATION_CONTAINER_RADIUS) as u8,
    }
}

fn foundation_body_margin() -> egui::Margin {
    egui::Margin { left: 16, right: 16, top: 8, bottom: 8 }
}

/// Draw a full-width modern collapsing header with the same rounded chevron
/// control used by block headers. Keeping this in one helper ensures groups,
/// explanations, and section bars share the same affordance.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn draw_foundation_collapsing_header(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    depth: usize,
    default_open: bool,
    open_override: Option<bool>,
    bar_fill: Color32,
    find_kind: FindTargetKind,
    collapsible: bool,
    leading_icon: Option<ButtonIcon>,
    add_contents: impl FnOnce(&mut Ui),
) -> bool {
    add_foundation_header_spacing(ui);
    let header = ui.scope(|ui| {
        draw_foundation_collapsing_header_inner(ui, title, id_salt, depth, default_open, open_override,
            bar_fill, find_kind, collapsible, leading_icon, false, None, add_contents)
    });
    if find_kind != FindTargetKind::Documentation {
        finish_foundation_container_spacing(ui, header.response.rect);
    }
    header.inner
}

pub(in crate::app) fn draw_foundation_clipped_shader_header(
    ui: &mut Ui, title: &str, id_salt: impl std::hash::Hash + std::fmt::Debug,
    contents: impl FnOnce(&mut Ui),
) -> bool {
    add_foundation_header_spacing(ui);
    draw_foundation_collapsing_header_inner(ui, title, id_salt, 0, true, None,
        foundation_block_bar(), FindTargetKind::Block, true, None, true, None, contents)
}

/// Which part of a [`draw_foundation_box`] its contents draw.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum BoxPart {
    /// Header controls after the title, moving to a row of their own under
    /// it when the two no longer fit side by side.
    Controls,
    /// Header controls kept at the right end of the title row.
    Trailing,
    /// The box's body.
    Body,
}

/// A collapsible box styled like a tag block, open by default, with header
/// controls beside its title. Whether it is open.
pub(in crate::app) fn draw_foundation_box(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    contents: impl FnMut(&mut Ui, BoxPart),
) -> bool {
    draw_foundation_box_opened(ui, title, id_salt, None, contents)
}

/// A [`draw_foundation_box`] whose openness is `open` when given, rather
/// than what it was last left as: for a box that stands for state of its
/// own. Returns whether it is open after this pass's clicks.
pub(in crate::app) fn draw_foundation_box_opened(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    open: Option<bool>,
    contents: impl FnMut(&mut Ui, BoxPart),
) -> bool {
    let contents = std::cell::RefCell::new(contents);
    add_foundation_header_spacing(ui);
    let header = ui.scope(|ui| {
        draw_foundation_collapsing_header_inner(ui, title, id_salt, 0, open.unwrap_or(true), open,
            foundation_block_bar(), FindTargetKind::Label, true, None, false,
            Some(&mut |ui: &mut Ui, part: BoxPart| (contents.borrow_mut())(ui, part)),
            |ui| {
                Frame::NONE
                    .fill(foundation_group_bg())
                    .corner_radius(foundation_body_rounding())
                    .inner_margin(foundation_body_margin())
                    .show(ui, |ui| (contents.borrow_mut())(ui, BoxPart::Body));
            })
    });
    finish_foundation_container_spacing(ui, header.response.rect);
    header.inner
}

/// A [`draw_foundation_box`] titled `title` with a Reset at the right of its
/// header, enabled when `changed`; `contents` draws its other header controls
/// and its body. Whether Reset was pressed.
pub(in crate::app) fn draw_resettable_box(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    changed: bool,
    mut contents: impl FnMut(&mut Ui, BoxPart),
) -> bool {
    let mut reset = false;
    let tooltip = format!("Reset {title}");
    draw_foundation_box(ui, title, id_salt, |ui, part| {
        if part == BoxPart::Trailing {
            reset = icon_button(ui, ButtonIcon::Reset, &tooltip, changed, foundation_block_text())
                .clicked();
        } else {
            contents(ui, part);
        }
    });
    reset
}

/// Draws a header's own controls into the part of the header it is given.
type HeaderControls<'a> = &'a mut dyn FnMut(&mut Ui, BoxPart);

#[allow(clippy::too_many_arguments)]
fn draw_foundation_collapsing_header_inner(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    _depth: usize,
    default_open: bool,
    open_override: Option<bool>,
    bar_fill: Color32,
    find_kind: FindTargetKind,
    collapsible: bool,
    leading_icon: Option<ButtonIcon>,
    clip_body: bool,
    header_controls: Option<HeaderControls<'_>>,
    add_contents: impl FnOnce(&mut Ui),
) -> bool {
    let documentation = find_kind == FindTargetKind::Documentation;
    let id = ui.make_persistent_id(("foundation_collapsing_header", id_salt));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        default_open,
    );
    if let Some(open) = open_override {
        state.set_open(open);
    }

    let row_width = ui.available_width();
    let mut header_height = if documentation { 32.0 } else { 40.0 };
    let header_inset = Vec2::new(8.0, (header_height - ICON_BUTTON_SIZE.y) * 0.5);
    // Header controls follow the title, or take rows of their own under it,
    // wrapping between them, once the two no longer fit; trailing controls
    // keep the title row's right end. Their sizes are last frame's, as the
    // row is reserved before they are drawn: the controls' width laid out
    // in one line, and their height when wrapped.
    let sizes_id = id.with("header_control_sizes");
    let (trailing_width, controls_width, wrapped_height) =
        ui.data(|data| data.get_temp::<(f32, f32, f32)>(sizes_id)).unwrap_or_default();
    let title_width = ICON_BUTTON_SIZE.x + HEADER_TITLE_GAP
        + ui.painter().layout_no_wrap(title.to_owned(), bold_font(12.5), foundation_block_text()).size().x;
    let inner_width = row_width - 2.0 * header_inset.x;
    let wrapped = header_controls.is_some() && controls_width > 0.0
        && title_width + 16.0 + controls_width + 8.0 + trailing_width > inner_width;
    if wrapped {
        // Each wrapped row of controls a whole header row under the last.
        header_height += wrapped_height.max(ICON_BUTTON_SIZE.y) + HEADER_ROW_GAP;
    }
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(row_width, header_height), Sense::hover());
    let header_background = ui.painter().add(egui::Shape::Noop);
    // This child paints into the reserved row without advancing the parent
    // cursor. `allocate_new_ui` would advance it to the child's 24pt content
    // boundary, effectively discarding the row's bottom padding.
    let mut title_rect = egui::Rect::from_min_size(row_rect.min + header_inset,
        Vec2::new(inner_width, ICON_BUTTON_SIZE.y));
    if let Some(controls) = header_controls {
        let first_row = title_rect;
        let mut trailing_ui = ui.new_child(egui::UiBuilder::new().id_salt(id.with("trailing"))
            .max_rect(first_row).layout(egui::Layout::right_to_left(egui::Align::Center)));
        trailing_ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
        controls(&mut trailing_ui, BoxPart::Trailing);
        let trailing = trailing_ui.min_rect().width();
        let trailing_left = first_row.right() - if trailing > 0.0 { trailing + 8.0 } else { 0.0 };
        let controls_rect = if wrapped {
            // One button high: a wrapping layout's first row takes its
            // rect's height and later rows copy it, so each row centres on
            // a button's height and grows the rect as it wraps.
            let top = first_row.bottom() + HEADER_ROW_GAP;
            egui::Rect::from_min_max(egui::pos2(first_row.left(), top),
                egui::pos2(first_row.right(), top + BUTTON_HEIGHT))
        } else {
            let left = (trailing_left - controls_width).max(first_row.left() + title_width + 16.0);
            egui::Rect::from_min_max(egui::pos2(left.min(trailing_left), first_row.top()),
                egui::pos2(trailing_left, first_row.bottom()))
        };
        let mut controls_ui = ui.new_child(egui::UiBuilder::new().id_salt(id.with("controls"))
            .max_rect(controls_rect)
            // Centred, so a button's label sits mid-button: egui lines a
            // button's label up as its row does.
            .layout(egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(wrapped)));
        controls_ui.spacing_mut().item_spacing = Vec2::new(4.0, HEADER_ROW_GAP);
        controls(&mut controls_ui, BoxPart::Controls);
        let drawn = controls_ui.min_rect();
        // A wrapped layout's width is not its one-line width: keep that.
        let measured = if wrapped {
            (trailing, controls_width, drawn.height())
        } else {
            (trailing, drawn.width(), wrapped_height)
        };
        let moved = |a: f32, b: f32| (a - b).abs() > 0.5;
        if moved(measured.0, trailing_width) || moved(measured.1, controls_width)
            || moved(measured.2, wrapped_height)
        {
            ui.data_mut(|data| data.insert_temp(sizes_id, measured));
            ui.ctx().request_repaint();
        }
        title_rect.max.x = if wrapped { trailing_left } else { controls_rect.left() - 8.0 }
            .max(title_rect.left());
    }
    let mut header_ui = ui.new_child(egui::UiBuilder::new().max_rect(title_rect));
    header_ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
    header_ui.horizontal_centered(|ui| {
        if collapsible {
            let toggle = if documentation {
                ui.scope(|ui| {
                    ui.visuals_mut().widgets.inactive.bg_fill = Color32::TRANSPARENT;
                    ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    foundation_header_toggle_cell(ui, state.is_open(), true)
                }).inner
            } else {
                foundation_header_toggle_cell(ui, state.is_open(), true)
            };
            if toggle.clicked() {
                state.toggle(ui);
            }
            ui.add_space(HEADER_TITLE_GAP - ui.spacing().item_spacing.x);
        }
        if let Some(icon) = leading_icon {
            let (icon_rect, _) =
                ui.allocate_exact_size(Vec2::splat(BUTTON_ICON_SIZE), Sense::hover());
            paint_button_icon_at(ui, icon, icon_rect, foundation_block_text());
        }
        // The title is a label only: the chevron opens and closes the
        // container, and the text can't be selected.
        if findable_text_has_match(ui, title, find_kind) {
            let (label_rect, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width().max(80.0), 20.0),
                Sense::hover(),
            );
            paint_findable_text(
                ui,
                label_rect.left_center(),
                Align2::LEFT_CENTER,
                title,
                bold_font(12.5),
                foundation_block_text(),
                find_kind,
            );
        } else {
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .color(foundation_block_text())
                        .font(bold_font(12.5)),
                )
                .selectable(false)
                .sense(Sense::hover()),
            );
        }
    });
    state.store(ui.ctx());
    let open = collapsible && state.is_open();
    let layer = ui.layer_id();
    let body_start = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
    let body_response = if open {
        // Join the body to the heading; text padding belongs inside the body.
        ui.add_space(-ui.spacing().item_spacing.y);
        state.show_body_unindented(ui, add_contents)
    } else {
        None
    };
    let joined_to_body = body_response.is_some();
    ui.painter().set(
        header_background,
        egui::Shape::rect_filled(
            row_rect,
            foundation_header_rounding(joined_to_body),
            if documentation { Color32::TRANSPARENT } else { bar_fill },
        ),
    );
    if !documentation {
        paint_header_row_lines(ui, row_rect, joined_to_body);
    }
    let container_rect = body_response.map_or(row_rect, |body| {
        egui::Rect::from_min_max(
            row_rect.min,
            egui::pos2(row_rect.max.x, body.response.rect.max.y),
        )
    });
    if clip_body && joined_to_body {
        let body = egui::Rect::from_min_max(
            egui::pos2(container_rect.left() + 1.0, row_rect.bottom()),
            container_rect.right_bottom() - Vec2::new(1.0, 1.0),
        );
        let outline = rounded_shader_body_outline(body, 4.0);
        ui.ctx().graphics_mut(|g| {
            let paints = g.entry(layer);
            let end = paints.next_idx();
            for index in body_start.0..end.0 {
                paints.mutate_shape(egui::layers::ShapeIdx(index), |paint| {
                    paint.clip_rect = paint.clip_rect.intersect(body);
                    match &paint.shape {
                        // Only trim square row backgrounds to the section outline.
                        // Rebuilding a rounded control as a polygon loses its corners.
                        egui::Shape::Rect(rect) if rect.stroke.width == 0.0
                            && rect.corner_radius == egui::CornerRadius::ZERO
                            && rect.rect.bottom() >= body.bottom() - 4.0
                            && (rect.rect.left() < body.left() + 4.0 || rect.rect.right() > body.right() - 4.0) => {
                                let polygon = clip_shader_polygon_to_outline(
                                    vec![rect.rect.left_top(), rect.rect.right_top(), rect.rect.right_bottom(), rect.rect.left_bottom()], &outline,
                                );
                                paint.shape = if polygon.len() >= 3 { egui::Shape::convex_polygon(polygon, rect.fill, Stroke::NONE) }
                                    else { egui::Shape::Noop };
                            }
                        egui::Shape::LineSegment { points, .. }
                            if points.iter().all(|p| p.y > body.bottom() - 0.1) => paint.shape = egui::Shape::Noop,
                        _ => {}
                    }
                });
            }
        });
    }
    if documentation {
        ui.painter().hline(row_rect.x_range(), row_rect.bottom(),
            Stroke::new(1.0, foundation_block_edge()));
    } else {
        ui.painter().rect_stroke(
            container_rect,
            FOUNDATION_CONTAINER_RADIUS,
            Stroke::new(1.0_f32, foundation_block_edge()),
            if clip_body { egui::StrokeKind::Inside } else { egui::StrokeKind::Middle },
        );
    }
    open
}

fn rounded_shader_body_outline(rect: egui::Rect, radius: f32) -> Vec<egui::Pos2> {
    let radius = radius.min(rect.width() / 2.0).min(rect.height().max(0.0) / 2.0);
    let mut points = vec![rect.left_top(), rect.right_top()];
    for (center, start) in [
        (rect.right_bottom() - Vec2::splat(radius), 0.0),
        (rect.left_bottom() + Vec2::new(radius, -radius), std::f32::consts::FRAC_PI_2),
    ] {
        for step in 0..=8 {
            let angle = start + step as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
            points.push(center + Vec2::new(angle.cos(), angle.sin()) * radius);
        }
    }
    points
}

fn clip_shader_polygon_to_outline(mut polygon: Vec<egui::Pos2>, outline: &[egui::Pos2]) -> Vec<egui::Pos2> {
    for index in 0..outline.len() {
        let a = outline[index];
        let edge = outline[(index + 1) % outline.len()] - a;
        let distance = |point: egui::Pos2| { let d = point - a; edge.x * d.y - edge.y * d.x };
        let input = std::mem::take(&mut polygon);
        if input.is_empty() { break; }
        let mut previous = *input.last().unwrap();
        let mut previous_distance = distance(previous);
        for point in input {
            let current_distance = distance(point);
            if (current_distance >= 0.0) != (previous_distance >= 0.0) {
                let t = previous_distance / (previous_distance - current_distance);
                polygon.push(previous + (point - previous) * t);
            }
            if current_distance >= 0.0 { polygon.push(point); }
            previous = point; previous_distance = current_distance;
        }
    }
    polygon
}

/// The selected element's label for a block header, kept per document
/// revision: the label is a field walk or the game's label rules, and every
/// block header on screen needs one every frame although it changes only with
/// an edit or a new selection. A context without a revision builds it each
/// time.
fn selected_element_label(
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
        name,
        &selected_label,
        sel,
        count,
        Some(block.definition().max_count()),
        edit.editable,
        !edit.structure_locked, // a real block allows add/delete
        edit.view_scope,
        edit.tag_key,
        path_prefix,
        depth,
        block_default_open,
        open_override,
        edit.is_active_filter(),
        paste_gate,
        block_size_label.as_deref(),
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

#[cfg(test)]
thread_local! {
    /// How many dropdown labels this thread has built, for tests that bound it.
    pub(in crate::app) static DROPDOWN_LABELS_BUILT: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// The game's block-element label rules, read once per definitions folder and
/// game. `None` when the definitions can't be read, and the editor falls back
/// to its own content label.
pub(in crate::app) fn element_labels(
    definitions_root: Option<&std::path::Path>,
    game: Option<GameId>,
) -> Option<std::sync::Arc<blam_tags::element_label::ElementLabels>> {
    use std::sync::{Arc, Mutex, OnceLock};
    type Rules = Option<Arc<blam_tags::element_label::ElementLabels>>;
    static CACHE: OnceLock<Mutex<std::collections::HashMap<(std::path::PathBuf, GameId), Rules>>> =
        OnceLock::new();
    let game = game?;
    // A source with no definitions folder of its own (a Campaign Evolved
    // mount, a monolithic cache) labels by the bundled definitions, as the
    // group hierarchy does, rather than labelling nothing.
    let bundled;
    let root = match definitions_root {
        Some(root) => root,
        None => {
            bundled = crate::core::bundled::locate_definitions_root();
            bundled.as_path()
        }
    };
    thread_local! {
        /// The last answer, so the block headers and index rows a frame draws,
        /// which all ask for the same game, compare a path instead of copying
        /// it and taking the lock every time.
        static LAST: std::cell::RefCell<Option<(std::path::PathBuf, GameId, Rules)>> =
            const { std::cell::RefCell::new(None) };
    }
    if let Some(rules) = LAST.with(|last| {
        last.borrow()
            .as_ref()
            .filter(|(last_root, last_game, _)| *last_game == game && last_root.as_path() == root)
            .map(|(_, _, rules)| rules.clone())
    }) {
        return rules;
    }
    let rules = {
        let mut cache = CACHE
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache
            .entry((root.to_path_buf(), game))
            .or_insert_with(|| {
                blam_tags::element_label::ElementLabels::load(root.join(game.as_str()))
                    .map(Arc::new)
                    .ok()
            })
            .clone()
    };
    LAST.with(|last| *last.borrow_mut() = Some((root.to_path_buf(), game, rules.clone())));
    rules
}

/// Labels block elements as the game's own editor writes them (blam-tags
/// `element_label`), with Baboon's `N. ` prefix. Built from a
/// [`FieldEditContext`] up front, so a dropdown can label rows while the
/// context is borrowed elsewhere.
#[derive(Clone)]
pub(in crate::app) struct BlockLabeler<'a> {
    rules: Option<std::sync::Arc<blam_tags::element_label::ElementLabels>>,
    group: u32,
    root: Option<TagStruct<'a>>,
    names: &'a TagNameIndex,
}

impl<'a> BlockLabeler<'a> {
    pub(in crate::app) fn new(edit: &FieldEditContext<'a>, names: &'a TagNameIndex) -> Self {
        Self::for_tag(edit.definitions_root, edit.game, edit.group_tag, edit.root, names)
    }

    /// The labeller for a tag of `group` in `game`, whose root is `root`.
    pub(in crate::app) fn for_tag(
        definitions_root: Option<&std::path::Path>,
        game: Option<GameId>,
        group: u32,
        root: Option<TagStruct<'a>>,
        names: &'a TagNameIndex,
    ) -> Self {
        BlockLabeler { rules: element_labels(definitions_root, game), group, root, names }
    }

    /// The editor's label alone, for a view that shows the index itself (the
    /// block table). Without the game's rules, Baboon's own content label.
    pub(in crate::app) fn bare_label(&self, block_path: &str, block: TagBlock<'_>, index: usize) -> String {
        let Some(rules) = &self.rules else {
            let element = block.element(index);
            return element
                .and_then(|element| block_element_content_label(element, self.names))
                .unwrap_or_else(|| element.map(|element| element.name().to_owned()).unwrap_or_default());
        };
        let ctx = blam_tags::element_label::Context { group: Some(self.group) };
        self.root
            .and_then(|root| rules.label_at_in(ctx, root, block_path, index as i64))
            .unwrap_or_else(|| rules.label_in(ctx, &[], block, index as i64))
    }

    /// The label of element `index` of the block at `block_path`, prefixed
    /// with its index. The prefix is left off a label that already starts
    /// with it: the editors' fallback is `"N. <struct name>"`, and some
    /// callbacks print the index themselves. Without the game's rules,
    /// Baboon's own content label.
    pub(in crate::app) fn label(&self, block_path: &str, block: TagBlock<'_>, index: usize) -> String {
        let Some(rules) = &self.rules else {
            return block_element_dropdown_label(block.element(index), self.names, index);
        };
        #[cfg(test)]
        DROPDOWN_LABELS_BUILT.with(|count| count.set(count.get() + 1));
        let ctx = blam_tags::element_label::Context { group: Some(self.group) };
        let label = self
            .root
            .and_then(|root| rules.label_at_in(ctx, root, block_path, index as i64))
            .unwrap_or_else(|| rules.label_in(ctx, &[], block, index as i64));
        let prefix = format!("{index}. ");
        if label.starts_with(&prefix) { label } else { prefix + &label }
    }
}

pub(in crate::app) fn block_element_dropdown_label(
    element: Option<TagStruct<'_>>,
    names: &TagNameIndex,
    index: usize,
) -> String {
    #[cfg(test)]
    DROPDOWN_LABELS_BUILT.with(|count| count.set(count.get() + 1));
    let Some(element) = element else {
        return format!("{index}.");
    };
    block_element_content_label(element, names)
        .map(|label| format!("{index}. {label}"))
        .unwrap_or_else(|| format!("{index}. {}", element.name()))
}

pub(in crate::app) fn block_element_content_label(
    element: TagStruct<'_>,
    names: &TagNameIndex,
) -> Option<String> {
    first_named_string_label(element)
        .or_else(|| first_tag_reference_label(element, names))
        .or_else(|| first_string_label(element))
        .or_else(|| first_scalar_label(element, names))
}

pub(in crate::app) fn first_tag_reference_label(
    element: TagStruct<'_>,
    names: &TagNameIndex,
) -> Option<String> {
    let parent_raw = element.raw();
    for field in element.fields() {
        match field_value_with_legacy_inline_old_string_id(field, parent_raw) {
            Some(TagFieldData::TagReference(reference))
                if reference.group_tag_and_name.is_some() =>
            {
                let label =
                    format_foundation_scalar_value(names, &TagFieldData::TagReference(reference));
                if !label.trim().is_empty() && label != "NONE" {
                    return Some(label);
                }
            }
            _ => {}
        }
        if let Some(nested) = field.as_struct()
            && let Some(label) = first_tag_reference_label(nested, names) {
                return Some(label);
            }
    }
    None
}

pub(in crate::app) fn first_named_string_label(element: TagStruct<'_>) -> Option<String> {
    let parent_raw = element.raw();
    for field in element.fields() {
        match field_value_with_legacy_inline_old_string_id(field, parent_raw) {
            Some(value) if is_name_like_field(field.name()) => {
                if let Some(label) = stringish_label(&value) {
                    return Some(label);
                }
            }
            _ => {}
        }
        if let Some(nested) = field.as_struct()
            && let Some(label) = first_named_string_label(nested) {
                return Some(label);
            }
    }

    None
}

pub(in crate::app) fn first_string_label(element: TagStruct<'_>) -> Option<String> {
    let parent_raw = element.raw();
    for field in element.fields() {
        let local_value = field_value_with_legacy_inline_old_string_id(field, parent_raw);
        if let Some(label) = local_value.as_ref().and_then(stringish_label) {
            return Some(label);
        }
        if let Some(nested) = field.as_struct()
            && let Some(label) = first_string_label(nested) {
                return Some(label);
            }
    }
    None
}

pub(in crate::app) fn first_scalar_label(
    element: TagStruct<'_>,
    names: &TagNameIndex,
) -> Option<String> {
    let parent_raw = element.raw();
    for field in element.fields() {
        match field_value_with_legacy_inline_old_string_id(field, parent_raw) {
            Some(value) if scalar_is_useful_for_block_label(&value) => {
                let value = format_foundation_scalar_value(names, &value);
                if label_has_content(&value) {
                    return Some(format!("{}: {value}", clean_field_name(field.name())));
                }
            }
            _ => {}
        }
        if let Some(nested) = field.as_struct()
            && let Some(label) = first_scalar_label(nested, names) {
                return Some(label);
            }
    }
    None
}

pub(in crate::app) fn field_value_with_legacy_inline_old_string_id(
    field: TagField<'_>,
    parent_raw: &[u8],
) -> Option<TagFieldData> {
    if let Some(value) = field.value() {
        return Some(value);
    }
    legacy_inline_old_string_id(field, parent_raw)
        .map(|string| TagFieldData::OldStringId(StringIdData { string }))
}

pub(in crate::app) fn legacy_inline_old_string_id(
    field: TagField<'_>,
    parent_raw: &[u8],
) -> Option<String> {
    if field.field_type() != TagFieldType::OldStringId {
        return None;
    }
    let offset = field.definition().offset() as usize;
    let bytes = parent_raw.get(offset..offset + 32)?;
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    let value = std::str::from_utf8(&bytes[..end]).ok()?.trim();
    if value.is_empty() {
        return None;
    }
    if !value.bytes().all(|byte| matches!(byte, 0x20..=0x7e)) {
        return None;
    }
    Some(value.to_owned())
}

pub(in crate::app) fn is_name_like_field(name: &str) -> bool {
    let clean = clean_field_name(name).to_ascii_lowercase();
    clean == "name"
        || clean.ends_with(" name")
        || clean.contains("material")
        || clean.contains("permutation")
        || clean.contains("region")
        || clean.contains("variant")
        || clean.contains("marker")
        || clean.contains("node")
}

pub(in crate::app) fn stringish_label(value: &TagFieldData) -> Option<String> {
    let raw = match value {
        TagFieldData::String(text) | TagFieldData::LongString(text) => text.as_str(),
        TagFieldData::StringId(id) | TagFieldData::OldStringId(id) => id.string.as_str(),
        _ => return None,
    };
    let label = trim_formatted_value(raw);
    label_has_content(&label).then_some(label)
}

pub(in crate::app) fn scalar_is_useful_for_block_label(value: &TagFieldData) -> bool {
    matches!(
        value,
        TagFieldData::CharEnum { name: Some(_), .. }
            | TagFieldData::ShortEnum { name: Some(_), .. }
            | TagFieldData::LongEnum { name: Some(_), .. }
            | TagFieldData::CharBlockIndex(_)
            | TagFieldData::CustomCharBlockIndex(_)
            | TagFieldData::ShortBlockIndex(_)
            | TagFieldData::CustomShortBlockIndex(_)
            | TagFieldData::LongBlockIndex(_)
            | TagFieldData::CustomLongBlockIndex(_)
            | TagFieldData::CharInteger(_)
            | TagFieldData::ShortInteger(_)
            | TagFieldData::LongInteger(_)
            | TagFieldData::ByteInteger(_)
            | TagFieldData::WordInteger(_)
            | TagFieldData::DwordInteger(_)
    )
}

pub(in crate::app) fn label_has_content(label: &str) -> bool {
    let trimmed = label.trim();
    !trimmed.is_empty() && trimmed != "NONE"
}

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
        name,
        &selected_label,
        sel,
        count,
        None, // arrays are fixed-size — capacity gate not applicable
        edit.editable,
        false, // arrays are fixed-size — no add/delete
        edit.view_scope,
        edit.tag_key,
        path_prefix,
        depth,
        array_default_open,
        open_override,
        edit.is_active_filter(),
        paste_gate,
        None,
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

/// Nearest ancestor block/array, identified by its element index. Struct
/// segments have no header to jump to, so skip them (or return `None`).
pub(in crate::app) fn parent_block_path(path: &str) -> Option<String> {
    let cut = path.rfind('/')?;
    let ancestors = &path[..cut];
    let close = ancestors.rfind(']')?;
    let open = ancestors[..close].rfind('[')?;
    Some(ancestors[..open].to_owned())
}

/// A readable breadcrumb for a block path: cleaned segments (index/ordinal
/// suffixes dropped) joined with ` › `, e.g. `regions[0]/permutations` →
/// `regions › permutations`. Backed by the engine's `TagFieldPath`.
pub(super) fn breadcrumb_for_path(path: &str) -> String {
    blam_tags::TagFieldPath::parse(path).breadcrumb()
}

/// egui-memory key holding the block path that a pending jump into `tag_key`
/// should scroll into view on the next frame.
///
/// Keyed by the tag, so a pane showing another tag with a block at the same
/// path neither scrolls to it nor consumes the request meant for this one.
pub(in crate::app) fn jump_target_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("foundation_jump_to_block", tag_key))
}

/// A parent or index-reference jump belongs to the exact tag pane that initiated it. Matching
/// block paths in another pane or editing kit must never consume this request.
pub(in crate::app) fn parent_block_jump_id(view_scope: &str, tag_key: &str) -> egui::Id {
    egui::Id::unique(("foundation_parent_block_jump", view_scope, tag_key))
}

const BLOCK_JUMP_SCROLL_LEAD: f32 = 80.0;
const BLOCK_JUMP_HIGHLIGHT_SECONDS: f64 = 1.25;

/// Give the destination some visual context instead of pinning its header to
/// the very top edge. The leading area is roughly two ordinary field rows.
fn block_jump_scroll_rect(header: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(header.left(), header.top() - BLOCK_JUMP_SCROLL_LEAD),
        header.max,
    )
}

/// Field paths produced by the renderer include exact `#ordinal` suffixes,
/// while a few older callers still provide readable paths without them.
/// Preserve concrete element indices while accepting either spelling.
fn block_paths_match(left: &str, right: &str) -> bool {
    strip_field_ordinals(left) == strip_field_ordinals(right)
}

fn strip_field_ordinals(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut ordinal = false;
    for ch in path.chars() {
        match ch {
            '#' => ordinal = true,
            '/' | '[' if ordinal => {
                ordinal = false;
                out.push(ch);
            }
            _ if ordinal => {}
            _ => out.push(ch),
        }
    }
    out
}

fn block_jump_opens_path(target: &str, candidate: &str) -> bool {
    let target = strip_node_indices(target);
    let candidate = strip_node_indices(candidate);
    candidate.is_empty()
        || target == candidate
        || (target.len() > candidate.len()
            && target.starts_with(&candidate)
            && target.as_bytes()[candidate.len()] == b'/')
}

/// egui-memory key holding the exact (indexed) field path that a pending
/// reference-jump should scroll into view and pulse on the next frame. Consumed
/// by [`draw_field`] when it draws the matching leaf.
pub(in crate::app) fn field_jump_target_id(tag_key: &str) -> egui::Id {
    egui::Id::unique(("foundation_jump_to_field", tag_key))
}

/// The paste gate for the block or array at `path_prefix`, whose elements are
/// `element_size` bytes (`None` for an array). Nothing pastes into a tag that
/// can't be edited, nor into one whose structure is locked: a paste replaces
/// whole entries, string ids and references included, which a locked writer
/// would refuse after the click.
fn clipboard_paste_gate(
    edit: &FieldEditContext<'_>,
    path_prefix: &str,
    element_size: Option<usize>,
) -> PasteGate {
    match edit.block_clipboard {
        Some(clip) if edit.editable && !edit.structure_locked => {
            clip.paste_gate(edit.game, edit.group_tag, path_prefix, element_size)
        }
        _ => PasteGate::Empty,
    }
}

/// Whether the block clipboard can paste into the block/array whose header is
/// being drawn — decided up-front so the menu mirrors exactly what the engine
/// will accept (see `blam_tags::TagBlockMut::paste_element`).
#[derive(Clone, Copy)]
pub(in crate::app) enum PasteGate {
    /// No clipboard, or a clipboard from a different group / schema position —
    /// paste is simply unavailable and needs no explanation.
    Empty,
    /// A compatible clipboard holding `n` element(s) — paste / replace enabled.
    Ready { count: usize, whole_block: bool },
    /// A clipboard targets this same block but its elements are a different
    /// on-disk size, i.e. a different struct version. Disabled with a hover so
    /// the user learns why — guards against cross-version corruption until
    /// upgrade/downgrade lands.
    VersionMismatch,
    /// A clipboard for this same block, copied from another game's tag.
    OtherGame,
}

const PASTE_OTHER_GAME: &str =
    "The copied entries come from another game's tag, whose fields can differ even where the block looks the same.";

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn draw_foundation_block_control(
    ui: &mut Ui,
    name: &str,
    selected_label: &str,
    selected_index: usize,
    count: usize,
    // Schema element-count cap (`TagBlockDefinition::max_count()`); `0` or
    // `None` means unbounded. Gates the grow buttons at capacity.
    max_count: Option<u32>,
    editable: bool,
    allow_structural: bool,
    view_scope: &str,
    tag_key: &str,
    path_salt: &str,
    depth: usize,
    default_open: bool,
    // `Some(open)` forces the open-state this frame (Search-fields filter).
    open_override: Option<bool>,
    // A filtered result can be used as an anchor into the unfiltered editor.
    show_search_jump: bool,
    // Whether the clipboard can paste here — gates the paste / replace menu
    // items and explains a blocked cross-version paste.
    paste_gate: PasteGate,
    block_size_label: Option<&str>,
    element_label: impl Fn(usize) -> String,
    add_contents: impl FnOnce(&mut Ui),
) -> BlockHeaderActions {
    let mut actions = BlockHeaderActions::default();
    // Key collapse state on the index-stripped path so a nested block/array
    // stays open/closed as the user pages through a parent element's indices
    // (matching resolve_open / search-highlight, which also ignore indices).
    // `path_salt` keeps its indexed form for the jump-to-block scroll below.
    let canonical_path = strip_node_indices(path_salt);

    let id = ui.make_persistent_id((
        "foundation_block_control",
        view_scope,
        tag_key,
        canonical_path.as_str(),
        depth,
        name,
    ));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        default_open && count > 0,
    );
    // Search-fields filter: force this block open/closed for the apply frame.
    // An empty block can never be opened.
    if let Some(open) = open_override {
        state.set_open(open && count > 0);
    }
    // A block-index "Go to" can target a block hidden under one or more
    // collapsed containers. Force every ancestor and the target block itself
    // open until the target header consumes the one-shot jump below.
    let parent_jump_id = parent_block_jump_id(view_scope, tag_key);
    let (pending_jump_id, pending_jump) = ui.data(|data| {
        if let Some(path) = data.get_temp::<String>(parent_jump_id) {
            (parent_jump_id, Some(path))
        } else {
            (jump_target_id(tag_key), data.get_temp::<String>(jump_target_id(tag_key)))
        }
    });
    if pending_jump
        .as_deref()
        .is_some_and(|target| block_jump_opens_path(target, path_salt))
    {
        state.set_open(count > 0);
    }
    if count == 0 && state.is_open() {
        state.set_open(false);
    }

    add_foundation_header_spacing(ui);
    let row_width = ui.available_width();
    let narrow = row_width < 900.0;
    let toolbar_width = (row_width - 16.0).max(1.0);
    let inline_structural = allow_structural
        && (!narrow || toolbar_width >= 96.0 + 7.0 * (ICON_BUTTON_SIZE.x + 4.0) + 4.0);
    let size_label_width = if narrow {
        block_size_label.map(|label| ui.painter().layout_no_wrap(label.to_owned(),
            FontId::monospace(TextStyle::Small.resolve(ui.style()).size), subtle_dark()).size().x
            .min(toolbar_width * 0.35)).unwrap_or(0.0)
    } else { 0.0 };
    let row_height = 40.0;
    let (mut row_rect, _) = ui.allocate_exact_size(Vec2::new(row_width, row_height), Sense::hover());
    let header_fill = foundation_block_bar();
    let header_background = ui.painter().add(egui::Shape::Noop);

    let jump_highlight_id = ui.make_persistent_id((
        "foundation_block_jump_highlight",
        view_scope,
        tag_key,
        path_salt,
        depth,
        name,
    ));
    let now = ui.input(|input| input.time);

    // Bring a navigation target's header into view and clear the pending request.
    if pending_jump
        .as_deref()
        .is_some_and(|target| block_paths_match(target, path_salt))
    {
        ui.scroll_to_rect(block_jump_scroll_rect(row_rect), Some(egui::Align::Min));
        ui.data_mut(|d| {
            d.remove::<String>(pending_jump_id);
            d.insert_temp(jump_highlight_id, now + BLOCK_JUMP_HIGHLIGHT_SECONDS);
        });
        ui.ctx().request_repaint();
    }

    let highlight_until = ui.data(|data| data.get_temp::<f64>(jump_highlight_id));
    let highlight_was_set = highlight_until.is_some();
    let jump_highlight_strength = highlight_until
        .map(|until| ((until - now) / BLOCK_JUMP_HIGHLIGHT_SECONDS).clamp(0.0, 1.0))
        .unwrap_or(0.0);
    if jump_highlight_strength > 0.0 {
        ui.ctx().request_repaint();
    } else if highlight_was_set {
        // Only a highlight that was there is taken away: a write to egui's
        // memory every frame for every block header otherwise.
        ui.data_mut(|data| data.remove::<f64>(jump_highlight_id));
    }

    // At-capacity / empty gating mirrors Guerilla's enable rules.
    let (can_edit, has_sel, at_capacity, capacity_hint) =
        prepare_block_control_availability(editable, allow_structural, count, max_count);
    let mut selector_active = false;

    // Paint controls inside the already-reserved row without changing the
    // parent's cursor; otherwise the 8pt bottom padding is lost.
    let parent_block = parent_block_path(path_salt);
    let jump_space = if parent_block.is_some() { ICON_BUTTON_SIZE.x + 4.0 } else { 0.0 };
    let mut controls_rect = row_rect.shrink(8.0);
    if !narrow { controls_rect.max.x -= jump_space; }
    let mut header_ui = ui.new_child(egui::UiBuilder::new().max_rect(controls_rect));
    header_ui.spacing_mut().item_spacing = Vec2::new(4.0, if narrow { HEADER_ROW_GAP } else { 0.0 });
    header_ui.with_layout(egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(narrow), |ui| {
        let mut title_row = |ui: &mut Ui| {
        // The containing block body already supplies the nesting indent.
        let toggle = foundation_header_toggle_cell(ui, state.is_open(), count > 0);
        if toggle.clicked() && count > 0 {
            state.toggle(ui);
        }
        ui.add_space(HEADER_TITLE_GAP - ui.spacing().item_spacing.x);
        let block_title = foundation_block_title(name);
        let (name_rect, name_label) =
            ui.allocate_exact_size(Vec2::new(if narrow { (ui.available_width() - if show_search_jump { ICON_BUTTON_SIZE.x + ui.spacing().item_spacing.x } else { 0.0 } - if size_label_width > 0.0 { size_label_width + ui.spacing().item_spacing.x } else { 0.0 }).max(1.0) } else { 190.0 }, 24.0), Sense::click());
        let block_title_font = bold_font(12.5);
        if jump_highlight_strength > 0.0 {
            let galley = ui.painter().layout_no_wrap(
                block_title.clone(),
                block_title_font.clone(),
                foundation_block_text(),
            );
            let highlight_rect = egui::Rect::from_center_size(
                egui::pos2(
                    name_rect.left() + galley.size().x * 0.5,
                    name_rect.center().y,
                ),
                galley.size() + Vec2::new(7.0, 4.0),
            );
            ui.painter().rect_filled(
                highlight_rect,
                2.0,
                Color32::from_rgba_unmultiplied(
                    255,
                    220,
                    70,
                    (180.0 * jump_highlight_strength) as u8,
                ),
            );
        }
        paint_findable_text(
            ui,
            name_rect.left_center(),
            Align2::LEFT_CENTER,
            &truncate_for_cell(&block_title, name_rect.width()),
            block_title_font,
            foundation_block_text(),
            FindTargetKind::Block,
        );
        // Right-click the block name → copy / paste menu. Copy actions are
        // read-only and available for any element collection (including
        // fixed-size arrays); the size/content-changing paste & replace
        // actions are gated behind `allow_structural`.
        let name_label = name_label.on_hover_text(format!("{block_title}\nRight-click for block options"));
        context_menu(&name_label, |ui| {
            draw_block_header_menu(ui, count, max_count, allow_structural, editable, paste_gate, &mut actions);
        });
        if show_search_jump
            && icon_button(
                ui,
                ButtonIcon::JumpTo,
                "Clear search and jump to this block",
                true,
                foundation_jump_cyan(),
            )
            .clicked()
        {
            ui.data_mut(|data| {
                data.insert_temp(
                    find_filter_block_jump_id(view_scope, tag_key),
                    path_salt.to_owned(),
                )
            });
        }
        if narrow && let Some(size_label) = block_size_label {
            ui.add_sized(Vec2::new(size_label_width, 24.0),
                egui::Label::new(RichText::new(size_label).color(subtle_dark()).monospace().small()).truncate())
                .on_hover_text(format!("Block memory usage: elements × element byte size\n{size_label}"));
        }
        };
        if narrow {
            // Keep disclosure and title together in a non-wrapping
            // first row. The selector and edit controls share the row below it.
            ui.allocate_ui_with_layout(Vec2::new((toolbar_width - jump_space).max(1.0), 24.0),
                egui::Layout::left_to_right(egui::Align::Center), &mut title_row);
        } else {
            title_row(ui);
        }
        let mut toolbar_row = |ui: &mut Ui| {
        // Keep the previous arrow directly beside the selected
        // reference, with the next arrow following it.
        if foundation_header_stepper_clicked(ui, "<", has_sel && selected_index > 0) {
            actions.new_selection = Some(selected_index.saturating_sub(1));
        }

        // Instance selector dropdown — built lazily (only when open).
        let combo_width = if narrow {
            let button_count = 3 + if inline_structural { 4 } else { 0 };
            (toolbar_width - button_count as f32 * (ICON_BUTTON_SIZE.x + ui.spacing().item_spacing.x)
                - ui.spacing().item_spacing.x).max(1.0)
        }
            else { foundation_selected_width(row_width) };
        {
            // Include the count so changed blocks retire the popup's old sizing.
            let popup_id = ui.make_persistent_id((
                "block_instance",
                view_scope,
                tag_key,
                path_salt,
                depth,
                count,
            ));
            let (response, selection, popup_open) = searchable_block_selector(
                ui,
                popup_id,
                selected_label,
                selected_index,
                count,
                combo_width,
                &element_label,
            );
            if let Some(index) = selection {
                actions.new_selection = Some(index);
            }
            // Search owns keyboard input while the popup is open.
            selector_active |= !popup_open
                && selector_takes_arrow_keys(
                    response.hovered(),
                    response.has_focus(),
                    ui.memory(|memory| memory.focused().is_some()),
                );
            let wheel_delta = dropdown_wheel_delta(ui, &response, popup_open);
            if let Some(delta) = wheel_delta
                && let Some(next) = combo_scroll_next_index(selected_index, count, delta) {
                    actions.new_selection = Some(next);
                }
        }

        // Next stepper follows the selected reference string.
        if foundation_header_stepper_clicked(ui, ">", has_sel && selected_index + 1 < count) {
            actions.new_selection = Some(selected_index + 1);
        }

        if !narrow && let Some(size_label) = block_size_label {
            ui.label(
                RichText::new(size_label)
                    .color(subtle_dark())
                    .monospace()
                    .small(),
            )
            .on_hover_text("Block memory usage: elements × element byte size");
        }

        // Double the normal gap between entry navigation and block actions.
        ui.add_space(ui.spacing().item_spacing.x);

        // Structural edit buttons — only for variable-count blocks. Arrays
        // are fixed-size, so the count-changing actions don't apply and the
        // buttons are omitted entirely. The grow actions (Add / Insert /
        // Duplicate) are disabled once the block hits its schema cap.
        if inline_structural {
            let hint = capacity_hint.as_deref();
            if foundation_header_button_clicked_hint(ui, "Add", can_edit && !at_capacity, hint) {
                actions.add = true;
            }
            if foundation_header_button_clicked_hint(
                ui,
                "Insert",
                can_edit && has_sel && !at_capacity,
                hint,
            ) {
                actions.insert = true;
            }
            if foundation_header_button_clicked_hint(
                ui,
                "Duplicate",
                can_edit && has_sel && !at_capacity,
                hint,
            ) {
                actions.duplicate = true;
            }
            if foundation_header_button_clicked(ui, "Delete", can_edit && has_sel) {
                actions.delete = true;
            }
        }
        icon_menu_button(ui, ButtonIcon::Other, "Other block options", |ui| {
            if allow_structural && !inline_structural {
                draw_block_compact_actions(ui, can_edit, has_sel, at_capacity, capacity_hint.as_deref(), &mut actions);
                ui.separator();
            }
            draw_block_header_menu(
                ui, count, max_count, allow_structural, editable, paste_gate, &mut actions,
            );
        });
        };
        if narrow {
            ui.allocate_ui_with_layout(Vec2::new(toolbar_width, 24.0),
                egui::Layout::left_to_right(egui::Align::Center), &mut toolbar_row);
        } else {
            toolbar_row(ui);
        }
    });

    // Parent navigation stays anchored to the top-right in both layouts.
    if let Some(parent) = parent_block {
        let jump_rect = egui::Rect::from_min_size(
            egui::pos2(row_rect.right() - 8.0 - ICON_BUTTON_SIZE.x, row_rect.top() + 8.0), ICON_BUTTON_SIZE);
        let mut jump_ui = ui.new_child(egui::UiBuilder::new().id_salt(id.with("parent_jump"))
            .max_rect(jump_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let jump = icon_button(
            &mut jump_ui, ButtonIcon::JumpUp, "Jump to parent block", true, foundation_block_text(),
        ).on_hover_text(format!("Jump to parent block\n{}", breadcrumb_for_path(path_salt)));
        if jump.clicked() {
            ui.data_mut(|d| d.insert_temp(parent_jump_id, parent));
            ui.ctx().request_repaint();
        }
    }

    // Stacking adds a toolbar row. Extend the reserved header before
    // drawing its body so the background, jump targets and scroll extent agree.
    let bottom = header_ui.min_rect().bottom() + 8.0;
    if bottom > row_rect.bottom() {
        ui.add_space(bottom - row_rect.bottom());
        row_rect.max.y = bottom;
    }
    if has_sel && selector_active {
        let navigation_delta = ui.input(|input| {
            if input.key_pressed(egui::Key::ArrowUp) {
                -1
            } else if input.key_pressed(egui::Key::ArrowDown) {
                1
            } else {
                0
            }
        });
        if count > 1 {
            if navigation_delta < 0 && selected_index > 0 {
                actions.new_selection = Some(selected_index - 1);
            } else if navigation_delta > 0 && selected_index + 1 < count {
                actions.new_selection = Some(selected_index + 1);
            }
        }
    }

    // An empty block is drawn closed, but that is not the user's choice:
    // keep no state for it, so its default applies once it has entries
    // rather than a stored "closed" hiding the element just added.
    if count > 0 { state.store(ui.ctx()); } else { state.remove(ui.ctx()); }
    let body_response = if count > 0 && state.openness(ui.ctx()) > 0.0 {
        ui.add_space(-ui.spacing().item_spacing.y);
        state.show_body_unindented(ui, |ui| {
            Frame::NONE
                .fill(foundation_group_bg())
                .corner_radius(foundation_body_rounding())
                .inner_margin(foundation_body_margin())
                // Render the body inline — no nested ScrollArea. The single outer
                // ScrollArea in `draw_tag_fields_scroll` owns all scrolling, so a
                // block element expands to its full height instead of growing an
                // inner scrollbar (which also let cross-boundary scroll-to fail).
                .show(ui, add_contents);
        })
    } else {
        None
    };
    let joined_to_body = body_response.is_some();
    ui.painter().set(
        header_background,
        egui::Shape::rect_filled(
            row_rect,
            foundation_header_rounding(joined_to_body),
            header_fill,
        ),
    );
    paint_header_row_lines(ui, row_rect, joined_to_body);
    let container_rect = body_response.map_or(row_rect, |body| {
        egui::Rect::from_min_max(
            row_rect.min,
            egui::pos2(row_rect.max.x, body.response.rect.max.y),
        )
    });
    ui.painter().rect_stroke(
        container_rect,
        FOUNDATION_CONTAINER_RADIUS,
        Stroke::new(1.0_f32, foundation_block_edge()),
        egui::StrokeKind::Middle,
    );

    finish_foundation_container_spacing(ui, container_rect);
    actions
}

/// The gap between a stacked header's rows of buttons, so each row is a
/// header row high: 24 of button, 8 of padding either side.
const HEADER_ROW_GAP: f32 = 16.0;

/// A line under each of a header's 40-high rows: between stacked rows, and
/// under the last when the body is open beneath it.
fn paint_header_row_lines(ui: &Ui, header: egui::Rect, joined_to_body: bool) {
    let stroke = Stroke::new(1.0_f32, foundation_block_edge());
    let mut y = header.top() + 40.0;
    while y < header.bottom() - 1.0 {
        ui.painter().hline(header.x_range(), y, stroke);
        y += 40.0;
    }
    if joined_to_body {
        ui.painter().hline(header.x_range(), header.bottom(), stroke);
    }
}

fn draw_block_compact_actions(
    ui: &mut Ui, can_edit: bool, has_selection: bool, at_capacity: bool,
    capacity_hint: Option<&str>, actions: &mut BlockHeaderActions,
) {
    for (icon_key, label, enabled, target) in [
        ("Add", "Add Entry", can_edit && !at_capacity, &mut actions.add),
        ("Insert", "Insert Entry", can_edit && has_selection && !at_capacity, &mut actions.insert),
        ("Duplicate", "Duplicate Entry", can_edit && has_selection && !at_capacity, &mut actions.duplicate),
        ("Delete", "Delete Entry", can_edit && has_selection, &mut actions.delete),
    ] {
        let response = icon_text_button(ui, icon_for_foundation_button(icon_key).unwrap(), label, enabled);
        if response.clicked() {
            *target = true;
            close_menu(ui);
        }
        if at_capacity && matches!(icon_key, "Add" | "Insert" | "Duplicate")
            && let Some(hint) = capacity_hint
        {
            response.on_disabled_hover_text(hint);
        }
    }
}

/// Shared by the block title's context menu and its visible Other button.
fn draw_block_header_menu(
    ui: &mut Ui,
    count: usize,
    max_count: Option<u32>,
    allow_structural: bool,
    editable: bool,
    paste_gate: PasteGate,
    actions: &mut BlockHeaderActions,
) {
    let capacity = crate::core::document::ops::block_capacity(max_count);
    let fits = |new_count: usize| crate::core::document::ops::block_count_fits(max_count, count, new_count);
    let copied_count = match paste_gate {
        PasteGate::Ready { count, .. } => Some(count),
        _ => None,
    };
    if allow_structural {
        if icon_text_button(ui, ButtonIcon::TableView, "Reorganize Entries", editable).clicked() {
            actions.reorganize = true;
            close_menu(ui);
        }
        ui.separator();
    }
    if icon_text_button(ui, ButtonIcon::Copy, "Copy Entry", count > 0).clicked() {
        actions.copy = true;
        close_menu(ui);
    }
    if icon_text_button(ui, ButtonIcon::Copy, "Copy Entire Block", count > 0).clicked() {
        actions.copy_block = true;
        close_menu(ui);
    }
    // In-place replacement also works for fixed-size arrays. Insertion and
    // replacement of the whole collection remain variable-count block actions.
    if allow_structural || matches!(paste_gate, PasteGate::Ready { .. }) {
        ui.separator();
        if allow_structural {
            let response = icon_text_button(ui, ButtonIcon::Paste, "Paste",
                editable && capacity != Some(1)
                    && copied_count.is_some_and(|n| fits(count.saturating_add(n))));
            if response.clicked() {
                actions.paste = true;
                close_menu(ui);
            }
            match paste_gate {
                PasteGate::Ready { count: n, .. } => {
                    let hint = if capacity == Some(1) {
                        "This block allows one entry. Use Paste to Replace instead.".to_owned()
                    } else if !fits(count.saturating_add(n)) {
                        format!("Pasting {n} entries would exceed this block's maximum of {}.", capacity.unwrap())
                    } else {
                        format!("Insert {n} clipboard entries")
                    };
                    response.on_hover_text(&hint).on_disabled_hover_text(&hint);
                }
                PasteGate::VersionMismatch => {
                    response.on_disabled_hover_text(
                        "Clipboard entry is a different struct version \
                         (different on-disk size) — pasting across versions \
                         would corrupt the tag. Upgrade/downgrade between \
                         versions isn't supported yet.",
                    );
                }
                PasteGate::OtherGame => {
                    response.on_disabled_hover_text(PASTE_OTHER_GAME);
                }
                PasteGate::Empty => {
                    response.on_disabled_hover_text("Copy a compatible entry or block first.");
                }
            }
        }
        let replacement = match paste_gate {
            PasteGate::Ready { count: n, whole_block: true } if allow_structural && fits(n) => Some(true),
            PasteGate::Ready { count: 1, whole_block: false }
                if (count > 0 && fits(count)) || (allow_structural && count == 0 && capacity == Some(1)) => Some(false),
            _ => None,
        };
        let hint = match paste_gate {
            PasteGate::Empty => "Copy a compatible entry or block first.",
            PasteGate::VersionMismatch => "Clipboard entries use a different struct version and cannot be pasted here.",
            PasteGate::OtherGame => PASTE_OTHER_GAME,
            PasteGate::Ready { count: n, .. } if !fits(n) =>
                "The copied entries exceed this block's maximum entry count",
            PasteGate::Ready { whole_block: false, .. } if count == 0 && capacity == Some(1) =>
                "Fill this single-entry block with the copied entry",
            PasteGate::Ready { whole_block: true, .. } if !allow_structural =>
                "A whole block cannot replace an entry in a fixed-size array",
            PasteGate::Ready { whole_block: true, .. } =>
                "Replace the entire block; known references to its old entries will be cleared",
            _ => "Replace the selected entry with the copied entry",
        };
        let label = match paste_gate {
            PasteGate::Ready { whole_block: true, .. } => "Paste to Replace Block",
            PasteGate::Ready { whole_block: false, .. } => "Paste to Replace Entry",
            _ => "Paste to Replace",
        };
        if icon_text_button(ui, ButtonIcon::Replace, label, editable && replacement.is_some())
            .on_hover_text(hint).on_disabled_hover_text(hint).clicked()
        {
            if replacement == Some(true) {
                actions.replace_block = true;
            } else if count == 0 {
                // A single-entry block can be filled through replacement when empty.
                actions.paste = true;
            } else {
                actions.replace_element = true;
            }
            close_menu(ui);
        }
    }
    ui.separator();
    if ui.add_enabled(count > 0, egui::Button::new("Copy Block as TSV"))
        .on_hover_text("Copy all entries as tab-separated rows (Excel)").clicked()
    {
        actions.copy_block_tsv = true;
        close_menu(ui);
    }
    if allow_structural {
        if ui.add_enabled(editable && count > 0, egui::Button::new("Update Entries from TSV…"))
            .on_hover_text("Change this block's entries from tab-separated rows, such as a copy edited in a spreadsheet. \
                Only the columns pasted change; nested blocks and other fields stay as they are.").clicked()
        {
            actions.paste_tsv = true;
            close_menu(ui);
        }
        ui.separator();
        if icon_text_button(ui, ButtonIcon::Garbage, "Delete All", editable && count > 0).clicked() {
            actions.delete_all = true;
            close_menu(ui);
        }
    }
}

fn prepare_block_control_availability(
    editable: bool,
    allow_structural: bool,
    count: usize,
    max_count: Option<u32>,
) -> (bool, bool, bool, Option<String>) {
    let can_edit = editable && allow_structural;
    let has_sel = count > 0;
    // `max_count` of 0 in the schema means "unbounded".
    let capacity = crate::core::document::ops::block_capacity(max_count);
    let at_capacity = capacity.is_some_and(|m| count >= m);
    let capacity_hint = capacity
        .filter(|_| at_capacity)
        .map(|m| format!("Block is at its schema maximum of {m} element(s)"));
    (can_edit, has_sel, at_capacity, capacity_hint)
}

pub(in crate::app) fn consume_mouse_wheel(ui: &Ui) {
    consume_mouse_wheel_ctx(ui.ctx());
}

fn consume_mouse_wheel_ctx(ctx: &egui::Context) {
    ctx.input_mut(|input| {
        input
            .events
            .retain(|event| !matches!(event, egui::Event::MouseWheel { .. }));
        input.smooth_scroll_delta = Vec2::ZERO;
    });
}

/// This frame's unsmoothed wheel travel in points, summed from the raw
/// `MouseWheel` events. egui 0.36 dropped `InputState::raw_scroll_delta`;
/// this rebuilds it the way egui maps a wheel event: line units scaled by
/// `line_scroll_speed`, page units by the screen height, and a wheel turned
/// with the horizontal-scroll modifier (Shift) moving sideways only.
pub(in crate::app) fn raw_wheel_delta(input: &egui::InputState, options: &egui::InputOptions) -> Vec2 {
    input
        .events
        .iter()
        .filter_map(|event| match event {
            egui::Event::MouseWheel {
                unit,
                delta,
                modifiers,
                ..
            } => {
                let delta = match unit {
                    egui::MouseWheelUnit::Point => *delta,
                    egui::MouseWheelUnit::Line => *delta * options.line_scroll_speed,
                    egui::MouseWheelUnit::Page => *delta * input.content_rect().height(),
                };
                let horizontal = modifiers.matches_any(options.horizontal_scroll_modifier);
                let vertical = modifiers.matches_any(options.vertical_scroll_modifier);
                Some(if horizontal && !vertical {
                    egui::vec2(delta.x + delta.y, 0.0)
                } else if vertical && !horizontal {
                    egui::vec2(0.0, delta.x + delta.y)
                } else {
                    delta
                })
            }
            _ => None,
        })
        .fold(Vec2::ZERO, |sum, delta| sum + delta)
}

fn input_options(ctx: &egui::Context) -> egui::InputOptions {
    ctx.options(|options| options.input_options)
}

/// Scale this frame's wheel/trackpad scrolling by the user's scroll speed.
///
/// Only `smooth_scroll_delta` is scaled: it is what every `ScrollArea` (and
/// the tab bar's wheel) moves by. The model and bitmap viewports zoom on the
/// raw wheel events, read through `raw_wheel_delta`, which this scaling does
/// not touch, so the setting cannot change how fast they zoom. egui spreads a wheel notch over several frames and hands
/// out a slice per frame, so scaling each slice scales the whole notch.
/// Called once per frame, before any pane draws.
pub(in crate::app) fn apply_scroll_speed(ctx: &egui::Context, scroll_speed: f32) {
    if scroll_speed != 1.0 {
        ctx.input_mut(|input| input.smooth_scroll_delta *= scroll_speed);
    }
}

pub(in crate::app) fn set_combo_scroll_cycle_enabled(ctx: &egui::Context, enabled: bool) {
    ctx.data_mut(|data| data.insert_temp(combo_scroll_cycle_enabled_id(), enabled));
}

fn combo_scroll_cycle_enabled(ui: &Ui) -> bool {
    ui.data(|data| {
        data.get_temp::<bool>(combo_scroll_cycle_enabled_id())
            .unwrap_or(true)
    })
}

/// How tall a combo popup may grow before it scrolls. Generous enough that
/// ordinary lists size to their contents, while a block with hundreds of
/// elements still gets a scrollable popup rather than a full-screen one.
pub(in crate::app) const COMBO_POPUP_MAX_HEIGHT: f32 = 420.0;

/// True on the first frame a combo popup is drawn, so a caller can reveal the
/// selected row exactly once. Scrolling on every frame would fight the user's
/// own scrolling and the wheel-cycling above.
///
/// The popup's `Ui` id is stable while it stays open, and the popup only draws
/// while open, so a gap in the pass counter means it was closed in between.
/// That distinguishes "just opened" from "still open" without threading state
/// through any of the call sites.
pub(in crate::app) fn combo_popup_just_opened(ui: &Ui) -> bool {
    let id = ui.scope_id().with("combo_popup_last_pass");
    let now = ui.ctx().cumulative_pass_nr();
    let last = ui.data(|data| data.get_temp::<u64>(id));
    ui.data_mut(|data| data.insert_temp(id, now));
    !matches!(last, Some(previous) if previous + 1 >= now)
}

/// What an open block popup lists: each element's label and its lowercased
/// search text.
#[derive(Clone)]
struct PopupElementLabels {
    last_pass: u64,
    labels: std::sync::Arc<Vec<(String, String)>>,
}

/// Every element's label for an open block popup, with its lowercased search
/// text, built when the popup opens rather than on every frame it stays open:
/// a label is a field walk or a rule evaluation, and scenario palettes and
/// placements have thousands of elements. Built again when the element count
/// changes, or when the selected element's label no longer matches (an undo
/// while the popup is up), which costs one label a frame to check.
fn popup_element_labels(
    ui: &Ui,
    cache_id: egui::Id,
    count: usize,
    selected_index: usize,
    element_label: &impl Fn(usize) -> String,
) -> std::sync::Arc<Vec<(String, String)>> {
    let now = ui.ctx().cumulative_pass_nr();
    let cached = ui.data(|data| data.get_temp::<PopupElementLabels>(cache_id));
    let still_open = |cached: &PopupElementLabels| cached.last_pass + 1 >= now;
    let labels = match cached {
        Some(cached)
            if still_open(&cached)
                && cached.labels.len() == count
                && cached
                    .labels
                    .get(selected_index)
                    .is_none_or(|(label, _)| *label == element_label(selected_index)) =>
        {
            cached.labels
        }
        _ => std::sync::Arc::new(
            (0..count)
                .map(|index| {
                    let label = element_label(index);
                    let lower = label.to_lowercase();
                    (label, lower)
                })
                .collect(),
        ),
    };
    ui.data_mut(|data| {
        data.insert_temp(cache_id, PopupElementLabels { last_pass: now, labels: labels.clone() })
    });
    labels
}

/// Animation Player-style picker with a fixed search field and scrollable rows.
/// Labels are only built while open; filtered rows retain their block indices.
#[allow(clippy::too_many_arguments)]
fn searchable_block_selector(
    ui: &mut Ui,
    popup_id: egui::Id,
    selected_label: &str,
    selected_index: usize,
    count: usize,
    width: f32,
    element_label: &impl Fn(usize) -> String,
) -> (egui::Response, Option<usize>, bool) {
    searchable_block_selector_with_none(
        ui,
        popup_id,
        selected_label,
        selected_index,
        count,
        width,
        element_label,
        None,
    )
}

/// `usize::MAX` represents the optional unassigned reference row.
#[allow(clippy::too_many_arguments)]
fn searchable_block_selector_with_none(
    ui: &mut Ui,
    popup_id: egui::Id,
    selected_label: &str,
    selected_index: usize,
    count: usize,
    width: f32,
    element_label: &impl Fn(usize) -> String,
    none_label: Option<&str>,
) -> (egui::Response, Option<usize>, bool) {
    let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let response = picker_button(
        ui,
        popup_id,
        selected_label,
        Some(count),
        width,
        foundation_block_text(),
        count > 0 || none_label.is_some(),
    );
    let just_opened = response.clicked() && !open;
    if response.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }
    let popup_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let mut selection = None;
    // Open while its id is open in memory, as the button above toggles it;
    // left alone, a popup built from a response is always open.
    egui::Popup::from_response(&response)
        .id(popup_id)
        .open_memory(None)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            picker_popup_width(ui, &response);
            let filter_id = popup_id.with("entry_search");
            // Each opening starts unfiltered, as the string pickers do: the
            // search last typed would otherwise still hide entries, and the
            // selected one would not be scrolled to.
            let mut filter = if just_opened {
                String::new()
            } else {
                ui.data(|data| data.get_temp::<String>(filter_id)).unwrap_or_default()
            };
            let filter_changed =
                picker_search_field(ui, &mut filter, "Search Entries", just_opened);
            ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
            ui.separator();
            let query = filter.trim().to_lowercase();
            let labels =
                popup_element_labels(ui, popup_id.with("element_labels"), count, selected_index, element_label);
            picker_results(ui, COMBO_POPUP_MAX_HEIGHT, filter_changed, |ui| {
                let mut shown = 0;
                if let Some(label) = none_label
                    && (query.is_empty() || label.to_lowercase().contains(&query))
                {
                    shown += 1;
                    let row = ui.selectable_label(selected_index == usize::MAX, label);
                    if just_opened && query.is_empty() && selected_index == usize::MAX {
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                    if row.clicked() {
                        selection = Some(usize::MAX);
                        egui::Popup::close_id(ui.ctx(), popup_id);
                    }
                }
                for (index, (label, lower)) in labels.iter().enumerate() {
                    if !query.is_empty() && !lower.contains(&query) {
                        continue;
                    }
                    shown += 1;
                    let row = ui.selectable_label(index == selected_index, label.as_str());
                    if just_opened && query.is_empty() && index == selected_index {
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                    if row.clicked() {
                        selection = Some(index);
                        egui::Popup::close_id(ui.ctx(), popup_id);
                    }
                }
                if shown == 0 {
                    ui.label(RichText::new("No entries match.").color(subtle_dark()));
                }
            });
        });
    (response, selection, popup_open)
}

pub(in crate::app) fn combo_box_with_scroll<R>(
    ui: &mut Ui,
    combo: ValueComboBox,
    add_contents: impl FnOnce(&mut ValueComboUi<'_>) -> R,
) -> (egui::InnerResponse<Option<R>>, Option<i32>) {
    let response = combo_box_sized(ui, combo, add_contents);
    let popup_open = response.inner.is_some();
    let delta = dropdown_wheel_delta(ui, &response.response, popup_open);
    (response, delta)
}

/// [`combo_box_with_scroll`] without the wheel: the same box, for a dropdown a
/// turn of the wheel must not change (one showing a default it does not hold).
pub(in crate::app) fn combo_box_sized<R>(
    ui: &mut Ui,
    combo: ValueComboBox,
    add_contents: impl FnOnce(&mut ValueComboUi<'_>) -> R,
) -> egui::InnerResponse<Option<R>> {
    ui
        .scope(|ui| {
            ui.spacing_mut().interact_size.y = BUTTON_HEIGHT;
            ui.spacing_mut().button_padding.y = 2.0;
            // egui sizes a combo popup to its contents and only scrolls once
            // they exceed `combo_height`, so this is the clamp -- not a fixed
            // height. The stock 200pt starts scrolling after a handful of rows,
            // which hides entries that are simply below the fold: a block's
            // instance selector would scroll rather than grow the moment an
            // element was added.
            ui.spacing_mut().combo_height = COMBO_POPUP_MAX_HEIGHT;
            combo.height(COMBO_POPUP_MAX_HEIGHT).show_ui(ui, add_contents)
        })
        .inner
}

/// Whether a block's closed instance selector pages with Up and Down: when it
/// has keyboard focus, or the pointer rests on it while nothing else has. A
/// focused text box elsewhere reads the same arrow keys without consuming
/// them, so paging then would move its caret and switch the element at once.
fn selector_takes_arrow_keys(hovered: bool, focused: bool, anything_focused: bool) -> bool {
    focused || (hovered && !anything_focused)
}

pub(in crate::app) fn combo_scroll_next_index(
    current: usize,
    len: usize,
    delta: i32,
) -> Option<usize> {
    if len == 0 || delta == 0 {
        return None;
    }

    let delta = delta.signum();
    let current = current.min(len - 1);
    let next = (current as i32 + delta).clamp(0, len as i32 - 1) as usize;
    (next != current).then_some(next)
}

pub(in crate::app) fn combo_scroll_next_i64(
    current: i64,
    min: i64,
    max: i64,
    delta: i32,
) -> Option<i64> {
    if min > max || delta == 0 {
        return None;
    }
    let delta = delta.signum() as i64;
    // A value outside the range (a stale block index, an unset enum) moves to
    // the nearest end when turned towards the range, rather than stepping on
    // from that end and skipping it.
    if current < min {
        return (delta > 0).then_some(min);
    }
    if current > max {
        return (delta < 0).then_some(max);
    }
    let next = (current + delta).clamp(min, max);
    (next != current).then_some(next)
}

pub(in crate::app) fn dropdown_wheel_delta(
    ui: &Ui,
    response: &egui::Response,
    popup_open: bool,
) -> Option<i32> {
    if popup_open || !combo_scroll_cycle_enabled(ui) {
        return None;
    }
    // Geometry alone includes buttons behind an open popup. Use egui's
    // hit-testing so only an exposed, interactive dropdown can take the wheel.
    if !response.hovered() {
        return None;
    }
    // Hovering is not enough. A wheel gesture belongs to whoever it started on,
    // and a gesture that began as panel scrolling keeps the wheel for its whole
    // duration -- otherwise scrolling down a tag silently retunes every dropdown
    // that passes under the cursor, which is exactly what it did.
    if !claim_wheel_gesture(ui.ctx(), response.id) {
        return None;
    }
    let delta = wheel_event_delta_from_context(ui.ctx());
    consume_mouse_wheel(ui);
    if delta == 0 {
        return None;
    }
    Some(delta)
}

/// Who the in-flight wheel gesture belongs to.
#[derive(Clone, Copy, PartialEq)]
enum WheelOwner {
    /// A gesture is in flight and nothing has claimed it yet, because the frame
    /// it started on has not finished drawing.
    Undecided,
    /// A widget that acts on the wheel itself — a dropdown cycling, a
    /// viewport zooming — claimed it and keeps it until the gesture ends.
    Widget(egui::Id),
    /// Nothing claimed it, so it is panel scrolling and stays that way.
    Panel,
}

#[derive(Clone, Copy)]
struct WheelGesture {
    /// When a wheel event was last seen. A quiet gap ends the gesture.
    last: f64,
    owner: WheelOwner,
}

/// How long the wheel must be still before the next event starts a new gesture.
///
/// Long enough to span the gaps between physical wheel detents, short enough
/// that deliberately stopping and pointing at a dropdown starts a fresh one.
const WHEEL_GESTURE_GAP: f64 = 0.25;

fn wheel_gesture_id() -> egui::Id {
    egui::Id::unique("wheel_gesture")
}

fn wheel_is_turning(ctx: &egui::Context) -> bool {
    ctx.input(|input| {
        input
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
    })
}

/// Open a wheel gesture, or continue the one already in flight. Call once per
/// frame **before** anything that might claim the wheel.
pub(in crate::app) fn begin_wheel_gesture(ctx: &egui::Context) {
    if !wheel_is_turning(ctx) {
        return;
    }
    let now = ctx.input(|input| input.time);
    let previous = ctx.data(|data| data.get_temp::<WheelGesture>(wheel_gesture_id()));
    let owner = match previous {
        Some(g) if now - g.last <= WHEEL_GESTURE_GAP => g.owner,
        // First event after a quiet spell: a new gesture, up for grabs.
        _ => WheelOwner::Undecided,
    };
    ctx.data_mut(|data| data.insert_temp(wheel_gesture_id(), WheelGesture { last: now, owner }));
}

/// Settle an unclaimed gesture as panel scrolling. Call once per frame **after**
/// everything that might claim the wheel.
///
/// This is what makes ownership sticky: a gesture nothing claimed on its first
/// frame is the panel's, and stays the panel's even when the cursor later slides
/// over a dropdown.
pub(in crate::app) fn end_wheel_gesture(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        if let Some(gesture) = data.get_temp::<WheelGesture>(wheel_gesture_id())
            && gesture.owner == WheelOwner::Undecided {
                data.insert_temp(
                    wheel_gesture_id(),
                    WheelGesture {
                        owner: WheelOwner::Panel,
                        ..gesture
                    },
                );
            }
    });
}

/// The wheel's vertical travel this frame, for a viewport that zooms on it.
///
/// Like a dropdown, a viewport may only take a wheel gesture that began on
/// it: one that started as panel scrolling keeps scrolling the panel when the
/// cursor slides over the viewport, instead of the viewport stealing it to
/// zoom. A gesture the viewport does own is consumed — including the smoothed
/// tail egui spreads over later frames — so the panel under it does not also
/// scroll while it zooms. Scaled by the user's zoom speed.
pub(in crate::app) fn viewport_wheel_zoom(ui: &Ui, response: &egui::Response) -> Option<f32> {
    if !response.hovered() || !claim_wheel_gesture(ui.ctx(), response.id) {
        return None;
    }
    let options = input_options(ui.ctx());
    let scroll = ui.input(|input| raw_wheel_delta(input, &options).y);
    ui.ctx().input_mut(|input| {
        input
            .events
            .retain(|event| !matches!(event, egui::Event::MouseWheel { .. }));
        input.smooth_scroll_delta = Vec2::ZERO;
    });
    let zoom_speed = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(zoom_speed_id()))
        .unwrap_or(1.0);
    (scroll.abs() > f32::EPSILON).then_some(scroll * zoom_speed)
}

/// Publish the user's viewport zoom speed for [`viewport_wheel_zoom`], once
/// per frame — the viewports draw far from `Baboon`, like the dropdowns that
/// [`set_combo_scroll_cycle_enabled`] reaches the same way.
pub(in crate::app) fn set_zoom_speed(ctx: &egui::Context, zoom_speed: f32) {
    ctx.data_mut(|data| data.insert_temp(zoom_speed_id(), zoom_speed));
}

fn zoom_speed_id() -> egui::Id {
    egui::Id::unique("viewport_zoom_speed")
}

/// Whether `id` may act on this frame's wheel events.
fn claim_wheel_gesture(ctx: &egui::Context, id: egui::Id) -> bool {
    let Some(gesture) = ctx.data(|data| data.get_temp::<WheelGesture>(wheel_gesture_id())) else {
        return false;
    };
    match gesture.owner {
        WheelOwner::Widget(owner) => owner == id,
        WheelOwner::Panel => false,
        WheelOwner::Undecided => {
            ctx.data_mut(|data| {
                data.insert_temp(
                    wheel_gesture_id(),
                    WheelGesture {
                        owner: WheelOwner::Widget(id),
                        ..gesture
                    },
                );
            });
            true
        }
    }
}

/// One dropdown step for each line of vertical wheel travel. The travel is
/// read as panel scrolling reads it ([`raw_wheel_delta`]: units scaled, the
/// horizontal modifier turning it sideways), so a trackpad swipe, which sends
/// a small event every frame, steps once a line rather than once a frame. A
/// zoom-modified wheel steps nothing.
fn wheel_event_delta_from_context(ctx: &egui::Context) -> i32 {
    let options = input_options(ctx);
    let (travel, wheeling) = ctx.input(|input| {
        let wheeling = input.events.iter().any(|event| matches!(event, egui::Event::MouseWheel { .. }));
        let zooming = input.modifiers.matches_any(options.zoom_modifier);
        (if zooming { 0.0 } else { raw_wheel_delta(input, &options).y }, wheeling)
    });
    let line = options.line_scroll_speed.max(1.0);
    let id = egui::Id::unique("dropdown wheel travel");
    ctx.data_mut(|data| {
        // Travel short of a line carries to the next frame of the same
        // gesture; a frame with no wheel ends it.
        let carried = if wheeling { data.get_temp::<f32>(id).unwrap_or(0.0) } else { 0.0 };
        let (step, rest) = wheel_travel_step(carried + travel, line);
        data.insert_temp(id, rest);
        step
    })
}

/// The step `total` wheel travel takes, at most one a frame (up is the
/// previous option), and the travel left over, kept under a line.
fn wheel_travel_step(total: f32, line: f32) -> (i32, f32) {
    // `next_down`/`next_up`, not `± f32::EPSILON`: at line heights the
    // epsilon is below one ulp and the bound would round back to `line`.
    if total >= line {
        (-1, (total - line).min(line.next_down()))
    } else if total <= -line {
        (1, (total + line).max((-line).next_up()))
    } else {
        (0, total)
    }
}

fn combo_scroll_cycle_enabled_id() -> egui::Id {
    egui::Id::unique("combo_scroll_cycle_enabled")
}

pub(in crate::app) fn foundation_header_toggle_cell(
    ui: &mut Ui,
    open: bool,
    enabled: bool,
) -> egui::Response {
    let icon = if open {
        ButtonIcon::Opened
    } else {
        ButtonIcon::Closed
    };
    icon_button(
        ui,
        icon,
        if open { "Collapse" } else { "Expand" },
        enabled,
        foundation_block_text(),
    )
}

pub(in crate::app) fn foundation_selected_width(row_width: f32) -> f32 {
    (row_width - 190.0 - 24.0 * 3.0 - 54.0 * 4.0 - 92.0 - 32.0).clamp(120.0, 420.0)
}

/// Interactive variant that reports whether the button was clicked.
pub(in crate::app) fn foundation_header_button_clicked(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
) -> bool {
    foundation_header_button_clicked_hint(ui, label, enabled, None)
}

pub(in crate::app) fn foundation_header_stepper_clicked(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
) -> bool {
    let (icon, tooltip) = match label {
        "<" => (ButtonIcon::Left, "Previous element"),
        ">" => (ButtonIcon::Right, "Next element"),
        _ => return false,
    };
    icon_button(ui, icon, tooltip, enabled, text_dark()).clicked()
}

/// Like [`foundation_header_button_clicked`] but shows `disabled_hint` as a
/// hover tooltip while the button is disabled (e.g. block at capacity).
pub(in crate::app) fn foundation_header_button_clicked_hint(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
    disabled_hint: Option<&str>,
) -> bool {
    let response = if let Some(icon) = icon_for_foundation_button(label) {
        icon_button(
            ui,
            icon,
            foundation_icon_button_tooltip(label),
            enabled,
            text_dark(),
        )
    } else {
        ui.add_enabled(
            enabled,
            egui::Button::new(RichText::new(label).color(text_dark()))
                .min_size(Vec2::new(54.0, BUTTON_HEIGHT)),
        )
    };
    match disabled_hint {
        Some(hint) if !enabled => response.on_disabled_hover_text(hint).clicked(),
        _ => response.clicked(),
    }
}

fn foundation_icon_button_tooltip(label: &str) -> &str {
    match label {
        "..." => "Browse",
        "f()" => "Open function graph editor",
        "Open" => "Open",
        "Import" => "Import",
        "Clear" => "Clear",
        _ => label,
    }
}

// ── Block element selection (persisted in egui memory, keyed by block path) ──

pub(in crate::app) fn block_selected_index(
    ui: &Ui,
    edit: &FieldEditContext<'_>,
    path: &str,
    count: usize,
) -> usize {
    if count == 0 {
        return 0;
    }
    let id = edit.widget_id(("block_sel", path));
    // A field navigation selects the element holding its target, once per
    // pane: after that the user's own paging through the block wins, even
    // while the target is still glowing.
    if let Some((nav, index)) = edit.field_nav.and_then(|nav| {
        (nav.tag_key == edit.tag_key)
            .then(|| nav.block_indices.iter().find(|(block, _)| block == path))
            .flatten()
            .map(|(_, index)| (nav, *index))
    }) {
        let applied_id = edit.widget_id(("block_sel_nav", path));
        let applied = ui.data(|d| d.get_temp::<f64>(applied_id));
        if applied != Some(nav.glow_until) {
            ui.data_mut(|d| {
                d.insert_temp(id, index);
                d.insert_temp(applied_id, nav.glow_until);
            });
        }
    }
    let raw = ui.data(|d| d.get_temp::<usize>(id)).unwrap_or(0);
    raw.min(count - 1)
}

pub(in crate::app) fn set_block_selected_index(
    ui: &Ui,
    edit: &FieldEditContext<'_>,
    path: &str,
    idx: usize,
) {
    let id = edit.widget_id(("block_sel", path));
    ui.data_mut(|d| d.insert_temp(id, idx));
}

pub(in crate::app) fn draw_foundation_bar(
    ui: &mut Ui,
    title: String,
    depth: usize,
    default_open: bool,
    add_contents: impl FnOnce(&mut Ui),
) {
    draw_foundation_collapsing_header(
            ui,
            &title.clone(),
            ("foundation_bar", title, depth),
            depth,
            default_open,
            None,
            foundation_section_bar(),
            FindTargetKind::Label,
            true,
            None,
            |ui| {
                Frame::NONE
                    .fill(foundation_group_bg())
                    .corner_radius(foundation_body_rounding())
                    .inner_margin(foundation_body_margin())
                    .show(ui, add_contents);
            },
        );
}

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
fn unresolved_block_index_text(current: i64) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A structure-locked tag offers no paste into an array, any more than
    /// into a block: replacing an entry rewrites its string ids and
    /// references, which the locked writer refuses.
    #[test]
    fn a_hovered_selector_leaves_the_arrow_keys_to_a_focused_text_box() {
        assert!(selector_takes_arrow_keys(true, false, false));
        assert!(!selector_takes_arrow_keys(true, false, true));
        assert!(selector_takes_arrow_keys(false, true, true));
        assert!(!selector_takes_arrow_keys(false, false, false));
    }

    #[test]
    fn a_structure_locked_tag_offers_no_paste_into_a_block_or_an_array() {
        let clip = crate::app::editor::state::BlockClipboard {
            game: Some(GameId::Halo3),
            group_tag: 1,
            block_path: "values".to_owned(),
            label: "values".to_owned(),
            element_size: None,
            whole_block: false,
            elements: Vec::new(),
            id: 0,
        };
        let mut sinks = crate::app::editor::state::EditSinks::default();
        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
        edit.game = Some(GameId::Halo3);
        edit.group_tag = 1;
        edit.editable = true;
        edit.block_clipboard = Some(&clip);
        assert!(matches!(clipboard_paste_gate(&edit, "values", None), PasteGate::Ready { .. }));
        edit.structure_locked = true;
        assert!(matches!(clipboard_paste_gate(&edit, "values", None), PasteGate::Empty));
        assert!(matches!(clipboard_paste_gate(&edit, "values", Some(4)), PasteGate::Empty));
    }

    /// A block header's selected-element label is built once per document
    /// revision and selection, not every frame; without a revision it is
    /// built every time.
    #[test]
    fn a_block_headers_selected_label_is_kept_until_the_document_changes() {
        let ctx = egui::Context::default();
        let built = std::cell::Cell::new(0usize);
        with_test_edit_context(|edit| {
            let frame = |edit: &FieldEditContext<'_>, revision: (u64, u64), selected: usize| {
                let mut label = String::new();
                let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                    label = selected_element_label(ui, edit, "palette", 10, selected, || {
                        built.set(built.get() + 1);
                        format!("{selected}. crate {}", revision.1)
                    });
                });
                label
            };
            edit.document_revision = (1, 1);
            assert_eq!(frame(&*edit, (1, 1), 2), "2. crate 1");
            assert_eq!(frame(&*edit, (1, 1), 2), "2. crate 1");
            assert_eq!(built.get(), 1, "the same revision and selection reuse the label");
            edit.document_revision = (1, 2);
            assert_eq!(frame(&*edit, (1, 2), 2), "2. crate 2");
            assert_eq!(frame(&*edit, (1, 2), 3), "3. crate 2");
            assert_eq!(built.get(), 3);
            edit.document_revision = (0, 0);
            frame(&*edit, (0, 0), 3);
            frame(&*edit, (0, 0), 3);
            assert_eq!(built.get(), 5, "no revision, no cache");
        });
    }

    /// An open block popup labels its elements once, not every frame: later
    /// frames check only the selected element's label, and the count changing,
    /// the selected label changing or the popup reopening builds them again.
    #[test]
    fn an_open_block_popup_labels_its_elements_once() {
        let ctx = egui::Context::default();
        let built = std::cell::Cell::new(0usize);
        let suffix = std::cell::RefCell::new(String::new());
        let cache_id = egui::Id::unique("popup_element_labels_test");
        let frame = |count: usize| {
            built.set(0);
            let mut labels = Vec::new();
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                let label = |index: usize| {
                    built.set(built.get() + 1);
                    format!("{index}. Entry{}", suffix.borrow())
                };
                labels = popup_element_labels(ui, cache_id, count, 1, &label).to_vec();
            });
            (built.get(), labels)
        };
        let (first, labels) = frame(100);
        assert_eq!(first, 100);
        assert_eq!(labels[1], ("1. Entry".to_owned(), "1. entry".to_owned()));
        assert_eq!(frame(100).0, 1, "an open popup checks only the selected label");
        assert_eq!(frame(101).0, 101, "a new element labels them all again");
        *suffix.borrow_mut() = " renamed".to_owned();
        let (renamed, labels) = frame(101);
        assert_eq!(renamed, 1 + 101);
        assert_eq!(labels[0].0, "0. Entry renamed");
    }

    /// A row's display meta shares the definition's text. Help, unit, range and the
    /// allowed tag groups used to be copied out of the docs overlay for every visible row,
    /// every frame, and thrown away again on the next one -- about four allocations a row
    /// for text that never changes (the audit's WP05a-01).
    #[test]
    fn a_field_row_shares_its_definition_strings() {
        use std::sync::Arc;

        let help: Arc<str> = Arc::from("how far the flag flies");
        let unit: Arc<str> = Arc::from("world units");
        let range: Arc<str> = Arc::from("[0,+inf]");
        let allowed: Arc<[u32]> = Arc::from(vec![u32::from_be_bytes(*b"shdr")]);
        let entry = DefEntry::Field {
            clean_name: "cell width".to_owned(),
            help: Some(help.clone()),
            unit: Some(unit.clone()),
            range: Some(range.clone()),
            tag_reference_allowed: allowed.clone(),
            read_only: true,
            hidden: true,
            slider: None,
        };
        let meta = field_meta_for_entry("cell width", &entry).expect("a field entry");
        assert_eq!(
            meta.help.as_ref().map(Arc::as_ptr),
            Some(Arc::as_ptr(&help)),
            "the row copied the definition's help text"
        );
        assert_eq!(
            meta.unit.as_ref().map(Arc::as_ptr),
            Some(Arc::as_ptr(&unit)),
            "the row copied the definition's unit"
        );
        assert_eq!(
            meta.range.as_ref().map(Arc::as_ptr),
            Some(Arc::as_ptr(&range)),
            "the row copied the definition's range hint"
        );
        assert_eq!(
            Some(Arc::as_ptr(&meta.tag_reference_allowed)),
            Some(Arc::as_ptr(&allowed)),
            "the row copied the definition's allowed groups"
        );
        // The label is the field's own name -- the one string a row has to build, built
        // from the field rather than the schema, as the merge always did -- and the
        // definition's markers still apply.
        assert_eq!(&*meta.label, "cell width");
        assert!(meta.read_only && meta.advanced, "definition markers still apply");
        assert!(
            field_meta_for_entry("cell width", &DefEntry::Explanation { title: "t".into(), body: "b".into() }).is_none(),
            "an explanation entry is not a field"
        );
    }

    #[test]
    fn containers_leave_eight_points_before_fields_and_adjacent_containers() {
        for blocks in [false, true] {
            for open in [false, true] {
                let ctx = egui::Context::default();
                Baboon::configure_context(&ctx);
                let mut following_top = 0.0;
                let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for index in 0..2 {
                        if blocks {
                            draw_foundation_block_control(ui, "Block", "0. entry", 0, 1,
                                None, true, true, "spacing", "test", &format!("block_{index}"), 0,
                                true, Some(open), false, PasteGate::Empty, None, |_| "0. entry".to_owned(), |ui| {
                                    ui.label("Field");
                                });
                        } else {
                            draw_foundation_group(ui, "Group", index, 0, open, Some(open), |ui| {
                                ui.label("Field");
                            });
                        }
                    }
                    following_top = ui.allocate_exact_size(Vec2::new(100.0, 24.0), Sense::hover()).0.top();
                });
                let outlines: Vec<_> = output.shapes.iter().filter_map(|paint| match &paint.shape {
                    egui::Shape::Rect(rect) if rect.stroke.width == 1.0
                        && rect.stroke.color == foundation_block_edge()
                        && rect.corner_radius.nw == FOUNDATION_CONTAINER_RADIUS as u8
                        && rect.rect.width() > 300.0 => Some(rect.rect),
                    _ => None,
                }).collect();
                assert_eq!(outlines.len(), 2);
                assert!((outlines[1].top() - outlines[0].bottom() - 8.0).abs() < 0.1,
                    "adjacent containers share one 8pt gap: blocks={blocks}, open={open}, {outlines:?}");
                assert!((following_top - outlines[1].bottom() - 8.0).abs() < 0.1,
                    "the following field gets an 8pt gap: blocks={blocks}, open={open}");
            }
        }
    }

    /// A block jump queued for one tag is taken only by that tag's pane: a
    /// pane showing another tag with a block at the same path leaves it.
    #[test]
    fn a_block_jump_for_another_tag_is_left_for_that_tags_pane() {
        let ctx = egui::Context::default();
        ctx.data_mut(|data| data.insert_temp(jump_target_id("other"), "block_0".to_owned()));
        let draw = |tag_key: &'static str| {
            crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                let _ = draw_foundation_block_control(ui, "Block", "0. entry", 0, 1,
                    None, true, true, "jump", tag_key, "block_0", 0,
                    true, None, false, PasteGate::Empty, None, |_| "0. entry".to_owned(), |_| {});
            });
        };
        draw("this");
        assert!(
            ctx.data(|data| data.get_temp::<String>(jump_target_id("other")).is_some()),
            "another tag's pane must not consume the jump"
        );
        draw("other");
        assert!(ctx.data(|data| data.get_temp::<String>(jump_target_id("other")).is_none()));
    }

    #[test]
    fn nested_blocks_and_fields_use_fixed_local_padding() {
        fn nested(ui: &mut Ui, depth: usize, flags: TagField<'_>, positions: &mut Vec<(usize, f32, f32)>) {
            let left = ui.cursor().left();
            draw_foundation_block_control(ui, &format!("Depth {depth}"), "0. entry", 0, 1,
                None, true, true, "padding", "test", &format!("block_{depth}"), depth,
                true, Some(true), false, PasteGate::Empty, None, |_| "0. entry".to_owned(), |ui| {
                    positions.push((depth, ui.max_rect().left(), ui.max_rect().left() - left));
                    with_test_edit_context(|edit| {
                        draw_foundation_editable_text_row(ui, &field_display_meta(&format!("field_depth_{depth}")),
                            "0", "real", depth, 140.0, &format!("number_{depth}"), edit);
                        draw_foundation_flags_row(ui, &field_display_meta(&format!("flags_depth_{depth}")),
                            0, &[], flags, depth, &format!("flags_{depth}"), edit);
                    });
                    if depth < 3 { nested(ui, depth + 1, flags, positions); }
                });
        }
        let tag = TagFile::new(locate_definitions_root().join("halo3_mcc/damage_effect.json")).unwrap();
        let root = tag.root();
        let flags = root.fields_all().find(|field| matches!(field.options(), Some(blam_tags::TagOptions::Flags(_)))).unwrap();
        for width in [450.0, 1200.0] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let mut positions = Vec::new();
            let mut painted = Vec::new();
            let mut group_inset = 0.0;
            for _ in 0..2 {
                positions.clear();
                let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 5000.0))),
                    ..Default::default()
                }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let group_left = ui.cursor().left();
                        draw_foundation_group(ui, "Overall group", "overall_padding", 0, true, Some(true), |ui| {
                            group_inset = ui.max_rect().left() - group_left;
                            nested(ui, 0, flags, &mut positions);
                        });
                    });
                });
                painted = output.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.galley.rect.translate(text.pos.to_vec2()))),
                    _ => None,
                }).collect::<Vec<_>>();
            }
            assert_eq!(positions.len(), 4);
            let inset = positions[0].2;
            assert!((group_inset - inset).abs() < 1.0, "the overall group and nested block bodies use the same inset");
            for (depth, body_left, body_inset) in positions {
                assert!((body_inset - inset).abs() < 1.0, "block body padding is fixed at depth {depth}, {width}px");
                for label in [format!("field_depth_{depth}"), format!("flags_depth_{depth}")] {
                    let rect = painted.iter().find(|(text, _)| *text == label).unwrap().1;
                    assert!((rect.left() - body_left - FOUNDATION_LABEL_INSET).abs() < 1.0,
                        "{label} uses the same local field padding at {width}px");
                }
            }
        }
    }

    #[test]
    fn parent_jump_does_not_reach_another_workspace_with_the_same_tag() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let frame = |events| {
            let mut opened = [false; 2];
            let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1240.0, 600.0))),
                ..Default::default()
            }, |ui| {
                for (pane, pane_opened) in opened.iter_mut().enumerate() {
                    let area = egui::Rect::from_min_size(egui::pos2(pane as f32 * 620.0, 0.0), Vec2::new(600.0, 600.0));
                    ui.scope_builder(egui::UiBuilder::new().id_salt(pane).max_rect(area), |ui| {
                        let scope = format!("workspace_{pane}/tag_pane");
                        let key = "objects/characters/brute/brute.model";
                        draw_foundation_block_control(ui, "Variants", "0. entry", 0, 1,
                            None, true, true, &scope, key, "variants", 0,
                            false, None, false, PasteGate::Empty, None, |_| "0. entry".to_owned(), |_| {
                                *pane_opened = true;
                            });
                        // The child is drawn independently so opening the target
                        // parent exposes which pane consumed the actual click.
                        draw_foundation_block_control(ui, &format!("Child {pane}"), "0. entry", 0, 1,
                            None, true, true, &scope, key, "variants[0]/regions", 1,
                            false, None, false, PasteGate::Empty, None, |_| "0. entry".to_owned(), |_| {});
                    });
                }
            });
            (opened, output)
        };
        frame(vec![]);
        let (_, output) = frame(vec![]);
        let title = output.shapes.iter().find_map(|paint| match &paint.shape {
            egui::Shape::Text(text) if text.galley.text() == "Child 1" =>
                Some(egui::Rect::from_min_size(text.pos, text.galley.size())),
            _ => None,
        }).expect("the second workspace's child block is visible");
        let pos = egui::pos2(1220.0 - 20.0, title.center().y);
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton { pos, pressed,
                button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE }]);
        }
        let (opened, _) = frame(vec![]);
        assert_eq!(opened, [false, true], "only the workspace whose Jump to parent button was clicked may react");
    }

    #[test]
    fn parent_jump_stays_at_the_top_right_in_both_header_layouts() {
        for width in [280.0, 600.0, 1200.0] {
            for depth in [1, 3] {
                let ctx = egui::Context::default();
                Baboon::configure_context(&ctx);
                let frame = |events| crate::app::run_ui_test(&ctx, egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 400.0))),
                    ..Default::default()
                }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        draw_foundation_block_control(ui, "Nested test", "0. selected", 0, 4,
                            None, true, true, "jump", "test", "regions[0]/permutations", depth, false, None, false,
                            PasteGate::Empty, Some("160 bytes"), |index| format!("{index}. selected"), |_| {});
                    });
                });
                let output = frame(Vec::new());
                let jump = output.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if (rect.rect.width() - ICON_BUTTON_SIZE.x).abs() < 0.1
                        && (rect.rect.height() - ICON_BUTTON_SIZE.y).abs() < 0.1
                        && (rect.rect.right() - (width - 16.0)).abs() < 1.0 => Some(rect.rect),
                    _ => None,
                }).min_by(|a, b| a.top().total_cmp(&b.top())).expect("a right-aligned parent jump button");
                let title = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().starts_with("Nested") =>
                        Some(text.galley.rect.translate(text.pos.to_vec2())),
                    _ => None,
                }).unwrap();
                assert!((jump.center().y - title.center().y).abs() < 1.0, "the parent jump stays on the title row at {width}px");
                for pressed in [true, false] {
                    frame(vec![egui::Event::PointerMoved(jump.center()), egui::Event::PointerButton {
                        pos: jump.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
                    }]);
                }
                assert_eq!(ctx.data(|data| data.get_temp::<String>(parent_block_jump_id("jump", "test"))).as_deref(), Some("regions"));
            }
        }
    }

    #[test]
    fn block_paste_actions_respect_schema_capacity() {
        for (label, max_count, count, copied_count, whole_block, expected) in [
            ("Paste", Some(1), 0, 1, false, "none"),
            ("Paste", Some(1), 1, 1, false, "none"),
            ("Paste to Replace Entry", Some(1), 0, 1, false, "paste"),
            ("Paste to Replace Entry", Some(1), 1, 1, false, "entry"),
            ("Paste to Replace Entry", Some(1), 3, 1, false, "entry"),
            ("Paste to Replace Block", Some(1), 3, 2, true, "block"),
            ("Paste to Replace Block", Some(1), 1, 1, true, "block"),
            ("Paste to Replace Block", Some(1), 1, 2, true, "none"),
            ("Paste to Replace Entry", Some(1), 1, 2, false, "none"),
            ("Paste", Some(4), 3, 2, true, "none"),
            ("Paste", Some(4), 3, 1, false, "paste"),
            ("Paste to Replace Block", Some(4), 4, 4, true, "block"),
            ("Paste to Replace Block", Some(4), 4, 5, true, "none"),
            ("Paste", Some(0), 10, 2, true, "paste"),
            ("Paste", None, 10, 2, true, "paste"),
        ] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let mut actions = BlockHeaderActions::default();
            let mut frame = |events| crate::app::run_ui_test(&ctx,
                egui::RawInput { events, ..Default::default() }, |ui| {
                    ui.vertical(|ui| draw_block_header_menu(ui, count, max_count, true, true,
                        PasteGate::Ready { count: copied_count, whole_block }, &mut actions));
                });
            let output = frame(vec![]);
            let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label =>
                    Some(text.pos + text.galley.rect.center().to_vec2()),
                _ => None,
            }).expect(label);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                    pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
                }]);
            }
            assert_eq!(actions.paste, expected == "paste", "{label}, cap={max_count:?}, count={count}, copied={copied_count}");
            assert_eq!(actions.replace_element, expected == "entry");
            assert_eq!(actions.replace_block, expected == "block");
        }
    }

    #[test]
    fn single_entry_block_options_disable_insertion_paste() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut last_actions = BlockHeaderActions::default();
        let mut frame = |events| {
            let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(760.0, 600.0))),
                events, ..Default::default()
            }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    last_actions = draw_foundation_block_control(ui, "Limited", "0. entry", 0, 1,
                        Some(1), true, true, "paste_limit", "test", "effect", 0, true, None, false,
                        PasteGate::Ready { count: 1, whole_block: false }, None,
                        |_| "0. entry".to_owned(), |_| {});
                });
            });
            (output, last_actions.paste)
        };
        frame(vec![]);
        let (output, _) = frame(vec![]);
        let title = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Limited" => Some(text.pos + text.galley.rect.center().to_vec2()),
            _ => None,
        }).unwrap();
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(title), egui::Event::PointerButton {
                pos: title, pressed, button: egui::PointerButton::Secondary, modifiers: Default::default(),
            }]);
        }
        let (output, _) = frame(vec![]);
        let paste = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Paste" => Some(text.pos + text.galley.rect.center().to_vec2()),
            _ => None,
        }).expect("block context menu has Paste");
        let mut inserted = false;
        for pressed in [true, false] {
            inserted |= frame(vec![egui::Event::PointerMoved(paste), egui::Event::PointerButton {
                pos: paste, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
            }]).1;
        }
        assert!(!inserted, "Paste must not insert a second entry into a single-entry block");
    }

    #[test]
    fn paste_to_replace_uses_copy_mode_including_single_entry_blocks() {
        for (whole_block, copied_count, structural, editable, target_count, expected) in [
            (false, 1, true, true, 3, Some(false)),
            (true, 1, true, true, 3, Some(true)),
            (true, 4, true, true, 3, Some(true)),
            (true, 1, true, true, 0, Some(true)),
            (false, 1, true, true, 0, None),
            (true, 1, true, false, 3, None),
            (false, 1, false, true, 3, Some(false)),
            (true, 1, false, true, 3, None),
        ] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let mut actions = BlockHeaderActions::default();
            let mut frame = |events| crate::app::run_ui_test(&ctx,
                egui::RawInput { events, ..Default::default() }, |ui| {
                    ui.vertical(|ui| draw_block_header_menu(ui, target_count, None, structural, editable,
                        PasteGate::Ready { count: copied_count, whole_block }, &mut actions));
                });
            let output = frame(vec![]);
            let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == if whole_block { "Paste to Replace Block" } else { "Paste to Replace Entry" } =>
                    Some(text.pos + text.galley.rect.center().to_vec2()),
                _ => None,
            }).expect("replacement is visible for a compatible clipboard");
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                    pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
                }]);
            }
            assert_eq!(actions.replace_block, expected == Some(true));
            assert_eq!(actions.replace_element, expected == Some(false));
            assert!(!actions.paste, "replacement must not insert entries");
        }
    }

    #[test]
    fn block_options_preserve_copy_and_mutation_gates() {
        for (label, structural, editable, count, paste_gate, expected) in [
            ("Delete All", true, true, 3, PasteGate::Empty, true),
            ("Delete All", true, false, 3, PasteGate::Empty, false),
            ("Delete All", true, true, 0, PasteGate::Empty, false),
            ("Copy Entry", false, false, 3, PasteGate::Empty, true),
            ("Copy Entire Block", true, false, 3, PasteGate::Empty, true),
            ("Copy Entry", true, true, 0, PasteGate::Empty, false),
            ("Paste", true, true, 0, PasteGate::Ready { count: 1, whole_block: false }, true),
            ("Paste", true, false, 3, PasteGate::Ready { count: 1, whole_block: false }, false),
            ("Paste", true, true, 3, PasteGate::VersionMismatch, false),
            ("Paste", true, true, 3, PasteGate::Empty, false),
            ("Paste to Replace Entry", false, true, 3, PasteGate::Ready { count: 1, whole_block: false }, true),
            ("Paste to Replace Entry", false, false, 3, PasteGate::Ready { count: 1, whole_block: false }, false),
            // A fixed-size array shows a whole-block paste, disabled.
            ("Paste to Replace Block", false, true, 3, PasteGate::Ready { count: 3, whole_block: true }, false),
            ("Update Entries from TSV…", true, false, 3, PasteGate::Empty, false),
        ] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let mut actions = BlockHeaderActions::default();
            let mut frame = |events| crate::app::run_ui_test(&ctx,
                egui::RawInput { events, ..Default::default() }, |ui| {
                    ui.vertical(|ui| draw_block_header_menu(ui, count, None, structural, editable, paste_gate, &mut actions));
                });
            let output = frame(vec![]);
            let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos + text.galley.rect.center().to_vec2()),
                _ => None,
            }).expect(label);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                    pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
                }]);
            }
            let activated = actions.delete_all || actions.copy || actions.copy_block
                || actions.paste || actions.replace_element || actions.replace_block || actions.paste_tsv;
            assert_eq!(activated, expected, "{label}: structural={structural}, editable={editable}, count={count}");
        }
        // Fixed-size arrays must never expose collection-size mutations.
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let output = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            draw_block_header_menu(ui, 3, None, false, true, PasteGate::Ready { count: 1, whole_block: false }, &mut BlockHeaderActions::default());
        });
        for shape in output.shapes {
            if let egui::Shape::Text(text) = shape.shape {
                assert!(!matches!(text.galley.text(), "Delete All" | "Paste"));
            }
        }
    }

    #[test]
    fn compact_block_actions_preserve_editing_and_capacity_gates() {
        for (label, editable, selected, capped, expected) in [
            ("Add Entry", true, false, false, true),
            ("Add Entry", true, false, true, false),
            ("Add Entry", false, true, false, false),
            ("Duplicate Entry", true, false, false, false),
            ("Duplicate Entry", true, true, false, true),
            ("Delete Entry", true, true, true, true),
        ] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let mut actions = BlockHeaderActions::default();
            let mut frame = |events| crate::app::run_ui_test(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.vertical(|ui| draw_block_compact_actions(ui, editable, selected, capped, None, &mut actions));
                });
            });
            let output = frame(Vec::new());
            let target = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos + text.galley.rect.center().to_vec2()),
                _ => None,
            }).unwrap();
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerMoved(target), egui::Event::PointerButton {
                    pos: target, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert_eq!(actions.add || actions.duplicate || actions.delete, expected, "{label}, editable={editable}, selected={selected}, capped={capped}");
        }
    }

    #[test]
    fn stacked_block_toolbar_fills_its_row_without_wrapping() {
        for depth in [0, 1, 3] {
        for width in [280.0, 480.0, 720.0, 860.0] {
            for structural in [false, true] {
                let ctx = egui::Context::default();
                ctx.set_fonts(foundation_fonts());
                let mut expected_right = 0.0;
                let mut top = 0.0;
                let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 400.0))),
                    ..Default::default()
                }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        top = ui.cursor().top();
                        expected_right = ui.max_rect().right() - 8.0;
                        draw_foundation_block_control(ui, "Toolbar test", "0. selected", 0, 4,
                            None, true, structural, "toolbar", "test", "block", depth, false, None, false,
                            PasteGate::Empty, Some("160 bytes"), |index| format!("{index}. selected"), |_| {});
                    });
                });
                let buttons = output.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if (rect.rect.height() - BUTTON_HEIGHT).abs() < 0.1
                        && rect.rect.width() >= ICON_BUTTON_SIZE.x && rect.rect.center().y > top + 35.0 => Some(rect.rect),
                    _ => None,
                }).collect::<Vec<_>>();
                let selector = buttons.iter().max_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
                let title_left = output.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if (rect.rect.height() - BUTTON_HEIGHT).abs() < 0.1
                        && (rect.rect.width() - ICON_BUTTON_SIZE.x).abs() < 0.1
                        && rect.rect.center().y < top + 35.0 => Some(rect.rect.left()),
                    _ => None,
                }).fold(f32::INFINITY, f32::min);
                let toolbar_left = buttons.iter().map(|rect| rect.left()).fold(f32::INFINITY, f32::min);
                assert!((title_left - toolbar_left).abs() < 1.0,
                    "title and toolbar buttons align at nesting depth {depth}");
                assert!(buttons.iter().all(|rect| (rect.center().y - selector.center().y).abs() < 1.0),
                    "the selector and all visible buttons share one row at {width}px");
                let right = buttons.iter().map(|rect| rect.right()).fold(f32::NEG_INFINITY, f32::max);
                assert!((right - expected_right).abs() < 1.0, "the toolbar fills its row at {width}px");
                assert!(selector.width() > (width - 300.0).max(80.0), "the selector uses the remaining width at {width}px");
            }
        }
        }
    }

    /// Block headers and block-index dropdowns show the game's own editor
    /// label (blam-tags `element_label`) with Baboon's `N. ` prefix, not
    /// Baboon's content guess. The prefix isn't doubled on the editor's own
    /// `"N. <struct>"` fallback, and a Halo 2 entry is found because the
    /// labeller passes the tag's group.
    #[test]
    fn block_labels_come_from_the_games_editor() {
        let defs = crate::core::bundled::locate_definitions_root();
        let names = TagNameIndex::default();
        let h3 = crate::core::test_kits::h3ek_tags();
        let chud = h3.join("ui/chud/globals.chud_globals_definition");
        if chud.exists() {
            let game = GameId::from_id("halo3_mcc");
            let tag = crate::core::source::read_tag_at_path(&chud, game, Some(&defs), u32::from_be_bytes(*b"chgd")).unwrap();
            let labeler = BlockLabeler::for_tag(Some(&defs), game, tag.group().tag, Some(tag.root()), &names);
            let skins = tag.root().field_path("skins").unwrap().as_block().unwrap();
            assert_eq!(labeler.label("skins", skins, 1), "1. dervish");
            let jungle = crate::core::source::read_tag_at_path(
                &h3.join("levels/solo/010_jungle/010_jungle.scenario"), game, Some(&defs), u32::from_be_bytes(*b"scnr")).unwrap();
            let labeler = BlockLabeler::for_tag(Some(&defs), game, jungle.group().tag, Some(jungle.root()), &names);
            let pvs = jungle.root().field_path("zone set pvs").unwrap().as_block().unwrap();
            assert_eq!(labeler.label("zone set pvs", pvs, 0), "0. scenario_zone_set_pvs_block");
        } else {
            eprintln!("skipped the H3 half: set BLAM_TEST_H3EK");
        }
        let h2 = crate::core::test_kits::h2ek_tags();
        let delta = h2.join("scenarios/solo/08b_deltacontrol/08b_deltacontrol.scenario");
        if delta.exists() {
            let game = GameId::from_id("halo2_mcc");
            let tag = crate::core::source::read_tag_at_path(&delta, game, Some(&defs), u32::from_be_bytes(*b"scnr")).unwrap();
            let labeler = BlockLabeler::for_tag(Some(&defs), game, tag.group().tag, Some(tag.root()), &names);
            let controls = tag.root().field_path("controls").unwrap().as_block().unwrap();
            assert_eq!(labeler.label("controls", controls, 0), "0. s8_hunter_door_switch dcr_holo_switch");
        } else {
            eprintln!("skipped the H2 half: set BLAM_TEST_H2EK");
        }
    }
    use crate::core::source::{load_iostore_container_set, read_entry};
    use std::path::{Path, PathBuf};

    #[test]
    fn picker_popup_matches_button_width_with_long_entries_and_reference_none() {
        for width in [150.0, 300.0, 700.0] {
            let ctx = egui::Context::default();
            ctx.set_fonts(foundation_fonts());
            ctx.set_global_style(foundation_style());
            let popup_id = egui::Id::unique("reference_picker_width");
            let mut button_rect = egui::Rect::NOTHING;
            egui::Popup::open_id(&ctx, popup_id);
            for query in ["", "missing", ""] {
                ctx.data_mut(|data| {
                    data.insert_temp(popup_id.with("entry_search"), query.to_owned())
                });
                for _ in 0..5 {
                    let _ = crate::app::run_ui_test(&ctx, 
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                Vec2::new(1000.0, 800.0),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                button_rect = searchable_block_selector_with_none(
                                    ui,
                                    popup_id,
                                    "<none>",
                                    usize::MAX,
                                    2,
                                    width,
                                    &|index| {
                                        format!(
                                            "{index}. {}",
                                            "very long block entry name ".repeat(8)
                                        )
                                    },
                                    Some("<none>"),
                                )
                                .0
                                .rect;
                            });
                        },
                    );
                }
                let popup_rect = ctx.memory(|memory| memory.area_rect(popup_id).unwrap());
                assert!(
                    (popup_rect.width() - button_rect.width()).abs() < 1.0,
                    "button {button_rect:?}, popup {popup_rect:?}, query {query}"
                );
            }
            // Unassigning remains available even when the referenced block is empty.
            let mut choice = None;
            let frame = |events, choice: &mut Option<usize>| {
                crate::app::run_ui_test(&ctx, 
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            *choice = searchable_block_selector_with_none(
                                ui,
                                popup_id,
                                "<none>",
                                usize::MAX,
                                0,
                                width,
                                &|_| unreachable!("empty blocks have no entry labels"),
                                Some("<none>"),
                            )
                            .1;
                        });
                    },
                )
            };
            let output = frame(Vec::new(), &mut choice);
            let pos = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(shape)
                        if shape.galley.text() == "<none>"
                            && shape.pos.y > button_rect.bottom() =>
                    {
                        Some(shape.pos + shape.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("unassigned row");
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(
                vec![egui::Event::PointerMoved(pos), pointer(true)],
                &mut choice,
            );
            frame(vec![pointer(false)], &mut choice);
            assert_eq!(choice, Some(usize::MAX));
        }
    }

    #[test]
    fn clearing_search_restores_the_full_popup_height() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        install_focus_outlines(&ctx);
        let popup_id = egui::Id::unique("test_block_search_resize");
        let frame = |events| {
            let mut response = None;
            let _ = crate::app::run_ui_test(&ctx, 
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1000.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        response = Some(searchable_block_selector(
                            ui,
                            popup_id,
                            "0. entry 0",
                            0,
                            40,
                            240.0,
                            &|index| format!("{index}. entry {index}"),
                        ));
                    });
                },
            );
            response.unwrap().0
        };
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let pos = frame(Vec::new()).rect.center();
        frame(vec![egui::Event::PointerMoved(pos), pointer(pos, true)]);
        frame(vec![pointer(pos, false)]);
        for _ in 0..5 {
            frame(Vec::new());
        }
        let height = || ctx.memory(|memory| memory.area_rect(popup_id).unwrap().height());
        let full_height = height();
        let focused_search = ctx.memory(|memory| memory.focused()).expect("opening the dropdown focuses search");
        assert_eq!(ctx.read_response(focused_search).unwrap().rect.height(), BUTTON_HEIGHT,
            "the entry search uses the standard input height");
        frame(vec![egui::Event::Text("entry 39".to_owned())]);
        for _ in 0..5 {
            frame(Vec::new());
        }
        let filtered_height = height();
        assert!(
            full_height - filtered_height > 200.0,
            "filtering should hug its single result"
        );
        let search_id = ctx
            .memory(|memory| memory.focused())
            .expect("search has focus");
        let search = ctx.read_response(search_id).unwrap();
        let clear_response = ctx
            .read_response(search_id.with("clear_search"))
            .expect("clear control exists");
        assert!(
            (clear_response.rect.right() - search.rect.right()).abs() < 0.1,
            "clear control must reach the search field's outer right edge"
        );
        let clear_pos = clear_response.rect.center();
        frame(vec![
            egui::Event::PointerMoved(clear_pos),
            pointer(clear_pos, true),
        ]);
        frame(vec![pointer(clear_pos, false)]);
        for _ in 0..5 {
            frame(Vec::new());
        }
        assert_eq!(
            ctx.data(|data| data.get_temp::<String>(popup_id.with("entry_search")))
                .as_deref(),
            Some(""),
            "search {:?}; clear {:?}",
            search.rect,
            ctx.read_response(search_id.with("clear_search"))
        );
        assert!(
            egui::Popup::is_id_open(&ctx, popup_id),
            "clearing keeps the picker open"
        );
        assert!(
            (height() - full_height).abs() < 1.0,
            "the cleared popup must recover its original height"
        );
    }

    #[test]
    fn typing_filters_without_closing_and_selects_the_original_entry_index() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        let popup_id = egui::Id::unique("test_block_search");
        let labels_built = std::cell::Cell::new(0);
        let labels = ["0. minor", "1. major", "2. minor veteran"];
        let frame = |events| {
            let mut result = None;
            let output = crate::app::run_ui_test(&ctx, 
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1000.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        result = Some(searchable_block_selector(
                            ui,
                            popup_id,
                            labels[0],
                            0,
                            labels.len(),
                            240.0,
                            &|index| {
                                labels_built.set(labels_built.get() + 1);
                                labels[index].to_owned()
                            },
                        ));
                    });
                },
            );
            (result.unwrap(), output)
        };
        let ((response, _, _), _) = frame(Vec::new());
        assert_eq!(
            labels_built.get(),
            0,
            "closed pickers must build no list labels"
        );
        let button_pos = response.rect.center();
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(vec![
            egui::Event::PointerMoved(button_pos),
            pointer(button_pos, true),
        ]);
        frame(vec![pointer(button_pos, false)]);
        frame(Vec::new());
        let ((_, _, open), output) = frame(vec![egui::Event::Text("VETERAN".to_owned())]);
        assert!(open, "typing must keep the popup open");
        assert_eq!(
            ctx.data(|data| data.get_temp::<String>(popup_id.with("entry_search")))
                .as_deref(),
            Some("VETERAN")
        );
        let text_rect = |text: &str| {
            output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(shape) if shape.galley.text() == text => {
                        Some(egui::Rect::from_min_size(shape.pos, shape.galley.size()))
                    }
                    _ => None,
                })
        };
        assert!(
            text_rect(labels[1]).is_none(),
            "nonmatching entries must be hidden"
        );
        assert!(
            text_rect("(3)").is_some(),
            "the count is the block total, not the number of matches"
        );
        let row_pos = text_rect(labels[2])
            .expect("case-insensitive search match")
            .center();
        frame(vec![
            egui::Event::PointerMoved(row_pos),
            pointer(row_pos, true),
        ]);
        let ((_, selection, _), _) = frame(vec![pointer(row_pos, false)]);
        assert_eq!(
            selection,
            Some(2),
            "filtered results must preserve the source index"
        );
        assert!(!egui::Popup::is_id_open(&ctx, popup_id));
        ctx.data_mut(|data| {
            data.insert_temp(popup_id.with("entry_search"), "no such entry".to_owned())
        });
        egui::Popup::open_id(&ctx, popup_id);
        let (_, output) = frame(Vec::new());
        assert!(output.shapes.iter().any(|clipped| matches!(&clipped.shape,
            egui::Shape::Text(shape) if shape.galley.text() == "No entries match.")));
    }

    #[test]
    fn block_jump_matches_exact_paths_and_opens_ancestors() {
        let target = "regions#4[2]/permutations#7";
        assert!(block_paths_match(target, "regions[2]/permutations"));
        assert!(!block_paths_match(target, "regions[1]/permutations"));
        assert!(block_jump_opens_path(target, "regions#4"));
        assert!(block_jump_opens_path(target, target));
        assert!(!block_jump_opens_path(target, "materials#5"));
    }

    #[test]
    fn block_jump_scroll_keeps_two_rows_of_leading_context() {
        let header = egui::Rect::from_min_size(
            egui::pos2(12.0, 240.0),
            egui::vec2(600.0, 40.0),
        );
        let target = block_jump_scroll_rect(header);

        assert_eq!(target.top(), 160.0);
        assert_eq!(target.bottom(), header.bottom());
        assert_eq!(target.left(), header.left());
        assert_eq!(target.right(), header.right());
    }

    #[test]
    fn material_damage_section_uses_named_sections_and_tracks_block_edits() {
        assert_model_damage_section_references(false);
    }

    #[test]
    fn target_damage_section_uses_named_sections_and_tracks_block_edits() {
        assert_model_damage_section_references(true);
    }

    fn assert_model_damage_section_references(is_target: bool) {
        use crate::core::document::apply::{apply_field_edit, apply_one_block_op_with_targets};
        use crate::core::document::ops::{BlockOp, BlockOpKind};
        for game in ["halo2_mcc", "halo3_mcc", "halo3odst_mcc", "haloreach_mcc", "halo4_mcc", "halo2amp_mcc", "haloce_evolved"] {
            let targets = blam_tags::index_targets::IndexTargets::load(crate::core::bundled::locate_definitions_root().join(game)).unwrap();
            let mut tag = TagFile::new(crate::app::test_definition_path(&format!("{game}/model.json"))).unwrap();
            let modern = tag.root().field_path("model materials").is_some();
            let references = match (is_target, modern) {
                (true, true) => "model targets",
                (true, false) => "targets",
                (false, true) => "model materials",
                (false, false) => "materials",
            };
            let sections = if modern { "damage info/damage sections" } else { "new damage info[0]/damage sections" };
            let op = |tag: &mut TagFile, path: &str, kind| {
                apply_one_block_op_with_targets(tag, &BlockOp { path: path.into(), kind }, &targets).unwrap();
            };
            if !modern { op(&mut tag, "new damage info", BlockOpKind::Add); }
            op(&mut tag, references, BlockOpKind::Add);
            for (index, name) in ["body", "shield"].iter().enumerate() {
                op(&mut tag, sections, BlockOpKind::Add);
                apply_field_edit(&mut tag, &format!("{sections}[{index}]/name"), name).unwrap();
            }
            let holder_path = format!("{references}[0]");
            let field_path = format!("{holder_path}/damage section");
            apply_field_edit(&mut tag, &field_path, "1").unwrap();
            let bytes = tag.write_to_bytes().unwrap();
            for mut tag in [tag, TagFile::read_from_bytes(&bytes).unwrap()] {
                let root = tag.root();
                let holder = root.descend(&holder_path).unwrap();
                let field = holder.field_path("damage section").unwrap();
                let target = block_index_target_options(&holder, &field, Some(root), &holder_path, &targets)
                    .unwrap_or_else(|| panic!("{game}: {references} damage section needs a named picker"));
                assert_eq!(target.len, 2, "{game}");
                let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
                assert!(labels[0].contains("body") && labels[1].contains("shield"), "{game}: {labels:?}");
                let value = |tag: &TagFile| match tag.root().field_path(&field_path).unwrap().value().unwrap() {
                    TagFieldData::CustomShortBlockIndex(v) | TagFieldData::ShortBlockIndex(v) => v,
                    other => panic!("unexpected index: {other:?}"),
                };
                op(&mut tag, sections, BlockOpKind::Insert(0));
                assert_eq!(value(&tag), 2, "{game}");
                op(&mut tag, sections, BlockOpKind::Reorder { order: vec![2, 0, 1] });
                assert_eq!(value(&tag), 0, "{game}");
                op(&mut tag, sections, BlockOpKind::Delete(0));
                assert_eq!(value(&tag), -1, "{game}");
            }
        }
    }

    #[test]
    fn installed_models_resolve_material_and_target_damage_section_pickers() {
        let definitions = crate::core::bundled::locate_definitions_root();
        for (game, rel) in [
            ("halo2_mcc", "objects/characters/brute/brute.model"),
            ("halo3_mcc", "objects/characters/masterchief/masterchief.model"),
            ("halo3odst_mcc", "objects/characters/brute/brute.model"),
            ("haloreach_mcc", "objects/characters/spartan_jorge/spartan_jorge.model"),
            ("halo2amp_mcc", "objects/characters/storm_masterchief/storm_masterchief.model"),
        ] {
            let targets = blam_tags::index_targets::IndexTargets::load(definitions.join(game)).unwrap();
            let path = std::path::PathBuf::from(crate::core::test_kits::tag_path(game, rel));
            if !path.exists() { eprintln!("skip {game}: installed model not available"); continue; }
            let tag = crate::core::source::read_tag_at_path(&path, GameId::from_id(game), Some(&definitions), u32::from_be_bytes(*b"hlmt")).unwrap();
            let root = tag.root();
            let modern = root.field_path("model materials").is_some();
            for holder_path in if modern {
                ["model materials[0]", "model targets[0]"]
            } else {
                ["materials[0]", "targets[0]"]
            } {
                let holder = root.descend(holder_path).expect("model has materials and targets");
                let field = holder.field_path("damage section").unwrap();
                let target = block_index_target_options(&holder, &field, Some(root), holder_path, &targets)
                    .unwrap_or_else(|| panic!("{game}: {holder_path} must resolve damage sections"));
                let sections = root.field_path(&target.path).unwrap().as_block().unwrap();
                assert!(target.len > 0, "{game}");
                let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
                eprintln!("{game}: {} -> {labels:?}", target.path);
                for (index, label) in labels.iter().enumerate() {
                    let name = sections.element(index).unwrap().read_string_id("name").unwrap();
                    assert!(!name.is_empty());
                    assert!(label.contains(&name), "{game}: {label:?} should identify {name:?}");
                }
            }
        }
    }

    #[test]
    fn indirect_damage_section_uses_named_sections_and_tracks_block_edits() {
        use crate::core::document::apply::{apply_field_edit, apply_one_block_op_with_targets};
        use crate::core::document::ops::{BlockOp, BlockOpKind};
        for game in ["halo2_mcc", "halo3_mcc", "halo3odst_mcc"] {
            let targets = blam_tags::index_targets::IndexTargets::load(crate::core::bundled::locate_definitions_root().join(game)).unwrap();
            let mut tag = TagFile::new(crate::app::test_definition_path(&format!("{game}/model.json"))).unwrap();
            let op = |tag: &mut TagFile, path: &str, kind| {
                apply_one_block_op_with_targets(tag, &BlockOp { path: path.into(), kind }, &targets).unwrap();
            };
            op(&mut tag, "new damage info", BlockOpKind::Add);
            let sections = "new damage info[0]/damage sections";
            for name in ["body", "shield"] {
                op(&mut tag, sections, BlockOpKind::Add);
                let index = tag.root().field_path(sections).unwrap().as_block().unwrap().len() - 1;
                apply_field_edit(&mut tag, &format!("{sections}[{index}]/name"), name).unwrap();
            }
            let field_path = "new damage info[0]/indirect damage section";
            apply_field_edit(&mut tag, field_path, "1").unwrap();
            // Embedded layouts retain custom index types, too. The picker
            // must work without changing those types or serializing metadata.
            let bytes = tag.write_to_bytes().unwrap();
            for mut tag in [tag, TagFile::read_from_bytes(&bytes).unwrap()] {
                let root = tag.root();
                let holder = root.descend("new damage info[0]").unwrap();
                let field = holder.field_path("indirect damage section").unwrap();
                assert_eq!(field.field_type(), blam_tags::TagFieldType::CustomShortBlockIndex);
                let target = block_index_target_options(&holder, &field, Some(root), "new damage info[0]", &targets)
                    .unwrap_or_else(|| panic!("{game}: indirect damage section needs a named picker"));
                assert_eq!(target.len, 2);
                assert_eq!(root.field_path(&target.path).unwrap().as_block().unwrap().definition().name(), "global_damage_section_block");
                let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
                assert!(labels[0].contains("body") && labels[1].contains("shield"), "{game}: {labels:?}");
                op(&mut tag, sections, BlockOpKind::Insert(0));
                assert!(matches!(tag.root().field_path(field_path).unwrap().value(), Some(TagFieldData::CustomShortBlockIndex(2))));
                op(&mut tag, sections, BlockOpKind::Reorder { order: vec![2, 0, 1] });
                assert!(matches!(tag.root().field_path(field_path).unwrap().value(), Some(TagFieldData::CustomShortBlockIndex(0))));
                op(&mut tag, sections, BlockOpKind::Delete(0));
                assert!(matches!(tag.root().field_path(field_path).unwrap().value(), Some(TagFieldData::CustomShortBlockIndex(-1))));
            }
        }
    }

    #[test]
    fn installed_models_resolve_their_indirect_damage_section_picker() {
        let definitions = crate::core::bundled::locate_definitions_root();
        for (game, rel) in [
            ("halo2_mcc", "objects/characters/brute/brute.model"),
            ("halo3_mcc", "objects/characters/masterchief/masterchief.model"),
            ("halo3odst_mcc", "objects/characters/brute/brute.model"),
        ] {
            let targets = blam_tags::index_targets::IndexTargets::load(definitions.join(game)).unwrap();
            let path = std::path::PathBuf::from(crate::core::test_kits::tag_path(game, rel));
            if !path.exists() { eprintln!("skip {game}: installed model not available"); continue; }
            let tag = crate::core::source::read_tag_at_path(&path, GameId::from_id(game), Some(&definitions), u32::from_be_bytes(*b"hlmt")).unwrap();
            let root = tag.root();
            let holder = root.descend("new damage info[0]").unwrap();
            let field = holder.field_path("indirect damage section").unwrap();
            eprintln!("{game}: {} / {}", holder.name(), field.name());
            let target = block_index_target_options(&holder, &field, Some(root), "new damage info[0]", &targets)
                .unwrap_or_else(|| panic!("{game}: saved model must resolve damage sections"));
            let sections = holder.field_path("damage sections").unwrap().as_block().unwrap();
            assert_eq!(target.len, sections.len());
            assert!(target.len > 0);
            let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
            eprintln!("{game}: {labels:?}");
            for (index, label) in labels.iter().enumerate() {
                let name = sections.element(index).unwrap().read_string_id("name").unwrap();
                assert!(!name.is_empty());
                assert!(label.contains(&name), "{game}: {label:?} should identify {name:?}");
            }
        }
    }

    #[test]
    fn block_index_target_uses_the_renderers_exact_widget_path() {
        let tag = TagFile::new(crate::app::test_definition_path(
            "haloreach_mcc/test_tag.json",
        ))
        .unwrap();
        let root = tag.root();
        let index = root
            .fields_all()
            .find(|field| field.name() == "short block index")
            .unwrap();
        let target = block_index_target_options(&root, &index, Some(root), "", &Default::default())
            .unwrap()
            .path;

        assert!(target.contains('#'), "target should carry an exact ordinal");
        assert!(
            root.field_path(&target).is_some(),
            "target path should resolve exactly"
        );
    }

    /// Reproduction probe for "a tag added to the scenario vehicle palette does
    /// not appear in the vehicles block's dropdown until save + reopen".
    /// Runs the same add-then-set-reference flow on every editing kit present.
    #[test]
    fn palette_addition_reaches_the_block_index_dropdown() {
        let cases = [
            ("halo3_mcc", "levels/multi/riverworld/riverworld.scenario"),
            ("haloreach_mcc", "levels/multi/35_island/35_island.scenario"),
            (
                "halo2_mcc",
                "scenarios/solo/05a_deltaapproach/05a_deltaapproach.scenario",
            ),
            ("haloce_mcc", "levels/d40/d40.scenario"),
        ];
        let defs = std::path::Path::new("definitions");
        let names = crate::core::format::TagNameIndex::default();
        let group = u32::from_be_bytes(*b"scnr");
        let mut failures = Vec::new();

        for (game, rel) in cases {
            let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(game, "")).join(rel);
            if !tag_path.exists() {
                eprintln!("skip {game}: {} missing", tag_path.display());
                continue;
            }
            let Ok(mut tag) =
                crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
            else {
                eprintln!("skip {game}: could not read scenario");
                continue;
            };
            // The rules the app resolves with, not an empty table that
            // leaves every annotated field to its declared fallback.
            let targets = blam_tags::index_targets::IndexTargets::load(defs.join(game)).unwrap();

            // The dropdown a `vehicles` element's block-index field would show.
            let options = |tag: &blam_tags::TagFile| -> Option<Vec<String>> {
                let root = tag.root();
                for field in root.fields_all() {
                    if let Some(block) = field.as_block()
                        && field.name() == "vehicles"
                        && let Some(element) = block.element(0)
                    {
                        for sub in element.fields_all() {
                            if sub.definition().block_index_target().is_some()
                                && let Some(target) = block_index_target_options(
                                    &element,
                                    &sub,
                                    Some(root),
                                    "vehicles[0]", &targets)
                                && target.path.contains("palette")
                            {
                                return Some(block_index_target_labels(
                                    Some(root),
                                    &target,
                                    &names,
                                ));
                            }
                        }
                    }
                }
                None
            };
            let palette_len = |tag: &blam_tags::TagFile| -> Option<usize> {
                tag.root().fields_all().find_map(|field| {
                    (field.name() == "vehicle palette")
                        .then(|| field.as_block().map(|block| block.len()))
                        .flatten()
                })
            };

            let Some(before) = options(&tag) else {
                eprintln!("skip {game}: no vehicles block-index field resolved");
                continue;
            };
            let before_len = palette_len(&tag).unwrap_or(0);
            let mut dirty = Dirty::default();
            let status = crate::core::document::apply::apply_block_ops(
                &mut tag,
                vec![BlockOp {
                    path: "vehicle palette".to_owned(),
                    kind: BlockOpKind::Add,
                }],
                &mut dirty,
            );
            let after_len = palette_len(&tag).unwrap_or(0);
            let after = options(&tag).unwrap_or_default();
            eprintln!(
                "{game}: palette {before_len} -> {after_len}, dropdown {} -> {} ({status:?})",
                before.len(),
                after.len()
            );
            if after_len != before_len + 1 {
                failures.push(format!("{game}: palette did not grow"));
                continue;
            }
            if after.len() != before.len() + 1 {
                failures.push(format!(
                    "{game}: dropdown stayed at {} option(s) after the palette grew to {after_len}",
                    after.len()
                ));
                continue;
            }
            // And the label follows the reference the user then sets.
            let edit = PendingFieldEdit {
                path: format!("vehicle palette[{before_len}]/name"),
                input: "objects/vehicles/warthog/warthog.vehicle".to_owned(),
            };
            let applied =
                crate::core::document::apply::apply_pending_edits(&mut tag, vec![edit], &mut dirty, GameId::from_id(game));
            let labelled = options(&tag).unwrap_or_default();
            let last = labelled.last().cloned().unwrap_or_default();
            eprintln!("{game}: new label {last:?} ({:?})", applied.status);
            if !last.contains("warthog") {
                failures.push(format!(
                    "{game}: label did not pick up the reference: {last:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Every block-index field in a tag, at every depth, with the struct path
    /// the app itself would render it under (`name#ordinal` segments) -- so the
    /// ancestor walk in `block_index_target_options` is exercised through
    /// `root.descend`, not just the root-level shortcut.
    fn collect_block_index_fields(
        st: &blam_tags::TagStruct<'_>,
        path: &str,
        out: &mut Vec<String>,
        depth: usize,
    ) {
        if depth > 6 || out.len() > 400 {
            return;
        }
        for field in st.fields_all() {
            let field_path = crate::core::document::value::append_field_path_for(path, &field);
            if field.definition().block_index_target().is_some() {
                out.push(path.to_owned());
            }
            if let Some(block) = field.as_block()
                && !block.is_empty()
                && let Some(element) = block.element(0)
            {
                let element_path = format!("{field_path}[0]");
                collect_block_index_fields(&element, &element_path, out, depth + 1);
            }
        }
    }

    /// The general form of Crisp's report: for a block-index field anywhere in
    /// a tag, adding an element to the block it targets must be offered by the
    /// dropdown immediately, with no save and reopen.
    #[test]
    fn adding_to_a_targeted_block_reaches_its_dropdown_at_every_depth() {
        let defs = std::path::Path::new("definitions");
        let cases = [
            (
                "halo3_mcc",
                "levels/multi/riverworld/riverworld.scenario",
                *b"scnr",
            ),
            (
                "haloreach_mcc",
                "levels/multi/35_island/35_island.scenario",
                *b"scnr",
            ),
        ];
        let mut failures = Vec::new();
        let mut checked = 0usize;

        for (game, rel, group_bytes) in cases {
            let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(game, "")).join(rel);
            if !tag_path.exists() {
                eprintln!("skip {game}: {} missing", tag_path.display());
                continue;
            }
            let group = u32::from_be_bytes(group_bytes);
            let Ok(tag) = crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
            else {
                eprintln!("skip {game}: unreadable");
                continue;
            };
            // The rules the app resolves with (see the palette test).
            let targets = blam_tags::index_targets::IndexTargets::load(defs.join(game)).unwrap();
            let mut struct_paths = Vec::new();
            collect_block_index_fields(&tag.root(), "", &mut struct_paths, 0);
            struct_paths.sort();
            struct_paths.dedup();
            eprintln!(
                "{game}: {} struct(s) holding block-index fields",
                struct_paths.len()
            );

            for struct_path in struct_paths.iter().take(40) {
                // Re-read per case: each one mutates the tag.
                let Ok(mut tag) =
                    crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
                else {
                    continue;
                };
                let resolve = |tag: &blam_tags::TagFile| -> Option<(String, usize)> {
                    let root = tag.root();
                    let st = if struct_path.is_empty() {
                        root
                    } else {
                        root.descend(struct_path)?
                    };
                    for field in st.fields_all() {
                        if field.definition().block_index_target().is_some()
                            && let Some(target) =
                                block_index_target_options(&st, &field, Some(root), struct_path, &targets)
                        {
                            return Some((target.path, target.len));
                        }
                    }
                    None
                };
                let Some((target, before)) = resolve(&tag) else {
                    continue;
                };
                let mut dirty = Dirty::default();
                let status = crate::core::document::apply::apply_block_ops(
                    &mut tag,
                    vec![BlockOp {
                        path: target.clone(),
                        kind: BlockOpKind::Add,
                    }],
                    &mut dirty,
                );
                if status.as_deref().is_some_and(|s| s.contains("failed")) {
                    eprintln!("  {struct_path:?} -> {target:?}: add failed: {status:?}");
                    continue;
                }
                let after = resolve(&tag).map(|(_, n)| n).unwrap_or(0);
                checked += 1;
                if after != before + 1 {
                    failures.push(format!(
                        "{game} {struct_path:?} -> target {target:?}: {before} option(s) before, \
                         {after} after adding an element (expected {})",
                        before + 1
                    ));
                }
            }
        }
        eprintln!("checked {checked} block-index field(s)");
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Crisp's report, stated exactly: adding an element to a block must make
    /// that block's own instance selector offer it, without a save and reopen.
    /// The selector lists `0..block.len()`, so this checks the length the
    /// renderer would read on the next frame.
    #[test]
    fn adding_an_element_grows_the_blocks_own_length() {
        let defs = std::path::Path::new("definitions");
        let cases = [
            (
                "halo3_mcc",
                "levels/multi/riverworld/riverworld.scenario",
                *b"scnr",
            ),
            (
                "haloreach_mcc",
                "levels/multi/35_island/35_island.scenario",
                *b"scnr",
            ),
            (
                "halo2_mcc",
                "scenarios/solo/05a_deltaapproach/05a_deltaapproach.scenario",
                *b"scnr",
            ),
            ("haloce_mcc", "levels/d40/d40.scenario", *b"scnr"),
        ];
        let mut failures = Vec::new();

        for (game, rel, group_bytes) in cases {
            let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(game, "")).join(rel);
            if !tag_path.exists() {
                eprintln!("skip {game}: missing");
                continue;
            }
            let group = u32::from_be_bytes(group_bytes);
            let Ok(tag) = crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
            else {
                eprintln!("skip {game}: unreadable");
                continue;
            };
            // Root-level blocks, split by whether they start empty: an
            // empty-on-disk block is the case that has bitten before.
            let mut blocks: Vec<(String, usize)> = Vec::new();
            for field in tag.root().fields_all() {
                if let Some(block) = field.as_block() {
                    blocks.push((field.name().to_owned(), block.len()));
                }
            }
            let empty = blocks.iter().filter(|(_, n)| *n == 0).count();
            eprintln!("{game}: {} root block(s), {empty} empty", blocks.len());

            let mut checked = 0usize;
            let mut stale = 0usize;
            for (name, before) in blocks {
                let Ok(mut tag) =
                    crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
                else {
                    continue;
                };
                let mut dirty = Dirty::default();
                let status = crate::core::document::apply::apply_block_ops(
                    &mut tag,
                    vec![BlockOp {
                        path: name.clone(),
                        kind: BlockOpKind::Add,
                    }],
                    &mut dirty,
                );
                if status.as_deref().is_some_and(|s| s.contains("failed")) {
                    continue;
                }
                let after = tag
                    .root()
                    .fields_all()
                    .find_map(|field| {
                        (field.name() == name)
                            .then(|| field.as_block().map(|block| block.len()))
                            .flatten()
                    })
                    .unwrap_or(0);
                checked += 1;
                if after != before + 1 {
                    stale += 1;
                    failures.push(format!(
                        "{game} block {name:?}: len {before} -> {after} after adding an element \
                         (status {status:?})"
                    ));
                }
            }
            eprintln!("{game}: checked {checked} block(s), {stale} stale");
        }
        assert!(
            failures.is_empty(),
            "{} failure(s):\n{failures:#?}",
            failures.len()
        );
    }

    /// One frame with one trackpad-sized scroll (small enough that egui
    /// applies it unsmoothed), returning `(smooth, raw)` as panes see them.
    fn scrolled(scroll_speed: f32) -> (f32, f32) {
        let ctx = egui::Context::default();
        let mut seen = (0.0, 0.0);
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::Vec2::new(0.0, -4.0),
                    modifiers: Default::default(),
                }],
                ..Default::default()
            },
            |_| {
                apply_scroll_speed(&ctx, scroll_speed);
                let options = input_options(&ctx);
                seen = ctx.input(|input| {
                    (input.smooth_scroll_delta.y, raw_wheel_delta(input, &options).y)
                });
            },
        );
        seen
    }

    #[test]
    fn scroll_speed_scales_scrolling_but_not_viewport_zoom() {
        assert_eq!(scrolled(1.0), (-4.0, -4.0), "100% is egui's own speed");
        assert_eq!(scrolled(2.5), (-10.0, -4.0));
        assert_eq!(scrolled(0.5), (-2.0, -4.0));
    }

    /// A Windows wheel notch arrives in lines, which egui smooths over many
    /// frames; the distance travelled over the whole notch scales too.
    #[test]
    fn scroll_speed_scales_a_whole_smoothed_wheel_notch() {
        let travelled = |scroll_speed: f32| {
            let ctx = egui::Context::default();
            let mut total = 0.0;
            for frame in 0..240 {
                let events = if frame == 0 {
                    vec![egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                        phase: egui::TouchPhase::Move,
                        unit: egui::MouseWheelUnit::Line,
                        delta: egui::Vec2::new(0.0, -1.0),
                        modifiers: Default::default(),
                    }]
                } else {
                    Vec::new()
                };
                let _ = crate::app::run_ui_test(
                    &ctx,
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |_| {
                        apply_scroll_speed(&ctx, scroll_speed);
                        total += ctx.input(|input| input.smooth_scroll_delta.y);
                    },
                );
            }
            total
        };
        let base = travelled(1.0);
        assert!((base + 40.0).abs() < 0.01, "one line is 40 points: {base}");
        assert!((travelled(3.0) - base * 3.0).abs() < 0.01);
    }

    const VIEWPORT: egui::Rect = egui::Rect {
        min: egui::Pos2::new(0.0, 150.0),
        max: egui::Pos2::new(400.0, 350.0),
    };

    #[test]
    fn an_open_dropdown_scrolls_without_cycling_a_covered_dropdown() {
        for covered_first in [false, true] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            set_combo_scroll_cycle_enabled(&ctx, true);
            let mut time = 0.0;
            let mut selected = 0;
            let mut frame = |events| {
                time += 0.1;
                let mut top = egui::Rect::NOTHING;
                let mut covered = egui::Rect::NOTHING;
                let mut covered_layer = egui::LayerId::background();
                let mut row_y = 0.0;
                let mut open = false;
                let _ = crate::app::run_ui_test(&ctx, egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 700.0))),
                    time: Some(time), events, focused: true, ..Default::default()
                }, |ui| {
                    begin_wheel_gesture(&ctx);
                    let mut draw = |is_top| {
                        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("overlapping_dropdown", is_top))
                            .max_rect(egui::Rect::from_min_size(egui::pos2(10.0, if is_top { 10.0 } else { 150.0 }), Vec2::new(280.0, 24.0))));
                        let (output, delta) = combo_box_with_scroll(&mut child,
                            ValueComboBox::from_id_salt("choices").width(280.0)
                                .selected_text(if is_top { "Open options".into() } else { format!("Covered choice {selected}") }),
                            |ui| {
                                for index in 0..if is_top { 80 } else { 3 } {
                                    let row = ui.selectable_label(index == 0, format!("Choice {index}"));
                                    if is_top && index == 0 { row_y = row.rect.top(); }
                                }
                            });
                        if is_top {
                            top = output.response.rect;
                            open = output.inner.is_some();
                        } else {
                            covered = output.response.rect;
                            covered_layer = output.response.layer_id;
                            if let Some(next) = delta.and_then(|delta| combo_scroll_next_index(selected, 3, delta)) { selected = next; }
                        }
                    };
                    draw(!covered_first);
                    draw(covered_first);
                    end_wheel_gesture(&ctx);
                });
                (top, covered, covered_layer, row_y, open, selected)
            };
            let initial = frame(vec![]);
            let at = initial.0.center();
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerMoved(at), egui::Event::PointerButton {
                    pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
                }]);
            }
            for _ in 0..4 { frame(vec![]); }
            let before = frame(vec![]);
            assert!(before.4, "the real options popup is open");
            let at = before.1.center();
            frame(vec![egui::Event::PointerMoved(at)]);
            assert_ne!(ctx.layer_id_at(at), Some(before.2), "the menu covers the other dropdown");
            let wheel = || egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -40.0), modifiers: Default::default(), phase: egui::TouchPhase::Move };
            for _ in 0..6 { frame(vec![wheel()]); }
            let after = frame(vec![]);
            assert_eq!(after.5, 0, "covered_first={covered_first}: scrolling the menu must not change the covered value");
            assert!(before.3 - after.3 > 50.0, "the visible options still scroll");
            frame(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None,
                pressed: true, repeat: false, modifiers: Default::default() }]);
            for _ in 0..4 { frame(vec![]); }
            assert_eq!(frame(vec![wheel()]).5, 1, "an uncovered closed dropdown still supports wheel cycling");
        }
    }

    #[test]
    fn small_trackpad_wheel_events_step_a_dropdown_once_a_line_not_once_a_frame() {
        let line = 40.0;
        let (mut carried, mut steps) = (0.0, 0);
        for _ in 0..20 {
            let (step, rest) = wheel_travel_step(carried - 4.0, line);
            carried = rest;
            steps += step;
        }
        assert_eq!(steps, 2, "80 points of travel are two lines");
        assert_eq!(wheel_travel_step(40.0, line).0, -1, "one mouse notch is one step");
        assert_eq!(wheel_travel_step(400.0, line).0, -1, "at most one step a frame");
        assert!(wheel_travel_step(400.0, line).1 < line);
    }
    const OVER_PANEL: egui::Pos2 = egui::Pos2::new(200.0, 50.0);
    const OVER_VIEWPORT: egui::Pos2 = egui::Pos2::new(200.0, 250.0);

    /// One frame of a scrolling pane with a viewport in it: optionally a
    /// wheel event at `pointer`. Returns the viewport's zoom travel and the
    /// pane's scroll offset after the frame.
    fn frame(ctx: &egui::Context, wheel: bool, pointer: egui::Pos2) -> (Option<f32>, f32) {
        let mut events = vec![egui::Event::PointerMoved(pointer)];
        if wheel {
            // Trackpad-sized, so egui applies it this frame rather than
            // smoothing it over the next ones.
            events.push(egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::Vec2::new(0.0, -4.0),
                modifiers: Default::default(),
            });
        }
        let mut zoom = None;
        let mut offset = 0.0;
        let _ = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(400.0, 400.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                begin_wheel_gesture(ctx);
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        let output = crate::app::ScrollArea::vertical().animated(false).show(ui, |ui| {
                            ui.allocate_exact_size(
                                egui::Vec2::new(400.0, 150.0),
                                egui::Sense::hover(),
                            );
                            let (_, response) = ui.allocate_exact_size(
                                VIEWPORT.size(),
                                egui::Sense::click_and_drag(),
                            );
                            zoom = viewport_wheel_zoom(ui, &response);
                            ui.allocate_exact_size(
                                egui::Vec2::new(400.0, 4000.0),
                                egui::Sense::hover(),
                            );
                        });
                        offset = output.state.clamped_offset().y;
                    });
                end_wheel_gesture(ctx);
            },
        );
        (zoom, offset)
    }

    /// A pane that has been on screen a frame, as any the user scrolls has:
    /// egui hit-tests against the previous frame's widgets, so nothing is
    /// hovered on the first.
    fn ctx(pointer: egui::Pos2) -> egui::Context {
        let ctx = egui::Context::default();
        frame(&ctx, false, pointer);
        ctx
    }

    /// The reported defect: scrolling the pane, the cursor passes over the
    /// viewport, which took the wheel and zoomed instead of letting the pane
    /// keep scrolling.
    #[test]
    fn a_viewport_scrolled_past_mid_gesture_does_not_zoom() {
        let ctx = ctx(OVER_PANEL);
        let (zoom, mut offset) = frame(&ctx, true, OVER_PANEL);
        assert_eq!(zoom, None);
        assert!(offset > 0.0, "the pane scrolled");
        for _ in 0..5 {
            let (zoom, next) = frame(&ctx, true, OVER_VIEWPORT);
            assert_eq!(zoom, None, "the viewport stole a panel scroll");
            assert!(
                next > offset,
                "the pane stopped scrolling under the viewport"
            );
            offset = next;
        }
    }

    /// Deliberate use still zooms, and the pane under the viewport holds
    /// still while it does.
    #[test]
    fn a_viewport_pointed_at_first_zooms_and_the_pane_holds() {
        let ctx = ctx(OVER_VIEWPORT);
        for _ in 0..3 {
            let (zoom, offset) = frame(&ctx, true, OVER_VIEWPORT);
            assert_eq!(zoom, Some(-4.0));
            assert_eq!(offset, 0.0, "the pane scrolled under a zoom");
        }
    }

    #[test]
    fn zoom_speed_scales_the_zoom() {
        let ctx = ctx(OVER_VIEWPORT);
        set_zoom_speed(&ctx, 2.5);
        assert_eq!(frame(&ctx, true, OVER_VIEWPORT).0, Some(-10.0));
    }

    /// One frame: optionally a wheel event, and a dropdown at `rect` asking
    /// whether it may cycle. Returns whether it was allowed to.
    fn dropdown_frame(ctx: &egui::Context, wheel: bool, pointer: egui::Pos2, rect: egui::Rect) -> bool {
        let mut events = vec![egui::Event::PointerMoved(pointer)];
        if wheel {
            events.push(egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Line,
                delta: egui::Vec2::new(0.0, -1.0),
                modifiers: Default::default(),
            });
        }
        let mut claimed = false;
        let _ = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(400.0, 400.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                begin_wheel_gesture(ctx);
                egui::CentralPanel::default().show(ui, |ui| {
                    let response = ui.allocate_rect(rect, egui::Sense::hover());
                    claimed = dropdown_wheel_delta(ui, &response, false).is_some();
                });
                end_wheel_gesture(ctx);
            },
        );
        claimed
    }

    fn cycling_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        set_combo_scroll_cycle_enabled(&ctx, true);
        ctx
    }

    const BOX_RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::new(10.0, 100.0),
        max: egui::Pos2::new(200.0, 120.0),
    };
    const OVER_BOX: egui::Pos2 = egui::Pos2::new(100.0, 110.0);
    const ABOVE_BOX: egui::Pos2 = egui::Pos2::new(100.0, 20.0);

    /// The reported defect: scrolling a tag pane, the cursor passes over a
    /// dropdown, and the dropdown silently changes value. The gesture started as
    /// panel scrolling and must stay panel scrolling.
    #[test]
    fn a_dropdown_scrolled_past_mid_gesture_does_not_change() {
        let ctx = cycling_ctx();
        // The gesture begins away from any dropdown.
        assert!(!dropdown_frame(&ctx, true, ABOVE_BOX, BOX_RECT));
        // Now the cursor slides over one while the wheel is still turning.
        for _ in 0..5 {
            assert!(
                !dropdown_frame(&ctx, true, OVER_BOX, BOX_RECT),
                "a dropdown claimed a wheel gesture that began as panel scrolling"
            );
        }
    }

    /// Deliberate use still works: point at a dropdown, then scroll.
    #[test]
    fn a_dropdown_pointed_at_first_still_cycles() {
        let ctx = cycling_ctx();
        // As in the live UI, draw the control before pointing and scrolling;
        // egui resolves hover against widgets from the previous pass.
        dropdown_frame(&ctx, false, OVER_BOX, BOX_RECT);
        assert!(
            dropdown_frame(&ctx, true, OVER_BOX, BOX_RECT),
            "a gesture starting on a dropdown should be the dropdown's"
        );
        // ...and keeps it for the rest of the gesture.
        assert!(dropdown_frame(&ctx, true, OVER_BOX, BOX_RECT));
    }

    /// After the wheel goes quiet the next turn is a fresh gesture, so stopping
    /// and pointing at a dropdown works without moving the mouse away first.
    #[test]
    fn a_pause_starts_a_new_gesture() {
        let ctx = cycling_ctx();
        assert!(!dropdown_frame(&ctx, true, ABOVE_BOX, BOX_RECT));
        assert!(!dropdown_frame(&ctx, true, OVER_BOX, BOX_RECT));
        // Frames with no wheel event: the gesture goes stale.
        for _ in 0..40 {
            dropdown_frame(&ctx, false, OVER_BOX, BOX_RECT);
        }
        assert!(
            dropdown_frame(&ctx, true, OVER_BOX, BOX_RECT),
            "a new gesture over a dropdown should be claimable"
        );
    }

    /// The preference still wins outright.
    #[test]
    fn the_preference_disables_it_entirely() {
        // Warmed up as the live UI is (hover resolves against the previous
        // pass), so only the preference differs between the two contexts.
        let enabled = cycling_ctx();
        dropdown_frame(&enabled, false, OVER_BOX, BOX_RECT);
        assert!(dropdown_frame(&enabled, true, OVER_BOX, BOX_RECT), "with the preference on, the same setup cycles");
        let disabled = cycling_ctx();
        set_combo_scroll_cycle_enabled(&disabled, false);
        dropdown_frame(&disabled, false, OVER_BOX, BOX_RECT);
        assert!(!dropdown_frame(&disabled, true, OVER_BOX, BOX_RECT));
    }

    // Foundation unit tests.

    #[test]
    fn parent_block_path_and_breadcrumb() {
        assert_eq!(parent_block_path("definitions/skeleton nodes"), None);
        assert_eq!(parent_block_path("regions[0]/definitions/skeleton nodes").as_deref(), Some("regions"));
        assert_eq!(
            parent_block_path("regions[0]/permutations").as_deref(),
            Some("regions")
        );
        assert_eq!(parent_block_path("a/b/c"), None);
        assert_eq!(parent_block_path("a/b[3]"), None);
        assert_eq!(parent_block_path("regions"), None);

        assert_eq!(
            breadcrumb_for_path("regions[0]/permutations"),
            "regions › permutations"
        );
        assert_eq!(breadcrumb_for_path("variants"), "variants");
    }

    /// A closed block-index dropdown builds the label it shows, not one per
    /// element of its target block. Every block-index field on screen used to
    /// build all of them every frame, so a frame's labels grew with the size
    /// of every block an index pointed into.
    #[test]
    fn closed_block_index_dropdowns_do_not_label_every_target_element() {
        let mut tag = TagFile::new(crate::app::test_definition_path(
            "haloreach_mcc/test_tag.json",
        ))
        .unwrap();
        let target = {
            let root = tag.root();
            let index = root
                .fields_all()
                .find(|field| field.name() == "short block index")
                .unwrap();
            block_index_target_options(&root, &index, Some(root), "", &Default::default())
                .expect("the test tag's block index resolves")
                .path
        };
        let grow = |tag: &mut TagFile, by: usize| {
            for _ in 0..by {
                crate::core::document::apply::apply_block_ops(
                    tag,
                    vec![BlockOp {
                        path: target.clone(),
                        kind: BlockOpKind::Add,
                    }],
                    &mut Dirty::default(),
                );
            }
        };
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let labels_for_one_frame = |tag: &TagFile| {
            DROPDOWN_LABELS_BUILT.with(|count| count.set(0));
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                // With the tag's root, as the app draws it: the block-index
                // row labels through the labeller only when it has one.
                let mut sinks = crate::app::editor::state::EditSinks::default();
                let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
                edit.root = Some(tag.root());
                edit.group_tag = tag.header.group_tag;
                edit.game = Some(GameId::HaloReach);
                edit.definitions_root = Some(definitions_root.as_path());
                edit.editable = true;
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_fields_with_docs(
                        ui,
                        &tag.root(),
                        FieldScope { names: &TagNameIndex::default(), depth: 0, expert_mode: true, path_prefix: "" },
                        &mut edit,
                        None,
                    );
                });
            });
            DROPDOWN_LABELS_BUILT.with(std::cell::Cell::get)
        };

        grow(&mut tag, 8);
        crate::core::document::apply::apply_field_edit(&mut tag, "short block index", "2").unwrap();
        let small = labels_for_one_frame(&tag);
        grow(&mut tag, 32);
        let large = labels_for_one_frame(&tag);

        assert!(small > 0, "the closed dropdown labels its own value, so the counter is live");
        assert_eq!(
            small, large,
            "a frame built {small} labels over 8 target elements and {large} over 40"
        );
    }

    /// What one frame of [`TextBoxRows`] showed.
    struct TextBoxFrame {
        /// Texts in view, as `text@y`, sorted.
        shown: Vec<String>,
        /// How far the field list is scrolled.
        offset: f32,
        /// The text data field's box, and its resize grip.
        text_box: Option<egui::Rect>,
        grip: Option<egui::Rect>,
        /// Where the box's first line is painted.
        first_line: Option<f32>,
    }

    /// A tag of rows with a text data field `notes` holding `text` between
    /// them, drawn in a scroll area as the tag pane draws them, step by step:
    /// each step is the scroll offset to set (when it changes) and the events
    /// of that frame.
    struct TextBoxRows {
        root: std::path::PathBuf,
        tag: TagFile,
    }

    impl TextBoxRows {
        fn new(text: &str) -> Self {
            let root = crate::core::test_kits::unique_temp_path("data-rows");
            let game = root.join("haloreach_mcc");
            std::fs::create_dir_all(&game).unwrap();
            let mut fields: Vec<String> =
                (0..3).map(|n| format!(r#"{{"type":"long_integer","name":"before_{n}"}}"#)).collect();
            fields.push(r#"{"type":"data","name":"notes","definition":"notes_text"}"#.to_owned());
            fields.extend((0..40).map(|n| format!(r#"{{"type":"long_integer","name":"after_{n:02}"}}"#)));
            fields.push(r#"{"type":"terminator","name":null}"#.to_owned());
            std::fs::write(
                game.join("data_rows.json"),
                format!(
                    r#"{{"name":"data_rows","tag":"drow","version":1,"flags":0,"block":"data_rows_block",
                        "blocks":{{"data_rows_block":{{"max_count":1,"struct":"data_rows_struct"}}}},
                        "structs":{{"data_rows_struct":{{"guid":"00112233445566778899aabbccddeeff","size":192,"fields":[{}]}}}},
                        "datas":{{"notes_text":{{"flags":2,"alignment_bits":0,"max_size":65536}}}}}}"#,
                    fields.join(",")
                ),
            )
            .unwrap();
            let mut tag = TagFile::new(game.join("data_rows.json")).unwrap();
            let mut bytes = text.as_bytes().to_vec();
            bytes.push(0);
            tag.root_mut().field_path_mut("notes").unwrap().set(TagFieldData::Data(bytes)).unwrap();
            Self { root, tag }
        }

        fn run(&self, culling: bool, steps: &[(f32, Vec<egui::Event>)]) -> Vec<TextBoxFrame> {
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::app::foundation_fonts());
            // The edit context's lifetime is the helper's own; test code may leak.
            let heights: &'static mut RowHeights = Box::leak(Box::default());
            let root: &'static std::path::Path = Box::leak(self.root.clone().into_boxed_path());
            let mut frames = Vec::new();
            with_test_edit_context(|edit| {
                edit.definitions_root = Some(root);
                edit.game = Some(GameId::HaloReach);
                edit.group_tag = self.tag.group().tag;
                // Rows are keyed by positional field path: `notes` is field 3.
                let grip_id = edit
                    .widget_id(("data_text", &format!("{}|notes#3", edit.tag_key)))
                    .with("resize")
                    .with("__resize_corner");
                edit.row_heights = Some(heights);
                for (index, (offset, events)) in steps.iter().enumerate() {
                    edit.row_heights.as_deref_mut().unwrap().begin(
                        RowHeightsBasis { layout: (0, 0), width: 900.0, pixels_per_point: 1.0, expert_mode: false, filtering: false },
                        culling,
                    );
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 500.0))),
                        time: Some(index as f64 / 30.0),
                        events: events.clone(),
                        ..Default::default()
                    };
                    let (mut shown_offset, mut grip) = (0.0, None);
                    let output = crate::app::run_ui_test(&ctx, input, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            // As the tag pane's: full width, so its floating scroll
                            // bar runs down the right edge.
                            let mut area = crate::app::ScrollArea::vertical().auto_shrink([false, false]);
                            // Set only when a step moves it, as a user's scroll does.
                            if index == 0 || steps[index - 1].0 != *offset {
                                area = area.vertical_scroll_offset(*offset);
                            }
                            shown_offset = area
                                .show(ui, |ui| {
                                    draw_fields_with_docs(ui, &self.tag.root(), FieldScope { names: &TagNameIndex::default(), depth: 0, expert_mode: false, path_prefix: "" }, edit, None);
                                })
                                .state
                                .clamped_offset()
                                .y;
                            // Read in the pass: egui forgets widgets once it ends.
                            grip = ui.ctx().read_response(grip_id).map(|response| response.rect);
                        });
                    });
                    let texts = output.shapes.iter().filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) if clipped.clip_rect.contains(text.pos) => Some((text.galley.text().to_owned(), text.pos.y)),
                        _ => None,
                    });
                    // Every input shares this fill. The multiline box is
                    // taller than this fixture's single-line fields.
                    let box_fill = foundation_input();
                    fn filled(shape: &egui::Shape, fill: egui::Color32) -> Option<egui::Rect> {
                        match shape {
                            egui::Shape::Rect(rect) if rect.fill == fill
                                && rect.rect.height() > BUTTON_HEIGHT => Some(rect.rect),
                            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| filled(shape, fill)),
                            _ => None,
                        }
                    }
                    let text_box = output.shapes.iter().find_map(|clipped| filled(&clipped.shape, box_fill));
                    let mut shown = Vec::new();
                    let mut first_line = None;
                    for (text, y) in texts {
                        if text.starts_with("line 00") {
                            first_line = Some(y);
                        }
                        shown.push(format!("{text}@{y:.0}"));
                    }
                    shown.sort();
                    frames.push(TextBoxFrame { shown, offset: shown_offset, text_box, grip, first_line });
                }
            });
            frames
        }

        /// Steps that settle, then drag the box's grip down by `by`.
        fn drag_grip(&self, by: f32) -> Vec<(f32, Vec<egui::Event>)> {
            let mut steps: Vec<(f32, Vec<egui::Event>)> = (0..3).map(|_| (0.0, Vec::new())).collect();
            let grip = self.run(false, &steps).last().unwrap().grip.expect("the text box has a resize grip").center();
            let press = |pos: egui::Pos2, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for step in 1..=3 {
                steps.push((0.0, vec![egui::Event::PointerMoved(grip - egui::vec2(30.0, 30.0) * (1.0 - step as f32 / 3.0))]));
            }
            steps.push((0.0, vec![press(grip, true)]));
            for step in 1..=6 {
                steps.push((0.0, vec![egui::Event::PointerMoved(grip + egui::vec2(0.0, by * step as f32 / 6.0))]));
            }
            steps.push((0.0, vec![press(grip + egui::vec2(0.0, by), false)]));
            steps.push((0.0, Vec::new()));
            steps
        }
    }

    impl Drop for TextBoxRows {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn numbered_lines(count: usize) -> String {
        (0..count).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\r\n")
    }

    fn top_of(frame: &TextBoxFrame, label: &str) -> f32 {
        frame
            .shown
            .iter()
            .find_map(|shown| shown.strip_prefix(&format!("{label}@")).map(|y| y.parse().unwrap()))
            .unwrap_or_else(|| panic!("{label} is not in view: {:?}", frame.shown))
    }

    /// A text data field's box resized by its grip changes its row's height,
    /// and rows out of view are stood in for by the height they had when last
    /// drawn. Resizing only happens with the row on screen, so the height kept
    /// for it follows; scrolled away and back, every row shows where it would
    /// with nothing skipped.
    #[test]
    fn a_resized_text_box_keeps_hidden_rows_in_place() {
        let rows = TextBoxRows::new(&numbered_lines(30));
        let mut steps = rows.drag_grip(150.0);
        let resized = steps.len() - 1;
        // Scrolled until the data row is above the view, then back.
        steps.extend([(900.0, Vec::new()), (900.0, Vec::new())]);
        let scrolled = steps.len() - 1;
        steps.extend([(0.0, Vec::new()), (0.0, Vec::new())]);
        let back = steps.len() - 1;

        let culled = rows.run(true, &steps);
        let all = rows.run(false, &steps);
        let grown = top_of(&culled[resized], "after_00") - top_of(&culled[2], "after_00");
        assert!(grown > 100.0, "the grip drag grew the box by {grown}");
        for (step, name) in [(resized, "resized"), (scrolled, "scrolled away"), (back, "scrolled back")] {
            assert_eq!(culled[step].shown, all[step].shown, "{name}: rows show where drawing every row puts them");
        }
    }

    /// The grip is the box's own corner, and the box grows no bigger than its
    /// text: dragged far past it, it stops where the text ends.
    #[test]
    fn a_text_box_grows_no_bigger_than_its_text() {
        let rows = TextBoxRows::new(&numbered_lines(30));
        let frames = rows.run(false, &rows.drag_grip(2000.0));
        let settled = &frames[2];
        let (text_box, grip) = (settled.text_box.unwrap(), settled.grip.unwrap());
        assert!(
            (grip.max - text_box.max).length() < 1.0,
            "the grip {grip:?} is not at the box's corner {text_box:?}"
        );
        assert!(text_box.width() <= 900.0 - DATA_TEXT_EDGE_GAP, "{text_box:?}");
        let grown = frames.last().unwrap().text_box.unwrap();
        assert!(grown.height() > settled.text_box.unwrap().height() + 100.0, "the box didn't grow: {grown:?}");
        // As tall as its 30 lines and their padding, and no taller.
        let ctx = egui::Context::default();
        let mut row_height = 0.0;
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            row_height = ui.fonts_mut(|fonts| fonts.row_height(&FontId::monospace(12.0)));
        });
        let text_height = 30.0 * row_height + 2.0 * DATA_TEXT_PADDING.y;
        assert!(
            (grown.height() - text_height).abs() < 2.0,
            "dragged far past its text, the box is {} tall, its text {text_height}",
            grown.height()
        );
    }

    /// The wheel over a box whose text can still scroll moves only the box;
    /// over a box that shows all its text, it moves the pane.
    #[test]
    fn the_wheel_scrolls_a_text_box_or_the_pane_never_both() {
        let wheel = |dy: f32| egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        };
        for (lines, box_scrolls) in [(60, true), (3, false)] {
            let rows = TextBoxRows::new(&numbered_lines(lines));
            let mut steps: Vec<(f32, Vec<egui::Event>)> = (0..3).map(|_| (0.0, Vec::new())).collect();
            let text_box = rows.run(false, &steps).last().unwrap().text_box.unwrap();
            let over = text_box.center();
            steps.push((0.0, vec![egui::Event::PointerMoved(over)]));
            // Well past the end of the box's 60 lines: what it can't use
            // used to scroll the pane on.
            for _ in 0..40 {
                steps.push((0.0, vec![egui::Event::PointerMoved(over), wheel(-40.0)]));
            }
            steps.extend((0..20).map(|_| (0.0, Vec::new())));
            let frames = rows.run(false, &steps);
            let (before, after) = (&frames[3], frames.last().unwrap());
            // How far the text sits into its box: the box's own scroll.
            let into_box = |frame: &TextBoxFrame| {
                frame.first_line.unwrap_or(f32::NEG_INFINITY) - frame.text_box.unwrap().top()
            };
            let box_moved = into_box(before) - into_box(after) > 1.0;
            if box_scrolls {
                assert!(box_moved, "{lines} lines: the box didn't scroll");
                assert_eq!(after.offset, 0.0, "{lines} lines: the pane scrolled along with the box");
            } else {
                assert!(after.offset > 1.0, "{lines} lines: the wheel didn't scroll the pane");
            }
        }
    }

    /// A data field gets the function editor when its definition says it
    /// holds a function, not when its bytes happen to parse as one: a Halo 3
    /// bitmap's processed pixels did, and showed a function editor.
    #[test]
    fn only_function_data_gets_the_function_editor() {
        let function = blam_tags::default_function_definition_bytes(blam_tags::io::Endian::Le);
        let painted = |group: &str, path: &str| {
            let mut tag = TagFile::new(crate::app::test_definition_path(&format!("halo3_mcc/{group}.json"))).unwrap();
            tag.root_mut().field_path_mut(path).unwrap().set(TagFieldData::Data(function.clone())).unwrap();
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::app::foundation_fonts());
            let mut texts = Vec::new();
            with_test_edit_context(|edit| {
                for _ in 0..2 {
                    let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                        // Keep the editor below the tag's preceding fields visible.
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 2000.0))),
                        ..Default::default()
                    }, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            crate::app::ScrollArea::vertical().show(ui, |ui| {
                                draw_fields_with_docs(ui, &tag.root(), FieldScope { names: &TagNameIndex::default(), depth: 0, expert_mode: false, path_prefix: "" }, edit, None);
                            });
                        });
                    });
                    texts = output
                        .shapes
                        .iter()
                        .filter_map(|clipped| match &clipped.shape {
                            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                }
            });
            texts
        };
        let bitmap = painted("bitmap", "processed pixel data");
        assert!(!bitmap.iter().any(|text| text == "Function Type"), "a bitmap's pixels drew a function editor");
        assert!(bitmap.iter().any(|text| text.starts_with("Data size:")), "{bitmap:?}");
        let widget = painted("gui_widget_color_animation_definition", "default function/data");
        assert!(widget.iter().any(|text| text == "Function Type"), "a function field drew no function editor: {widget:?}");
    }

    /// Documentation reflows when its pane changes width, preserving the text's
    /// explicit line breaks and its upright monospace styling.
    #[test]
    fn explanations_wrap_to_the_pane_and_keep_explicit_line_breaks() {
        let docs = crate::app::help::build_def_docs(&locate_definitions_root(), GameId::Halo3, "bitmap");
        let body = docs
            .all_entries()
            .find_map(|entry| match entry {
                DefEntry::Explanation { title, body } if title == "IMPORT DATA" => Some(body.clone()),
                _ => None,
            })
            .expect("the bitmap's IMPORT DATA explanation");
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut row_counts = Vec::new();
        for width in [400.0, 1000.0, 400.0] {
            let mut galley = None;
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 900.0))),
                    ..Default::default()
                };
                let output = crate::app::run_ui_test(&ctx, input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        draw_foundation_explanation_row(ui, "IMPORT DATA", Some(&body), 0, "import data", None);
                    });
                });
                galley = output.shapes.iter().find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text().contains("Everything below") => Some(text.galley.clone()),
                    _ => None,
                });
            }
            let galley = galley.expect("the explanation's text is painted");
            let format = &galley.job.sections[0].format;
            assert_eq!(format.font_id.family, egui::FontFamily::Monospace);
            assert!(!format.italics);
            let written = body.trim_end();
            assert!(written.starts_with("\n\n\n"), "the blank lines it was written with are kept");
            assert_eq!(galley.text(), written, "explicit line breaks and blank lines are retained");
            assert!(galley.size().x <= width - 48.0, "documentation stays within its padded pane");
            row_counts.push(galley.rows.len());
        }
        assert!(row_counts[0] > row_counts[1], "a narrower pane wraps into more rows");
        assert_eq!(row_counts[0], row_counts[2], "resizing back restores the same layout");
    }

    /// Halo 3's `left/right bleed` shows its name as written (with `/`, as
    /// Foundation does, not the `\` of its addressable name) and its range
    /// closed, though the definition leaves the `[` open.
    #[test]
    fn a_field_name_shows_as_written_with_its_range_closed() {
        let tag = TagFile::new(crate::app::test_definition_path("halo3_mcc/sound_mix.json")).unwrap();
        let docs: &'static _ = Box::leak(Box::new(crate::app::help::build_def_docs(
            &locate_definitions_root(),
            GameId::Halo3,
            "sound_mix",
        )));
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut texts = Vec::new();
        with_test_edit_context(|edit| {
            edit.docs = Some(docs);
            edit.expand_all = Some(true);
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 6000.0))),
                    ..Default::default()
                };
                let output = crate::app::run_ui_test(&ctx, input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        draw_fields_with_docs(ui, &tag.root(), FieldScope { names: &TagNameIndex::default(), depth: 0, expert_mode: false, path_prefix: "" }, edit, None);
                    });
                });
                texts = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
            }
        });
        assert!(texts.iter().any(|t| t == "left/right bleed"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.contains("left\\right")), "{texts:?}");
        assert!(
            texts.iter().any(|t| t == "real [0 = no bleed, 1 = swap left/right, 0.5 = mono]"),
            "{texts:?}"
        );
    }

    /// A tag's field names have lost their trailing `*` and `!` (shipped
    /// tags store them stripped, and so do layouts built from the
    /// definitions), so read-only and hidden come from the definition. A `!`
    /// field shows only in expert mode, and a `*` field is marked read-only.
    #[test]
    fn read_only_and_hidden_come_from_the_definition() {
        let root = crate::core::test_kits::unique_temp_path("marker-definitions");
        let game = root.join("haloreach_mcc");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(
            game.join("marker_test.json"),
            r#"{"name":"marker_test","tag":"mrkt","version":1,"flags":0,"block":"marker_test_block",
                "blocks":{"marker_test_block":{"max_count":1,"struct":"marker_test_struct"}},
                "structs":{"marker_test_struct":{"guid":"0123456789abcdef0123456789abcdef","size":12,
                  "fields":[{"type":"long_integer","name":"visible"},{"type":"long_integer","name":"locked*"},
                            {"type":"long_integer","name":"secret!"},{"type":"custom","name":"editor hook"},
                            {"type":"terminator","name":null}]}}}"#,
        )
        .unwrap();
        let tag = TagFile::new(game.join("marker_test.json")).unwrap();
        assert!(
            tag.root().fields().all(|field| !field.name().contains(['*', '!'])),
            "the tag's own names should be stripped, as a shipped tag's are"
        );
        // The edit context's lifetime is the helper's own; test code may leak.
        let docs: &'static _ =
            Box::leak(Box::new(crate::app::help::build_def_docs(&root, GameId::HaloReach, "marker_test")));
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let texts = |expert_mode: bool| -> Vec<String> {
            let mut texts = Vec::new();
            with_test_edit_context(|edit| {
                edit.docs = Some(docs);
                for _ in 0..2 {
                    let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            draw_fields_with_docs(
                                ui,
                                &tag.root(),
                                FieldScope { names: &TagNameIndex::default(), depth: 0, expert_mode, path_prefix: "" },
                                edit,
                                None,
                            );
                        });
                    });
                    // Read-only values fade as a whole, including their text.
                    texts = output
                        .shapes
                        .iter()
                        .filter_map(|clipped| match &clipped.shape {
                            egui::Shape::Text(text) if text.galley.text() == "0"
                                && text.galley.rows.iter().flat_map(|row| &row.visuals.mesh.vertices)
                                    .any(|vertex| vertex.color == text_dark().gamma_multiply(0.5)) =>
                                Some("<dimmed value>".to_owned()),
                            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                            _ => None,
                        })
                        .collect();
                }
            });
            texts
        };
        let normal = texts(false);
        assert!(normal.iter().any(|t| t == "visible"), "{normal:?}");
        assert!(normal.iter().any(|t| t == "locked"), "{normal:?}");
        assert!(!normal.iter().any(|t| t == "secret"), "a `!` field shows outside expert mode: {normal:?}");
        // Only the read-only field has dimmed value text, with no extra note.
        assert_eq!(
            normal.iter().filter(|t| *t == "<dimmed value>").count(),
            1,
            "only the `*` field is dimmed: {normal:?}"
        );
        assert!(!normal.iter().any(|t| t == "read-only"), "a read-only note: {normal:?}");
        let expert = texts(true);
        assert!(expert.iter().any(|t| t == "secret"), "expert mode hides a `!` field: {expert:?}");
        for texts in [&normal, &expert] {
            assert!(
                !texts.iter().any(|t| t == "editor hook" || t.starts_with("custom [")),
                "a custom field, which nothing here draws, is shown: {texts:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A field link opens the definition section holding its target, and leaves every other
    /// section (and every section while nothing links or filters) to its own state.
    #[test]
    fn a_field_link_opens_the_section_holding_its_target() {
        let link = |tag_key: &str| -> &'static FieldNav {
            Box::leak(Box::new(FieldNav {
                kit: KitId(0),
                tag_key: tag_key.to_owned(),
                field_path: "emitters#0[2]/particle lifespan#7".to_owned(),
                block_indices: Vec::new(),
                glow_until: 0.0,
            }))
        };
        let holding = ["emitters#0[0]/particle starting count#6", "emitters#0[0]/particle lifespan#7"]
            .map(str::to_owned);
        let elsewhere = ["emitters#0[0]/emitter name#0".to_owned()];
        with_test_edit_context(|edit| {
            assert_eq!(edit.section_open(&holding, false), None, "nothing links or filters");
            edit.field_nav = Some(link("test"));
            assert_eq!(edit.section_open(&holding, false), Some(true), "its target is inside");
            assert_eq!(edit.section_open(&elsewhere, false), None, "its target is not");
            edit.field_nav = Some(link("another tag"));
            assert_eq!(edit.section_open(&holding, false), None, "a link into another tag");
        });
    }

    /// A field navigation (reference jump, Find) selects the element holding
    /// its target in whatever pane draws the block. Panes are scoped `tile{N}`;
    /// the selection used to be written only under the pre-tiles `docked` /
    /// `floating` scopes, so no pane ever saw it.
    #[test]
    fn field_nav_selects_target_element_in_any_pane_scope() {
        let ctx = egui::Context::default();
        let nav = |glow_until: f64| FieldNav {
            kit: KitId(0),
            tag_key: "test".to_owned(),
            field_path: "sounds#2[3]/sound#0".to_owned(),
            block_indices: vec![("sounds#2".to_owned(), 3)],
            glow_until,
        };
        // The harness's context borrows for a lifetime local to its closure.
        let first: &'static FieldNav = Box::leak(Box::new(nav(10.0)));
        let second: &'static FieldNav = Box::leak(Box::new(nav(20.0)));
        let other_tag: &'static FieldNav = Box::leak(Box::new(FieldNav {
            tag_key: "other".to_owned(),
            ..nav(30.0)
        }));
        with_test_edit_context(|edit| {
            edit.view_scope = "tile7";
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert_eq!(block_selected_index(ui, edit, "sounds#2", 5), 0);

                    edit.field_nav = Some(first);
                    assert_eq!(block_selected_index(ui, edit, "sounds#2", 5), 3);
                    // Blocks off the target path are left alone.
                    assert_eq!(block_selected_index(ui, edit, "other#4", 5), 0);

                    // Applied once: paging while the target still glows sticks.
                    set_block_selected_index(ui, edit, "sounds#2", 1);
                    assert_eq!(block_selected_index(ui, edit, "sounds#2", 5), 1);

                    // A new navigation to the same block selects again.
                    edit.field_nav = Some(second);
                    assert_eq!(block_selected_index(ui, edit, "sounds#2", 5), 3);

                    // Another tag's navigation does not move this pane.
                    set_block_selected_index(ui, edit, "sounds#2", 2);
                    edit.field_nav = Some(other_tag);
                    assert_eq!(block_selected_index(ui, edit, "sounds#2", 5), 2);
                });
            });
        });
    }

    #[test]
    fn screen_flash_explanation_fallback_present() {
        let text = known_explanation_text("screen flash").unwrap();
        assert!(text.contains("There are seven screen flash types"));
        assert!(text.contains("LIGHTEN"));

        assert!(text.contains("DST'"));
    }

    #[test]
    fn internal_placeholder_titles_do_not_leak() {
        assert_eq!(
            inline_function_label("dirty whore", "rumble/low frequency rumble"),
            "function"
        );
        assert_eq!(
            visible_container_title("dirty whore", "rumble/low frequency rumble"),
            "low frequency rumble"
        );
        assert!(is_internal_schema_marker_name("HIDE_GROUP_ID"));
        assert!(is_internal_schema_marker_name("END_HIDE_GROUP_ID"));
        assert!(is_internal_schema_marker_name("whore function"));
    }

    #[test]
    fn format_block_size_label_is_stable_and_human_readable() {
        assert_eq!(format_block_size_label(2, 36), "2 x 36 B = 72 B");
        assert_eq!(format_block_size_label(64, 36), "64 x 36 B = 2.2 KiB");
    }

    #[test]
    fn combo_scroll_next_index_clamps_and_uses_delta_direction() {
        assert_eq!(combo_scroll_next_index(1, 3, 1), Some(2));
        assert_eq!(combo_scroll_next_index(1, 3, 120), Some(2));
        assert_eq!(combo_scroll_next_index(1, 3, -1), Some(0));
        assert_eq!(combo_scroll_next_index(1, 3, -120), Some(0));
        assert_eq!(combo_scroll_next_index(0, 3, -1), None);
        assert_eq!(combo_scroll_next_index(2, 3, 1), None);
        assert_eq!(combo_scroll_next_index(0, 0, 1), None);
    }

    #[test]
    fn a_block_index_past_its_block_shows_its_number_not_none() {
        assert_eq!(unresolved_block_index_text(-1), "<none>");
        assert_eq!(unresolved_block_index_text(7), "7. (out of range)");
    }

    #[test]
    fn a_wheel_from_out_of_range_lands_on_the_nearest_end() {
        assert_eq!(combo_scroll_next_i64(500, -1, 9, -1), Some(9));
        assert_eq!(combo_scroll_next_i64(500, -1, 9, 1), None);
        assert_eq!(combo_scroll_next_i64(-5, 0, 9, 1), Some(0));
        assert_eq!(combo_scroll_next_i64(-5, 0, 9, -1), None);
        assert_eq!(combo_scroll_next_i64(3, 0, 9, 1), Some(4));
        assert_eq!(combo_scroll_next_i64(9, 0, 9, 1), None);
    }

    #[test]
    fn foundation_selected_width_reserves_only_current_header_cells() {
        assert_eq!(foundation_selected_width(1_000.0), 398.0);
        assert_eq!(foundation_selected_width(500.0), 120.0);
        assert_eq!(foundation_selected_width(2_000.0), 420.0);
    }

    static PAKS: std::sync::LazyLock<&'static str> =
        std::sync::LazyLock::new(|| crate::core::test_kits::leak(&crate::core::test_kits::ce_paks()));

    /// Mirrors how the editor builds paths: the inherited-parent chain
    /// contributes a name-only prefix, leaves add `name#ordinal`.
    fn collect(st: blam_tags::TagStruct<'_>, prefix: &str, out: &mut Vec<String>, depth: usize) {
        if depth > 6 {
            return;
        }
        for (chain_struct, chain_prefix) in crate::app::editor::fields::inherited_struct_chain(st) {
            let base = if chain_prefix.is_empty() {
                prefix.to_string()
            } else if prefix.is_empty() {
                chain_prefix
            } else {
                format!("{prefix}/{chain_prefix}")
            };
            for field in chain_struct.fields() {
                if crate::app::editor::fields::is_inherited_parent_name(field.name()) {
                    continue;
                }
                let path = crate::app::editor::append_field_path_for(&base, &field);
                if let Some(block) = field.as_block() {
                    if let Some(child) = block.element(0) {
                        collect(child, &format!("{path}[0]"), out, depth + 1);
                    }
                } else if let Some(child) = field.as_struct() {
                    collect(child, &path, out, depth + 1);
                } else if field.value().is_some() {
                    out.push(path);
                }
            }
        }
    }

    #[test]
    fn every_ui_field_path_resolves_on_campaign_evolved_vehicles() {
        if !Path::new(*PAKS).exists() {
            eprintln!("skipping: {} not present", *PAKS);
            return;
        }
        let defs = Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions");
        let names = crate::core::format::TagNameIndex::load_from_definitions(&defs);
        let loaded =
            load_iostore_container_set(PathBuf::from(*PAKS), &names, &defs).expect("mount");
        let vehicles: Vec<_> = loaded
            .entries
            .iter()
            .filter(|e| e.display_path.ends_with(".vehicle"))
            .cloned()
            .collect();
        eprintln!("{} vehicle tags", vehicles.len());

        let mut total = 0usize;
        let mut broken: Vec<(String, String)> = Vec::new();
        for entry in vehicles.iter().take(8) {
            let Ok(mut tag) = read_entry(&loaded.source, entry) else {
                continue;
            };
            let mut paths = Vec::new();
            collect(tag.root(), "", &mut paths, 0);
            total += paths.len();
            for path in &paths {
                let mut root = tag.root_mut();
                if root.field_path_mut(path).is_none() {
                    broken.push((entry.display_path.clone(), path.clone()));
                }
            }
        }
        eprintln!("checked {total} paths; UNRESOLVABLE {}", broken.len());
        for (tagname, p) in broken.iter().take(30) {
            eprintln!("  {tagname}  ->  {p}");
        }
        assert!(broken.is_empty(), "{} unresolvable paths", broken.len());
    }

    /// A header whose controls wrap onto rows of their own keeps its height
    /// from frame to frame. Centred, the rows sat at the middle of the last
    /// frame's height and the header doubled each frame, pushing a model's
    /// Permutations card far off the sidebar.
    #[test]
    fn a_wrapped_header_keeps_its_height() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(320.0, 2000.0),
            )),
            ..Default::default()
        };
        let mut heights = Vec::new();
        for _ in 0..8 {
            let mut height = 0.0;
            crate::app::run_ui_test(&ctx, input(), |ui| {
                let top = ui.cursor().top();
                draw_resettable_box(ui, "Permutations", "wrapped", false, |ui, part| {
                    if part == BoxPart::Controls {
                        for _ in 0..3 {
                            ui.add_sized([120.0, 24.0], egui::Button::new("control"));
                        }
                    }
                });
                height = ui.cursor().top() - top;
            });
            heights.push(height);
        }
        let settled = heights[heights.len() - 1];
        assert_eq!(heights[heights.len() - 2], settled, "{heights:?}");
        assert!(settled < 200.0, "{heights:?}");
    }

    /// A struct's planned rows in brief: `name` for a field, and
    /// `[title: rows]` for a section, padding and markers left out.
    fn planned(rows: &[PlannedRow<'_>], entries: &[DefEntry]) -> Vec<String> {
        rows.iter()
            .filter_map(|row| match row {
                PlannedRow::Field(field, _) => shows_as_a_row(field).then(|| field.name().to_owned()),
                PlannedRow::Explanation(_) => None,
                PlannedRow::Section(index, rows) => {
                    let DefEntry::SectionStart { title, tint } = &entries[*index] else {
                        panic!("a section starts at a section entry");
                    };
                    Some(format!("[{title} {tint:?}: {}]", planned(rows, entries).join(", ")))
                }
            })
            .collect()
    }

    #[test]
    fn a_struct_that_only_wraps_a_function_is_one_function_group() {
        let defs = locate_definitions_root();
        let mut tag = TagFile::new(defs.join("halo3_mcc/area_screen_effect.json")).unwrap();
        tag.root_mut().field_path_mut("screen effects").unwrap().as_block_mut().unwrap().add_element();
        let effect = tag.root().field_path("screen effects").unwrap().as_block().unwrap().element(0).unwrap();
        // The falloff struct holds only its Mapping: its function is lifted out.
        let falloff = effect.field_path("distance falloff").unwrap().as_struct().unwrap();
        let (_, data_path) = lone_wrapped_function(falloff, "screen effects[0]/distance falloff").unwrap();
        assert!(
            data_path.starts_with("screen effects[0]/distance falloff/") && data_path.ends_with("/data"),
            "{data_path}"
        );
        // A struct with fields of its own beside a function is not.
        assert!(lone_wrapped_function(effect, "screen effects[0]").is_none());
    }

    #[test]
    fn definition_sections_hold_their_fields_and_a_whole_struct_section_folds_away() {
        let defs = locate_definitions_root();
        // An emitter: its name, then the four green sections Guerilla shows.
        let mut tag = TagFile::new(defs.join("halo3_mcc/effect.json")).unwrap();
        for path in ["events", "events[0]/particle systems", "events[0]/particle systems[0]/emitters"] {
            tag.root_mut().field_path_mut(path).unwrap().as_block_mut().unwrap().add_element();
        }
        let docs = crate::app::help::build_def_docs(&defs, GameId::Halo3, "effect");
        let emitters = tag.root().field_path("events[0]/particle systems[0]/emitters").unwrap();
        let emitter = emitters.as_block().unwrap().element(0).unwrap();
        let entries = docs.entries_for_struct(&emitter);
        let rows = planned(&plan_rows(&emitter, entries, None, None), entries);
        assert_eq!(rows[0], "emitter name", "{rows:#?}");
        let sections: Vec<&str> = rows[1..]
            .iter()
            .filter_map(|row| row.strip_prefix('[')?.split(':').next())
            .collect();
        assert_eq!(
            sections,
            ["EMITTER SETTINGS Green", "EMISSION SETTINGS Green", "PARTICLE MOTION Green", "PARTICLE APPEARANCE Green"],
            "{rows:#?}"
        );
        assert!(
            rows[2].contains("particle starting count") && rows[2].contains("particle lifespan"),
            "{rows:#?}"
        );
        // A custom presentation's fields take no sections.
        let ordinals: Vec<usize> = emitter.fields_all().map(|field| field.ordinal()).collect();
        let selected = plan_rows(&emitter, entries, None, Some(&ordinals));
        assert!(selected.iter().all(|row| matches!(row, PlannedRow::Field(..))));

        // A unit: `$$$ UNIT $$$` holds everything, so it folds away, and the
        // uncoloured sections inside it are blue.
        let tag = TagFile::new(defs.join("halo3_mcc/biped.json")).unwrap();
        let docs = crate::app::help::build_def_docs(&defs, GameId::Halo3, "biped");
        let (unit, _) = inherited_struct_chain(tag.root())
            .into_iter()
            .find(|(st, _)| st.definition().name() == "unit_struct_definition")
            .expect("a biped inherits a unit");
        let entries = docs.entries_for_struct(&unit);
        let parent = inherited_parent_field_name(unit);
        let rows = planned(&plan_rows(&unit, entries, parent, None), entries);
        assert!(rows.iter().all(|row| !row.contains("UNIT")), "{rows:#?}");
        assert!(rows.iter().any(|row| row.starts_with("[pings Blue: ")), "{rows:#?}");
        assert!(rows.iter().any(|row| row.starts_with("[melee damage Blue: ")), "{rows:#?}");
        assert!(rows.iter().any(|row| !row.starts_with('[')), "fields outside sections stay plain: {rows:#?}");
    }
}
