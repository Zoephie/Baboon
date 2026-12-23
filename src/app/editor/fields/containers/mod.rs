//! Struct, block, array, inheritance, and container presentation.

use super::*;

mod names;
pub(in crate::app) use names::*;
mod chrome;
pub(in crate::app) use chrome::*;
mod block;
pub(in crate::app) use block::*;
mod labels;
pub(in crate::app) use labels::*;
mod array;
pub(in crate::app) use array::*;
mod jump;
pub(in crate::app) use jump::*;
mod block_control;
pub(in crate::app) use block_control::*;
mod block_selector;
use block_selector::*;
mod block_index_row;
pub(in crate::app) use block_index_row::*;


/// The block or array a copy reads from: its path, its field name for the
/// clipboard's label, and its element size (`None` for an inline array).
#[derive(Clone, Copy)]
pub(super) struct CopyTarget<'a> {
    pub(super) path: &'a str,
    pub(super) name: &'a str,
    pub(super) element_size: Option<usize>,
}

/// What the header's copy menu asked for: the selected entry, or every one.
#[derive(Clone, Copy)]
pub(super) struct CopyAsked {
    pub(super) entry: bool,
    pub(super) whole: bool,
    pub(super) selected: usize,
    pub(super) count: usize,
}

/// Put the selected entry, or the whole block or array, on the clipboard,
/// taking each element through `snapshot`. The block and array headers'
/// one copy path.
pub(super) fn request_copy(
    edit: &mut FieldEditContext<'_>,
    target: CopyTarget<'_>,
    asked: CopyAsked,
    snapshot: impl Fn(usize) -> Option<blam_tags::TagBlockElement>,
) {
    let indices: Vec<usize> = if asked.entry {
        vec![asked.selected]
    } else if asked.whole {
        (0..asked.count).collect()
    } else {
        return;
    };
    let elements: Vec<_> = indices.into_iter().filter_map(snapshot).collect();
    if !elements.is_empty() {
        edit.out.block_clip_request = Some(BlockClipboard {
            game: edit.game,
            group_tag: edit.group_tag,
            block_path: target.path.to_owned(),
            label: clean_field_name(target.name),
            element_size: target.element_size,
            whole_block: asked.whole,
            elements: elements.into(),
            id: BlockClipboard::next_id(),
        });
    }
}

#[cfg(test)]
mod block_index_lookup_coverage;
#[cfg(test)]
mod tests;

pub(in crate::app) fn draw_struct_fields(
    ui: &mut Ui,
    tag_struct: TagStruct<'_>,
    depth: usize,
    path_prefix: &str,
    edit: &mut FieldEditContext<'_>,
) {
    let scope = FieldScope { depth, path_prefix };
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
    edit: &mut FieldEditContext<'_>,
) {
    let chain = inherited_struct_chain(tag_struct);
    if chain.len() <= 1 {
        draw_struct_fields(ui, tag_struct, 0, "", edit);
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
                    FieldScope { depth: 0, path_prefix },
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
pub(in crate::app) fn draw_selected_fields(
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
    selected: Option<&[usize]>, reveal_task_areas: bool,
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
            if reveal_task_areas
                && let Some(meta) = meta_override.as_mut()
                && shown_despite_markup(tag_struct.name(), name)
            {
                meta.read_only = false;
                meta.advanced = false;
            }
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
    let rows = plan_rows(tag_struct, entries, skip_field, selected, edit.rows.reveal_task_areas);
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
    let reference_value_width = shared_tag_reference_value_width(ui);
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
                if edit.is_active_filter() || edit.rows.nav.is_some() {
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
                    title,
                    ("section", strip_node_indices(path_prefix), index),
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
        .rows.heights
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
    if let Some(heights) = edit.rows.heights.as_deref_mut() {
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
    if let Some(heights) = edit.rows.heights.as_deref_mut() {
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

/// Fields the definitions mark read-only and hidden (`*!`) that Baboon shows
/// and edits anyway, as (struct, field). Reach's task areas: H3, ODST and H4
/// pick an area's zone and area by hand, and Reach stores the same two
/// indices (its `index_target` already lists the zone's areas), but marks
/// them `zone^*!` and `area^*!`: Reach Sapien sets them from its AI
/// Objectives frame, not its property palette. Only the objectives editor's
/// task panel, which stands in for that frame, shows and edits them (it sets
/// [`reveal_task_areas`](crate::app::editor::state::RowsView::reveal_task_areas)).
/// Tag Fields keeps the definitions' rule, as Foundation does: hidden and
/// read-only unless expert mode.
const SHOWN_DESPITE_MARKUP: &[(&str, &str)] = &[("zone_set_block_struct", "zone"), ("zone_set_block_struct", "area")];

fn shown_despite_markup(struct_name: &str, field_name: &str) -> bool {
    SHOWN_DESPITE_MARKUP.contains(&(struct_name, field_name))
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

/// Where a struct's fields are drawn: the nesting depth and the path the fields' own
/// paths extend. The tag's names and whether expert fields show are the context's
/// ([`FieldEditContext::names`], [`FieldEditContext::expert_mode`]), so a scope cannot
/// disagree with the rows it draws.
#[derive(Clone, Copy)]
pub(in crate::app) struct FieldScope<'a> {
    pub(in crate::app) depth: usize,
    pub(in crate::app) path_prefix: &'a str,
}

/// What the row planner learned about a field before drawing it: the definition's display
/// meta, the block a block-index field points into, and the width shared by the struct's
/// tag-reference values.
pub(in crate::app) struct RowHints {
    pub(in crate::app) meta_override: Option<FieldDisplayMeta>,
    pub(in crate::app) block_index: Option<IndexTarget>,
    pub(in crate::app) reference_value_width: f32,
}

/// The ordinary row can read data directly from the tag. Scalar values still
/// use their owned representation, including the legacy inline string ID.
enum RowValue<'a> {
    Data(&'a [u8]),
    Scalar(TagFieldData),
}

fn row_value<'a>(field: TagField<'a>, parent_raw: &[u8]) -> Option<RowValue<'a>> {
    if field.field_type() == TagFieldType::Data {
        return field.as_data().map(RowValue::Data);
    }
    field_value_with_legacy_inline_old_string_id(field, parent_raw).map(RowValue::Scalar)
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
    let FieldScope { depth, path_prefix } = scope;
    let names = edit.names();
    let expert_mode = edit.expert_mode;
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
    // A Halo 2 particle's shader: one group with its grid at the template's row, which
    // takes in the parameters too. Without a grid both show as fields.
    if path_prefix.is_empty()
        && let Some(is_template) = halo2_particle_shader_field(edit, &field)
    {
        let shader = EmbeddedShader::Halo2Particle;
        let key = H2ShaderFields::PARTICLE.template;
        if embedded_shader_model(edit, key, shader).is_some() {
            if is_template {
                draw_embedded_shader_group(ui, key, shader, edit);
            }
            return;
        }
    }
    if is_internal_schema_marker_name(field.name()) {
        return;
    }
    // Field navigation is shared by reference jumps and Find. Consume the
    // one-shot target before dispatching by field type so functions, explanation
    // rows, and container headers scroll just as scalar value rows do.
    let scroll_here = consume_field_jump(ui, edit, field_path, 24.0);
    match field.field_type() {
        TagFieldType::Terminator
        | TagFieldType::Pad
        | TagFieldType::UselessPad
        | TagFieldType::Skip
        | TagFieldType::Unknown => {
            return;
        }
        TagFieldType::Explanation => {
            // Explanation fields are UI-only: they live in the definitions and
            // tag files don't store them, so a tag's own layout never yields one
            // here. They are drawn from the definitions, at their authored
            // positions, by `draw_injected_explanation_row`.
            return;
        }
        _ => {}
    }
    // Reference-jump glow/scroll: pulse and scroll to the field a "References to"
    // jump landed on. The input clock and temp-data are only touched while a nav
    // is actually in flight.
    let glow = edit
        .rows.nav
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
    if let Some(value) = row_value(field, parent_raw) {
        if matches!(&value, RowValue::Scalar(value) if is_hidden_value(value)) {
            return;
        }
        let draw = |ui: &mut Ui| match value {
            RowValue::Data(bytes) => draw_foundation_data_row(ui, field, &meta, bytes, field_path, edit),
            RowValue::Scalar(value) => draw_foundation_value_row(
                ui,
                FieldValue { field, type_name: field.type_name(), value: &value },
                FieldRow { meta: &meta, depth, path: field_path },
                names,
                edit,
                block_index.as_ref(),
                tag_reference_value_width,
            ),
        };
        if glow || scroll_here {
            let fill = if glow {
                glow_fill
            } else {
                egui::Color32::TRANSPARENT
            };
            let framed = egui::Frame::NONE.fill(fill).show(ui, draw);
            // The target was consumed above; now that the row's real height is
            // known, re-centre on the framed row itself.
            if scroll_here {
                ui.scroll_to_rect(framed.response.rect, Some(egui::Align::Center));
            }
        } else {
            draw(ui);
        }
        return;
    }

    if let Some(nested) = field.as_struct() {
        if !expert_mode && is_unused_render_method(nested, edit.game) {
            return;
        }
        // The render method or material an effect system embeds, as the grid a shader
        // or material tag of it would draw, in a group titled for what it is.
        if let Some(shader) = embedded_shader_in(nested, edit.game)
            && embedded_shader_model(edit, field_path, shader).is_some()
        {
            draw_embedded_shader_group(ui, field_path, shader, edit);
            return;
        }
        if !edits_inline(edit) {
            // Halo 2 HUD functions keep their row under the section's own heading.
            if let Some((function_view, data_path)) = inline_mapping_function_from_struct(nested, field_path) {
                draw_foundation_inline_function_row(
                    ui,
                    &inline_function_label(field.name(), path_prefix),
                    meta.read_only,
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
            draw_field_struct_group(ui, &field, field_path, path_prefix, edit, FUNCTION_ICON, |ui, edit| {
                if !draw_struct_function_box(ui, &function, &data_path, depth + 1, edit) {
                    // Bytes that are not a function show as the fields they are.
                    draw_struct_fields_inline(ui, nested, FieldScope { depth: depth + 1, path_prefix: field_path }, edit);
                }
            });
            return;
        }
        if let Some(property) = variable_function_property(nested, field_path) {
            draw_field_struct_group(ui, &field, field_path, path_prefix, edit, FUNCTION_ICON, |ui, edit| {
                draw_variable_function_property(ui, property, FieldScope { depth: depth + 1, path_prefix: field_path }, edit);
            });
            return;
        }
        // "your momma" and "more damn nodes" are Bungie's joke names for structs that
        // only group a few fields (a unit's boarding melee and gun node, a projectile's
        // super detonation): their fields show with no header of their own.
        if is_placeholder_struct_name(&meta.label) {
            draw_struct_fields_inline(ui, nested, FieldScope { path_prefix: field_path, ..scope }, edit);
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
        draw_field_struct_group(ui, &field, field_path, path_prefix, edit, None, |ui, edit| {
            draw_struct_fields_inline(ui, nested, FieldScope { depth: depth + 1, path_prefix: field_path }, edit);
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
        draw_foundation_text_row(ui, field.name(), "unavailable", field.type_name());
    }
}

/// Whether a struct field's label is one of Bungie's joke names ("your momma", "more
/// damn nodes"), which name no section a user would look for.
fn is_placeholder_struct_name(label: &str) -> bool {
    let label = label.trim();
    ["your momma", "more damn nodes"].iter().any(|name| label.eq_ignore_ascii_case(name))
}

/// An embedded shader's group: a red bar titled Shader or Material with the shader
/// icon, then the grid the shader at `path` builds.
fn draw_embedded_shader_group(
    ui: &mut Ui,
    path: &str,
    shader: EmbeddedShader,
    edit: &mut FieldEditContext<'_>,
) {
    let title = if matches!(shader, EmbeddedShader::Material) { "Material" } else { "Shader" };
    let default_open = edit.default_open(true);
    let open_override = edit.resolve_open(path, default_open);
    draw_foundation_group_with_bar_and_icon(
        ui,
        title,
        ("field_struct", strip_node_indices(path)),
        default_open,
        open_override,
        foundation_section_bar_red(),
        Some(HeaderIcon::Tag(SHADER_ICON)),
        |ui| {
            draw_embedded_shader(ui, path, shader, edit);
        },
    );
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

/// A struct field's own group: titled with the field, and open by default. A struct is a
/// single fixed sub-structure (not a paginated collection like a block or array), so it
/// shows expanded, as in Foundation and Guerilla. The user can still collapse it, and that
/// choice persists: its open state is keyed without element indices (see
/// `strip_node_indices`). `icon` goes before the title: [`FUNCTION_ICON`] on a group
/// that holds a function.
fn draw_field_struct_group<'e>(
    ui: &mut Ui,
    field: &TagField<'_>,
    field_path: &str,
    path_prefix: &str,
    edit: &mut FieldEditContext<'e>,
    icon: Option<HeaderIcon>,
    body: impl FnOnce(&mut Ui, &mut FieldEditContext<'e>),
) {
    let default_open = edit.default_open(true);
    let open_override = edit.resolve_open(field_path, default_open);
    draw_foundation_group_with_bar_and_icon(
        ui,
        &visible_container_title(field.name(), path_prefix),
        ("field_struct", strip_node_indices(field_path)),
        default_open,
        open_override,
        foundation_section_bar(),
        icon,
        |ui| body(ui, edit),
    );
}

/// The icon on the header of a group holding a function: a property box, or a
/// function in a struct of its own.
const FUNCTION_ICON: Option<HeaderIcon> = Some(HeaderIcon::Button(ButtonIcon::Function));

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
/// `mapping_function`'s byte-block (or, at its older version, the struct's own fields), or
/// the first data field the definition says holds a
/// function. Nothing is parsed.
pub(super) fn struct_function<'t>(
    tag_struct: TagStruct<'t>,
    struct_path: &str,
) -> Option<(StructFunction<'t>, String)> {
    if let Some(bytes) = halo2_function_bytes_from_struct(tag_struct) {
        return Some((StructFunction::Halo2(bytes), append_field_path(struct_path, "data")));
    }
    // The older Halo 2 layout keeps the same bytes as fields of the struct itself, so the
    // struct is the write path.
    if let Some(bytes) = blam_tags::tag_function::editing_halo2::halo2_legacy_function_bytes(tag_struct) {
        return Some((StructFunction::Halo2(bytes), struct_path.to_owned()));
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
