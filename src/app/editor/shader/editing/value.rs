//! The shader value cell: thumbnails, the simplified value and the editable value with its colour preview.

use super::*;
use crate::app::ui_kit::wheel::{combo_box_with_scroll, combo_scroll_next_i64};

/// Decode a referenced bitmap into a small thumbnail texture, cached in egui
/// memory keyed by ref path (Phase 4.2). `Some(None)` is cached for refs that
/// fail to load/decode so the decode isn't retried every frame.
/// A shader row's bitmap thumbnail: being decoded on a worker, or the texture
/// it became (`None` if it would not decode). Shared, so the worker's result
/// lands in the slot the frame holds.
#[derive(Clone)]
pub(super) enum ShaderThumb {
    Decoding(std::sync::Arc<std::sync::Mutex<Option<Option<egui::ColorImage>>>>),
    Ready(Option<egui::TextureHandle>),
}

/// The thumbnail for `open_ref`, or `None` while it decodes. The decode (a tag
/// read, a bitmap decode and a downscale per bitmap row) runs on a worker: in
/// the draw it stalled the first frame of every shader shown, several rows
/// each in Simplified, where at-default rows show their defaults.
pub(super) fn shader_bitmap_thumbnail(
    ui: &Ui,
    edit: &FieldEditContext<'_>,
    group_tag: u32,
    open_ref: &str,
) -> Option<egui::TextureHandle> {
    // Keyed by the source too: the decode resolves `open_ref` against this
    // kit's tags root, and a relative tag path means different bitmaps in
    // different games. Without the root, whichever workspace decoded first won
    // and the other showed its thumbnail.
    let cache_id = egui::Id::unique(("shader_bitmap_thumb", edit.tags_root, group_tag, open_ref));
    match ui.data(|d| d.get_temp::<ShaderThumb>(cache_id)) {
        Some(ShaderThumb::Ready(texture)) => return texture,
        Some(ShaderThumb::Decoding(slot)) => {
            let done = slot.lock().ok().and_then(|mut slot| slot.take());
            let image = done?;
            let texture = image.map(|image| {
                ui.ctx().load_texture(format!("shader_thumb:{group_tag}:{open_ref}"), image, egui::TextureOptions::LINEAR)
            });
            ui.data_mut(|d| d.insert_temp(cache_id, ShaderThumb::Ready(texture.clone())));
            return texture;
        }
        None => {}
    }
    let Some(job) = shader_bitmap_job(edit, group_tag, open_ref) else {
        ui.data_mut(|d| d.insert_temp(cache_id, ShaderThumb::Ready(None)));
        return None;
    };
    let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let (written, ctx) = (slot.clone(), ui.ctx().clone());
    crate::app::shell::worker::spawn_background("Decoding a shader bitmap thumbnail", move || {
        let image = job.decode();
        if let Ok(mut written) = written.lock() {
            *written = Some(image);
        }
        ctx.request_repaint();
    });
    ui.data_mut(|d| d.insert_temp(cache_id, ShaderThumb::Decoding(slot)));
    None
}

/// What a worker needs to decode a shader row's bitmap thumbnail.
pub(super) struct ShaderBitmapJob {
    path: std::path::PathBuf,
    game: Option<crate::core::game::GameId>,
    definitions_root: Option<std::path::PathBuf>,
    group_tag: u32,
}

pub(super) fn shader_bitmap_job(edit: &FieldEditContext<'_>, group_tag: u32, open_ref: &str) -> Option<ShaderBitmapJob> {
    let root = edit.tags_root?;
    let ext = blam_tags::paths::group_tag_to_extension(group_tag)?;
    Some(ShaderBitmapJob {
        path: blam_tags::paths::resolve_tag_path(root, open_ref, ext),
        game: edit.game,
        definitions_root: edit.definitions_root.map(std::path::Path::to_path_buf),
        group_tag,
    })
}

impl ShaderBitmapJob {
    fn decode(&self) -> Option<egui::ColorImage> {
        // Use the source-aware loader so classic (Halo CE / Halo 2) bitmaps decode
        // too — they need a JSON layout, not the plain `TagFile::read`.
        let tag = crate::core::source::read_tag_at_path(
            &self.path,
            self.game,
            self.definitions_root.as_deref(),
            self.group_tag,
        )
        .ok()?;
        let data = build_bitmap_preview(&tag, 0, 0).ok()?;
        // Cap at 256px: drawn small inline (GPU downscales) and at native size in the
        // hover preview popup, matching Foundation's 256px help-popup image.
        let (rgba, w, h) = crate::app::editor::downscale_rgba(&data.rgba, data.width, data.height, 256);
        if w == 0 || h == 0 {
            return None;
        }
        Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba))
    }
}

/// How opaque a Simplified grid draws a control showing a default.
pub(in crate::app::editor::shader) const SHADER_DEFAULT_OPACITY: f32 = 0.5;

/// Room beside a Simplified value for the template's T.
pub(in crate::app::editor::shader) const SHADER_VALUE_MARK_WIDTH: f32 = 20.0;

impl ShaderRowEditKind {
    /// Whether this kind edits a value the shader doesn't have yet, creating it:
    /// the rows Classic shows Override Default on, and Simplified dims.
    pub(in crate::app::editor::shader) fn creates_value(&self) -> bool {
        matches!(
            self,
            ShaderRowEditKind::BitmapRef { create: Some(_), .. } | ShaderRowEditKind::Bool { create: Some(_) }
        ) || self.creates_element()
    }

    /// Whether an edit of this kind adds the parameter or function element its
    /// value lives in, so the row has no element of its own to reset.
    pub(in crate::app::editor::shader) fn creates_element(&self) -> bool {
        matches!(
            self,
            ShaderRowEditKind::CreateScalarParam { .. }
                | ShaderRowEditKind::CreateFunctionColor { .. }
                | ShaderRowEditKind::CreateFunctionScalar { .. }
                | ShaderRowEditKind::H2CreateFunctionScalar { .. }
                | ShaderRowEditKind::H2CreateFunctionColor { .. }
                | ShaderRowEditKind::H2CreateTemplateValue { .. }
                | ShaderRowEditKind::H2CreateTemplateColor { .. }
                | ShaderRowEditKind::CreateFromAction(_)
        )
    }

    /// Whether a row's control is a text box, which shows a default as hint
    /// text, rather than a control drawn dimmed.
    pub(in crate::app::editor::shader) fn is_text(&self) -> bool {
        matches!(
            self,
            ShaderRowEditKind::Scalar
                | ShaderRowEditKind::Int
                | ShaderRowEditKind::StringId
                | ShaderRowEditKind::FunctionScalar { .. }
                | ShaderRowEditKind::CreateFunctionScalar { .. }
                | ShaderRowEditKind::H2FunctionScalar { .. }
                | ShaderRowEditKind::H2CreateFunctionScalar { .. }
                | ShaderRowEditKind::CreateScalarParam { .. }
                | ShaderRowEditKind::H2CreateTemplateValue { .. }
                | ShaderRowEditKind::BitmapRef { .. }
                | ShaderRowEditKind::ShaderTemplateRef
                | ShaderRowEditKind::StructuralRef { .. }
        )
    }

    /// Whether this kind writes a value where it stands: a number, a flag, a
    /// colour, an option. The rest add or remove elements, or rewrite a
    /// reference, a string_id or a function's bytes, which a tag whose structure
    /// is locked ([`FieldEditContext::structure_locked`], Halo 5's) can't take.
    pub(in crate::app::editor::shader) fn edits_in_place(&self) -> bool {
        matches!(
            self,
            ShaderRowEditKind::Scalar
                | ShaderRowEditKind::Int
                | ShaderRowEditKind::Bool { create: None }
                | ShaderRowEditKind::ColorField { .. }
                | ShaderRowEditKind::Enum(_)
                | ShaderRowEditKind::Flags(_)
        )
    }

    /// Whether an edit of this kind adds a function element, so a row
    /// without a function of its own can still take a pasted one.
    pub(in crate::app::editor::shader) fn creates_function(&self) -> bool {
        matches!(
            self,
            ShaderRowEditKind::CreateFunctionScalar { .. }
                | ShaderRowEditKind::CreateFunctionColor { .. }
                | ShaderRowEditKind::H2CreateFunctionScalar { .. }
                | ShaderRowEditKind::H2CreateFunctionColor { .. }
        )
    }
}

/// What hovering a value of a row's own says: its default, and whether the
/// template sets it.
pub(super) fn shader_default_hover(row: &ShaderGridRow) -> Option<String> {
    let default = row.default_cell.as_ref()?;
    let text = default.text.strip_prefix("value: ").unwrap_or(&default.text);
    if text.is_empty() || default.text == "Unused" {
        return None;
    }
    Some(if row.template.as_ref().is_some_and(|mark| mark.supplies) {
        format!("Default (from template): {text}")
    } else {
        format!("Default: {text}")
    })
}

/// The state of a Simplified grid's value cell: whether the row is at its
/// default, whether it has a reset an emptied box can ask for, whether the
/// tag is editable, and whether a colour shows as the preview swatch.
#[derive(Clone, Copy)]
pub(super) struct SimplifiedValueState {
    pub(super) at_default: bool,
    pub(super) resets: bool,
    pub(super) editable: bool,
    pub(super) color_preview: bool,
}

/// A Simplified grid's value cell: the row's own control, ready to change.
/// At its default a text box is empty with the default as hint text, and any
/// other control shows the default dimmed; changing it gives the row a value
/// of its own. Returns whether an emptied box asked for the row's reset.
pub(super) fn draw_simplified_value(
    ui: &mut Ui,
    rect: egui::Rect,
    row: &ShaderGridRow,
    row_edit: &ShaderRowEdit,
    state: SimplifiedValueState,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
) -> bool {
    let SimplifiedValueState { at_default, resets, editable, color_preview } = state;
    let text = row_edit.kind.is_text();
    let mut cell_ui = ui.new_child(egui::UiBuilder::new()
        .id_salt(("shader_value_cell", &row.label)).max_rect(ui.max_rect()));
    if at_default && !(text && editable) {
        cell_ui.multiply_opacity(SHADER_DEFAULT_OPACITY);
    }
    if !editable {
        draw_shader_grid_cell_with_icon(
            &mut cell_ui,
            rect,
            Some(&row.value_cell),
            &format!("value:{}", row.label),
            color_popup,
            shader_reference_group(row),
            edit.game,
        );
        return false;
    }
    // A value only the template sets, and nothing to edit it with: a click
    // gives the shader its own, starting from the template's.
    if at_default && matches!(row_edit.kind, ShaderRowEditKind::CreateFromAction(_)) {
        draw_shader_grid_cell(
            &mut cell_ui,
            rect,
            Some(&shader_value_cell(row_edit.current.clone())),
            &format!("value:{}", row.label),
            color_popup,
        );
        if ui
            .interact(rect, edit.widget_id(("shader_simplified_create", &row.label)), Sense::click())
            .on_hover_text("Click to give this shader its own value, starting from the template's")
            .clicked()
        {
            push_shader_override_create(edit, row_edit);
        }
        return false;
    }
    let hinted = at_default && text;
    let mut shown = if hinted {
        ShaderRowEdit { current: String::new(), ..row_edit.clone() }
    } else {
        row_edit.clone()
    };
    // A row with nothing to edit yet has no field path (it creates one), and
    // its box is keyed by the path: Classic only drew it after Override
    // Default. Here each needs one of its own, which its commit doesn't read.
    if shown.path.is_empty() {
        shown.path = format!("new:{}", row.label);
    }
    ui.data_mut(|data| {
        data.insert_temp(
            shader_value_hint_id(),
            ShaderValueHint { text: hinted.then(|| row_edit.current.clone()), resets, cleared: false },
        )
    });
    draw_shader_editable_value_with_color_preview(
        &mut cell_ui, rect, &row.label, &shown, edit, color_popup, color_preview,
    );
    let hint = ui.data_mut(|data| data.remove_temp::<ShaderValueHint>(shader_value_hint_id()));
    hint.is_some_and(|hint| hint.cleared)
}

/// A Simplified grid's value cell, while it draws: what its boxes show when
/// empty, and whether emptying one asked for the row's reset.
#[derive(Clone, Default)]
pub(super) struct ShaderValueHint {
    /// The default, shown as hint text in a box at its default; `None` when
    /// the row holds a value of its own.
    pub(super) text: Option<String>,
    /// The row has a default to go back to (a reset or a function reset).
    resets: bool,
    /// A box holding the row's own value was emptied and left: the row goes
    /// back to its default.
    cleared: bool,
}

pub(super) fn shader_value_hint_id() -> egui::Id {
    egui::Id::unique("shader_value_hint")
}

pub(super) fn shader_value_hint(ui: &Ui) -> Option<ShaderValueHint> {
    ui.data(|data| data.get_temp::<ShaderValueHint>(shader_value_hint_id()))
}

/// The hint text of a value box: the row's default in a Simplified grid's
/// box at its default, otherwise none.
pub(super) fn shader_value_hint_text(ui: &Ui) -> RichText {
    let text = shader_value_hint(ui).and_then(|hint| hint.text).unwrap_or_default();
    placeholder_text(text)
}

/// [`EditDraft::should_commit`] for a shader value box. In a Simplified
/// grid an emptied box at its default commits nothing (it shows its default
/// again), and one holding the row's own value resets the row to its default --
/// when there is a default to go back to. A row the shader always has (its
/// definition, its template, Halo 2's standard parameters) has none, so its
/// emptied box commits as Classic's does: an empty reference is none.
pub(super) fn shader_should_commit(ui: &Ui, draft: &mut EditDraft, response: &egui::Response) -> bool {
    let hint = shader_value_hint(ui);
    let emptied = hint
        .as_ref()
        .is_some_and(|hint| hint.text.is_some() || hint.resets)
        && draft.text.trim().is_empty();
    if !draft.should_commit(ui, response) {
        return false;
    }
    if !emptied {
        return true;
    }
    draft.restore_baseline();
    if let Some(hint) = hint
        && hint.text.is_none()
    {
        ui.data_mut(|data| data.insert_temp(shader_value_hint_id(), ShaderValueHint { cleared: true, ..hint }));
    }
    false
}

/// Render an editable widget inside a shader grid value cell and push a
/// `PendingFieldEdit` on commit. The leaf field type drives parsing in
/// `apply_field_edit`, so scalars/ints/refs all just emit the text.
pub(in crate::app) fn draw_shader_editable_value(
    ui: &mut Ui,
    rect: egui::Rect,
    label: &str,
    row_edit: &ShaderRowEdit,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
) {
    draw_shader_editable_value_with_color_preview(
        ui, rect, label, row_edit, edit, color_popup, false,
    );
}

/// One value cell being drawn: where, for which row, and the draft buffer
/// its text edits keep.
struct ShaderValueCell<'a> {
    rect: egui::Rect,
    label: &'a str,
    row_edit: &'a ShaderRowEdit,
    buffer_key: &'a str,
    /// Paint a colour as the preview swatch rather than the labelled cell.
    color_preview: bool,
}

pub(super) fn draw_shader_editable_value_with_color_preview(
    ui: &mut Ui,
    rect: egui::Rect,
    label: &str,
    row_edit: &ShaderRowEdit,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    color_preview: bool,
) {
    let buffer_key = format!("{}|{}", edit.tag_key, row_edit.path);
    let cell = ShaderValueCell { rect, label, row_edit, buffer_key: &buffer_key, color_preview };
    match &row_edit.kind {
        // Nothing to edit in place: Override Default creates the backing.
        ShaderRowEditKind::CreateFromAction(_) => {
            draw_shader_grid_cell(ui, rect, Some(&shader_value_cell(row_edit.current.clone())), &buffer_key, color_popup);
        }
        ShaderRowEditKind::Enum(options) => draw_shader_enum_value(ui, &cell, edit, options),
        ShaderRowEditKind::Flags(options) => draw_shader_flags_value(ui, &cell, edit, options),
        // Constant animated-parameter scalar input.
        // The f() button to open the graph editor is rendered in draw_shader_grid_row
        // via constant_function_view, not here.
        ShaderRowEditKind::FunctionScalar { .. } => draw_shader_function_scalar_value(ui, &cell, edit),
        // Tag references: text box + Open + "..." browse, and a drop target.
        ShaderRowEditKind::BitmapRef { group_tag, create } => {
            draw_shader_bitmap_ref_value(ui, &cell, edit, *group_tag, create.as_ref());
        }
        ShaderRowEditKind::ShaderTemplateRef => draw_shader_template_ref_value(ui, &cell, edit),
        // A shader's structural references: `definition` and `shader template`,
        // committed straight through the generic field-edit path. Nothing is
        // reconciled afterwards, which matches Foundation — it carries no
        // shader-aware code to reconcile with, and its expert mode is a
        // blanket field-panel switch.
        ShaderRowEditKind::StructuralRef {
            group_tag,
            extension,
        } => draw_shader_structural_ref_value(ui, &cell, edit, *group_tag, extension),
        ShaderRowEditKind::Bool { create } => draw_shader_bool_value(ui, &cell, edit, create.as_ref()),
        // Constant color animated parameter: clickable swatch and color popup.
        ShaderRowEditKind::FunctionColor { .. } => draw_shader_function_color_value(ui, &cell, edit, color_popup),
        ShaderRowEditKind::ColorField { argb } => draw_shader_color_field_value(ui, &cell, edit, color_popup, *argb),
        ShaderRowEditKind::CreateFunctionColor { target } => {
            draw_shader_create_function_color_value(ui, &cell, edit, color_popup, target);
        }
        ShaderRowEditKind::CreateFunctionScalar { target } => {
            draw_shader_create_function_scalar_value(ui, &cell, edit, target);
        }
        ShaderRowEditKind::H2FunctionColor {
            block_path,
            legacy_data,
        } => draw_h2_function_color_value(ui, &cell, edit, color_popup, block_path, legacy_data.as_deref()),
        ShaderRowEditKind::H2CreateFunctionColor { create_op } => {
            draw_h2_create_function_color_value(ui, &cell, edit, color_popup, create_op);
        }
        ShaderRowEditKind::H2FunctionScalar {
            block_path,
            legacy_data,
        } => draw_h2_function_scalar_value(ui, &cell, edit, block_path, legacy_data.as_deref()),
        ShaderRowEditKind::H2CreateFunctionScalar { create_op } => {
            draw_h2_create_function_scalar_value(ui, &cell, edit, create_op);
        }
        // No instance yet: text box for default value; on commit create the parameter entry.
        ShaderRowEditKind::CreateScalarParam {
            parameters_block_path,
            parameter_name,
            parameter_type_index,
            field,
            seed,
        } => draw_shader_create_scalar_param_value(
            ui,
            &cell,
            edit,
            CreateScalarParamTarget {
                parameters_block_path,
                parameter_name,
                parameter_type_index: *parameter_type_index,
                field,
                seed,
            },
        ),
        ShaderRowEditKind::H2CreateTemplateValue {
            parameters_block_path,
            parameter_name,
            parameter_type_index,
            field,
        } => draw_h2_create_template_value(
            ui,
            &cell,
            edit,
            H2TemplateParameter { parameters_block_path, parameter_name, parameter_type_index: *parameter_type_index, field },
        ),
        ShaderRowEditKind::H2CreateTemplateColor {
            parameters_block_path,
            parameter_name,
            parameter_type_index,
            field,
        } => draw_h2_create_template_color_value(
            ui,
            &cell,
            edit,
            color_popup,
            H2TemplateParameter { parameters_block_path, parameter_name, parameter_type_index: *parameter_type_index, field },
        ),
        // Scalar / Int / StringId → plain single-line text box.
        ShaderRowEditKind::Scalar | ShaderRowEditKind::Int | ShaderRowEditKind::StringId => {
            draw_shader_text_value(ui, &cell, edit);
        }
    }
}

/// The plain single-line value text box the scalar cells share.
fn shader_value_text_edit(ui: &mut Ui, id: egui::Id, text: &mut String, width: f32) -> egui::Response {
    ui.add(
        crate::app::ui_kit::singleline_text_edit(text)
            .id(id)
            .hint_text(shader_value_hint_text(ui))
            .desired_width(width)
            .text_color(material_text())
            .font(egui::TextStyle::Body)
            .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
            .vertical_align(egui::Align::Center),
    )
}

/// The colour a cell shows: its text, and the colour used when that doesn't
/// parse; and how it shows it: as the preview swatch, and with its label.
#[derive(Clone, Copy)]
struct ColorCell<'a> {
    current: &'a str,
    fallback: [f32; 4],
    color_preview: bool,
    swatch_label: bool,
}

/// A colour cell: the swatch (or preview) for `current`, read as RGBA with
/// `fallback` when it doesn't parse, clickable under `id`. The colour when
/// it was clicked, for the caller's picker.
fn shader_color_cell_clicked(
    ui: &mut Ui,
    rect: egui::Rect,
    cell: ColorCell<'_>,
    id: egui::Id,
    hover: &str,
) -> Option<[f32; 4]> {
    let ColorCell { current, fallback, color_preview, swatch_label } = cell;
    let [r, g, b, a] = crate::core::color::parse_rgba_text(current).unwrap_or(fallback);
    let color32 = Color32::from_rgba_unmultiplied(
        float_channel_to_u8(r),
        float_channel_to_u8(g),
        float_channel_to_u8(b),
        float_channel_to_u8(a),
    );
    draw_shader_color_value(ui, rect, color32, color_preview, swatch_label);
    ui.interact(rect, id, Sense::click())
        .on_hover_text(hover)
        .clicked()
        .then_some([r, g, b, a])
}

fn draw_shader_enum_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    options: &[String],
) {
    let (rect, row_edit, buffer_key) = (cell.rect, cell.row_edit, cell.buffer_key);
    let current = row_edit.current.trim().parse::<i64>().ok();
    let current_idx = current.and_then(|value| usize::try_from(value).ok()).unwrap_or(usize::MAX);
    let selected_text = options
        .get(current_idx)
        .cloned()
        .unwrap_or_else(|| row_edit.current.clone());
    let mut chosen = None;
    shader_cell_scope(ui, rect, |ui| {
        let (_, wheel_delta) = combo_box_with_scroll(
            ui,
            crate::app::ui_kit::ValueComboBox::from_id_salt((
                edit.view_scope,
                edit.tag_key,
                buffer_key,
                "shader_enum",
            ))
            .selected_text(selected_text)
            .width(rect.width()),
            |ui| {
                for (i, opt) in options.iter().enumerate() {
                    if ui.selectable_label(i == current_idx, opt).clicked() {
                        chosen = Some(i);
                    }
                }
            },
        );
        // From a value naming no option the wheel lands on the
        // nearest end of the list.
        if let Some(delta) = wheel_delta
            && let Some(next) =
                combo_scroll_next_i64(current.unwrap_or(-1), 0, options.len() as i64 - 1, delta)
            && let Ok(next) = usize::try_from(next)
        {
            chosen = Some(next);
        }
    });
    if let Some(i) = chosen {
        edit.pending.push(PendingFieldEdit {
            path: row_edit.path.clone(),
            input: i.to_string(),
        });
    }
}

fn draw_shader_flags_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    options: &[String],
) {
    let (rect, row_edit) = (cell.rect, cell.row_edit);
    let current_mask = row_edit.current.trim().parse::<u64>().unwrap_or(0);
    paint_flag_panel(ui, rect);
    let mut next_mask = current_mask;
    for (bit, option) in options.iter().enumerate() {
        let bit_mask = 1u64.checked_shl(bit as u32).unwrap_or(0);
        let id = ui.make_persistent_id((edit.view_scope, edit.tag_key, &row_edit.path, "shader_flag", bit));
        if draw_flag_option(ui, rect, bit, id, FlagOption { label: option, help: None, checked: current_mask & bit_mask != 0, enabled: edit.editable }).clicked()
        {
            next_mask ^= bit_mask;
            edit.pending.push(PendingFieldEdit { path: row_edit.path.clone(), input: next_mask.to_string() });
        }
    }
}

fn draw_shader_function_scalar_value(ui: &mut Ui, cell: &ShaderValueCell<'_>, edit: &mut FieldEditContext<'_>) {
    let (row_edit, buffer_key) = (cell.row_edit, cell.buffer_key);
    let current = row_edit.current.clone();
    let text_rect = cell.rect;
    let id = edit.widget_id(("shader_fn_scalar", buffer_key));
    let draft = edit.buffers.draft_mut(buffer_key, &current);
    let mut commit = None;
    shader_cell_scope(ui, text_rect, |ui| {
        ui.visuals_mut().extreme_bg_color = foundation_input();
        let resp = shader_value_text_edit(ui, id, &mut draft.text, text_rect.width());
        select_all_on_double_click(ui, &resp, &draft.text);
        draft.note_response(&resp);
        if shader_should_commit(ui, draft, &resp) {
            commit = Some(function_scalar_ops(&row_edit.path, &draft.text));
        }
        draft.keep_commit(|| {
            let path = row_edit.path.clone();
            shader_draft_commit(edit.tag_key, buffer_key, move |text| {
                function_scalar_ops(&path, text)
            })
        });
    });
    if let Some(commit) = commit {
        push_shader_commit(edit, commit);
    }
}

fn draw_shader_bitmap_ref_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    group_tag: u32,
    create: Option<&ShaderParamCreateTarget>,
) {
    let row_edit = cell.row_edit;
    let reference = ShaderReferenceCell {
        id: "shader_bitmap",
        group_tag,
        extension: "bitmap",
        browse_extensions: &["bitmap"],
        thumbnail: true,
        // The cell's canonical form carries the `.bitmap` suffix (see
        // the row builders); the payload's rel_path does not, and the
        // edit applier refuses an extension-less tag reference.
        drop_value: |payload| format!("{}.bitmap", payload.rel_path),
        normalize: normalize_bitmap_browse_path,
    };
    let commit_ops = |_: &FieldEditContext<'_>| -> ReferenceCommitOps {
        let (path, create) = (row_edit.path.clone(), create.cloned());
        Box::new(move |text| {
            Ok(shader_value_edit_ops(
                &path,
                create.as_ref(),
                text.trim().to_owned(),
            ))
        })
    };
    if let Some(input) = draw_shader_reference_cell(
        ui,
        edit,
        cell.rect,
        cell.buffer_key,
        row_edit,
        &reference,
        &commit_ops,
    ) {
        push_shader_value_edit(edit, row_edit, create, input);
    }
}

fn draw_shader_template_ref_value(ui: &mut Ui, cell: &ShaderValueCell<'_>, edit: &mut FieldEditContext<'_>) {
    let row_edit = cell.row_edit;
    let reference = ShaderReferenceCell {
        id: "shader_template",
        group_tag: u32::from_be_bytes(*b"stem"),
        extension: "shader_template",
        browse_extensions: &["shader_template", "stem"],
        thumbnail: false,
        drop_value: |payload| payload.rel_path.clone(),
        normalize: normalize_shader_template_browse_path,
    };
    let commit_ops = |_edit: &FieldEditContext<'_>| -> ReferenceCommitOps {
        let path = row_edit.path.clone();
        Box::new(move |text| Ok(h2_template_reference_ops(&path, text)))
    };
    if let Some(input) = draw_shader_reference_cell(
        ui,
        edit,
        cell.rect,
        cell.buffer_key,
        row_edit,
        &reference,
        &commit_ops,
    ) {
        push_h2_template_reference_edit(edit, row_edit, &input);
    }
}

fn draw_shader_structural_ref_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    group_tag: u32,
    extension: &'static str,
) {
    let row_edit = cell.row_edit;
    let reference = ShaderReferenceCell {
        id: "structural_ref",
        group_tag,
        extension,
        browse_extensions: &[extension],
        thumbnail: false,
        // `input` is the `GROUP:path` form, which the edit applier
        // parses for any group; the bare rel_path would be refused as
        // an extension-less tag reference.
        drop_value: |payload| payload.input.clone(),
        normalize: normalize_bitmap_browse_path,
    };
    let commit_ops = |_: &FieldEditContext<'_>| -> ReferenceCommitOps {
        let path = row_edit.path.clone();
        Box::new(move |text| Ok(field_edit_ops(&path, text)))
    };
    if let Some(input) = draw_shader_reference_cell(
        ui,
        edit,
        cell.rect,
        cell.buffer_key,
        row_edit,
        &reference,
        &commit_ops,
    ) {
        edit.push_ops(field_edit_ops(&row_edit.path, &input));
    }
}

fn draw_shader_bool_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    create: Option<&ShaderParamCreateTarget>,
) {
    let row_edit = cell.row_edit;
    let current_raw = row_edit.current.trim().parse::<i32>().unwrap_or(0);
    let mut checked = current_raw != 0;
    let response = shader_cell_scope(ui, cell.rect, |ui| {
        ui.add_enabled(edit.editable, ThemedCheckbox::new(&mut checked, ""))
    })
    .inner;
    if response.changed() {
        push_shader_value_edit(
            edit,
            row_edit,
            create,
            if checked { "1" } else { "0" }.to_owned(),
        );
    }
}

fn draw_shader_function_color_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
) {
    let (label, row_edit) = (cell.label, cell.row_edit);
    let swatch_rect = cell.rect;
    if let Some([r, g, b, a]) = shader_color_cell_clicked(
        ui,
        swatch_rect,
        ColorCell { current: &row_edit.current, fallback: [1.0; 4], color_preview: cell.color_preview, swatch_label: true },
        edit.widget_id(("shader_color_edit", label)),
        "Click to edit color",
    ) {
        // A colour function's alpha is read by neither engine: a
        // render method takes alpha from its rmop default or an
        // `Alpha` function, a material from the parameter's `color`
        // field. So the picker leaves alpha out.
        *color_popup = Some(
            MaterialColorPopup::new(label, r, g, b, a)
                .with_write(edit.tag_key, row_edit.path.clone())
                .with_alpha_available(false),
        );
    }
}

fn draw_shader_color_field_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    argb: bool,
) {
    let (label, row_edit) = (cell.label, cell.row_edit);
    if let Some([r, g, b, a]) = shader_color_cell_clicked(
        ui,
        cell.rect,
        ColorCell { current: &row_edit.current, fallback: [1.0; 4], color_preview: cell.color_preview, swatch_label: true },
        edit.widget_id(("shader_color_field", label)),
        "Click to edit color",
    ) {
        *color_popup = Some(MaterialColorPopup::new(label, r, g, b, a).with_color_field(
            edit.tag_key,
            row_edit.path.clone(),
            argb,
        ));
    }
}

fn draw_shader_create_function_color_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    target: &ShaderFunctionCreateTarget,
) {
    let label = cell.label;
    if let Some([r, g, b, a]) = shader_color_cell_clicked(
        ui,
        cell.rect,
        ColorCell { current: &cell.row_edit.current, fallback: [1.0; 4], color_preview: cell.color_preview, swatch_label: true },
        edit.widget_id(("shader_color_create", label)),
        "Click to edit color",
    ) {
        *color_popup = Some(shader_color_create_popup(
            edit.tag_key,
            label,
            r,
            g,
            b,
            a,
            target,
        ));
    }
}

fn draw_shader_create_function_scalar_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    target: &ShaderFunctionCreateTarget,
) {
    let (rect, label, row_edit) = (cell.rect, cell.label, cell.row_edit);
    let current = row_edit.current.clone();
    let create_buf_key = format!("{}|create_fn_scalar:{label}", edit.tag_key);
    let id = edit.widget_id(("shader_create_fn_scalar", label));
    let draft = edit.buffers.draft_mut(&create_buf_key, &current);
    let mut commit = None;
    shader_cell_scope(ui, rect, |ui| {
        ui.visuals_mut().extreme_bg_color = foundation_input();
        let resp = shader_value_text_edit(ui, id, &mut draft.text, rect.width());
        select_all_on_double_click(ui, &resp, &draft.text);
        draft.note_response(&resp);
        if shader_should_commit(ui, draft, &resp) {
            commit = Some(create_function_scalar_ops(target, &draft.text));
        }
        draft.keep_commit(|| {
            let target = target.clone();
            shader_draft_commit(edit.tag_key, &create_buf_key, move |text| {
                create_function_scalar_ops(&target, text)
            })
        });
    });
    if let Some(commit) = commit {
        push_shader_commit(edit, commit);
    }
}

fn draw_h2_function_color_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    block_path: &str,
    legacy_data: Option<&[u8]>,
) {
    let label = cell.label;
    if let Some([r, g, b, a]) = shader_color_cell_clicked(
        ui,
        cell.rect,
        ColorCell { current: &cell.row_edit.current, fallback: [1.0; 4], color_preview: cell.color_preview, swatch_label: true },
        edit.widget_id(("h2_shader_color_fn", label)),
        "Click to edit H2 color function",
    ) {
        *color_popup = Some(
            MaterialColorPopup::new(label, r, g, b, a).with_h2_shader_param_op(
                edit.tag_key,
                H2ShaderParamOp::EditFunctionData {
                    block_path: block_path.to_owned(),
                    data: h2_constant_color_function_data(
                        r,
                        g,
                        b,
                        a,
                        legacy_data,
                    ),
                },
            ),
        );
    }
}

fn draw_h2_create_function_color_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    create_op: &H2ShaderParamOp,
) {
    let label = cell.label;
    if let Some([r, g, b, a]) = shader_color_cell_clicked(
        ui,
        cell.rect,
        ColorCell { current: &cell.row_edit.current, fallback: [1.0; 4], color_preview: cell.color_preview, swatch_label: true },
        edit.widget_id(("h2_shader_color_create_fn", label)),
        "Click to edit H2 color function",
    ) {
        *color_popup = Some(
            MaterialColorPopup::new(label, r, g, b, a)
                .with_h2_shader_param_op(edit.tag_key, create_op.clone()),
        );
    }
}

fn draw_h2_function_scalar_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    block_path: &str,
    legacy_data: Option<&[u8]>,
) {
    let (rect, row_edit, buffer_key) = (cell.rect, cell.row_edit, cell.buffer_key);
    let current = row_edit.current.clone();
    let id = edit.widget_id(("h2_shader_fn_scalar", buffer_key));
    let draft = edit.buffers.draft_mut(buffer_key, &current);
    let mut commit = None;
    shader_cell_scope(ui, rect, |ui| {
        ui.visuals_mut().extreme_bg_color = foundation_input();
        let resp = draw_h2_value_prefixed_text_edit(ui, id, &mut draft.text, rect.width());
        select_all_on_double_click(ui, &resp, &draft.text);
        draft.note_response(&resp);
        if shader_should_commit(ui, draft, &resp) {
            commit = Some(h2_function_scalar_ops(
                block_path,
                legacy_data,
                &draft.text,
            ));
        }
        draft.keep_commit(|| {
            let (block_path, legacy_data) = (block_path.to_owned(), legacy_data.map(<[u8]>::to_vec));
            shader_draft_commit(edit.tag_key, buffer_key, move |text| {
                h2_function_scalar_ops(&block_path, legacy_data.as_deref(), text)
            })
        });
    });
    if let Some(commit) = commit {
        push_shader_commit(edit, commit);
    }
}

fn draw_h2_create_function_scalar_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    create_op: &H2ShaderParamOp,
) {
    let (rect, label, row_edit) = (cell.rect, cell.label, cell.row_edit);
    let current = row_edit.current.clone();
    let create_buf_key = format!("{}|{}", edit.tag_key, row_edit.path);
    let id = edit.widget_id(("h2_shader_create_fn_scalar", label));
    let draft = edit.buffers.draft_mut(&create_buf_key, &current);
    let mut commit = None;
    shader_cell_scope(ui, rect, |ui| {
        ui.visuals_mut().extreme_bg_color = foundation_input();
        let resp = draw_h2_value_prefixed_text_edit(ui, id, &mut draft.text, rect.width());
        select_all_on_double_click(ui, &resp, &draft.text);
        draft.note_response(&resp);
        if shader_should_commit(ui, draft, &resp) {
            commit = Some(h2_create_function_scalar_ops(create_op, &draft.text));
        }
        draft.keep_commit(|| {
            let create_op = create_op.clone();
            shader_draft_commit(edit.tag_key, &create_buf_key, move |text| {
                h2_create_function_scalar_ops(&create_op, text)
            })
        });
    });
    if let Some(commit) = commit {
        push_shader_commit(edit, commit);
    }
}

fn draw_shader_create_scalar_param_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    target: CreateScalarParamTarget<'_>,
) {
    let CreateScalarParamTarget { parameters_block_path, parameter_name, parameter_type_index, field, seed } = target;
    let (rect, label, row_edit) = (cell.rect, cell.label, cell.row_edit);
    let current = row_edit.current.clone();
    let create_buf_key = format!("{}|create:{label}", edit.tag_key);
    let id = edit.widget_id(("shader_create_scalar", label));
    let draft = edit.buffers.draft_mut(&create_buf_key, &current);
    let mut commit = None;
    shader_cell_scope(ui, rect, |ui| {
        ui.visuals_mut().extreme_bg_color = foundation_input();
        let resp = shader_value_text_edit(ui, id, &mut draft.text, rect.width());
        select_all_on_double_click(ui, &resp, &draft.text);
        draft.note_response(&resp);
        if shader_should_commit(ui, draft, &resp) {
            commit = Some(create_scalar_param_ops(
                CreateScalarParamTarget {
                    parameters_block_path,
                    parameter_name,
                    parameter_type_index,
                    field,
                    seed,
                },
                &draft.text,
            ));
        }
        draft.keep_commit(|| {
            let (block, name, type_index, field, seed) = (
                parameters_block_path.to_owned(),
                parameter_name.to_owned(),
                parameter_type_index,
                field.to_owned(),
                seed.to_vec(),
            );
            shader_draft_commit(edit.tag_key, &create_buf_key, move |text| {
                create_scalar_param_ops(
                    CreateScalarParamTarget {
                        parameters_block_path: &block,
                        parameter_name: &name,
                        parameter_type_index: type_index,
                        field: &field,
                        seed: &seed,
                    },
                    text,
                )
            })
        });
    });
    if let Some(commit) = commit {
        push_shader_commit(edit, commit);
    }
}

/// Where a typed value creates a Halo 2 template-backed parameter: the
/// parameters block, the parameter's name and type index, and the field.
#[derive(Clone, Copy)]
struct H2TemplateParameter<'a> {
    parameters_block_path: &'a str,
    parameter_name: &'a str,
    parameter_type_index: i32,
    field: &'a str,
}

fn draw_h2_create_template_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    parameter: H2TemplateParameter<'_>,
) {
    let H2TemplateParameter { parameters_block_path, parameter_name, parameter_type_index, field } = parameter;
    let (rect, label, row_edit) = (cell.rect, cell.label, cell.row_edit);
    let current = row_edit.current.clone();
    let create_buf_key = format!("{}|h2_create:{label}", edit.tag_key);
    let id = edit.widget_id(("h2_shader_create_value", label));
    let draft = edit.buffers.draft_mut(&create_buf_key, &current);
    let mut commit = None;
    shader_cell_scope(ui, rect, |ui| {
        ui.visuals_mut().extreme_bg_color = foundation_input();
        let resp = draw_h2_value_prefixed_text_edit(ui, id, &mut draft.text, rect.width());
        select_all_on_double_click(ui, &resp, &draft.text);
        draft.note_response(&resp);
        if shader_should_commit(ui, draft, &resp) {
            commit = Some(h2_create_template_value_ops(
                parameters_block_path,
                parameter_name,
                parameter_type_index,
                field,
                &draft.text,
            ));
        }
        draft.keep_commit(|| {
            let (block, name, type_index, field) = (
                parameters_block_path.to_owned(),
                parameter_name.to_owned(),
                parameter_type_index,
                field.to_owned(),
            );
            shader_draft_commit(edit.tag_key, &create_buf_key, move |text| {
                h2_create_template_value_ops(&block, &name, type_index, &field, text)
            })
        });
    });
    if let Some(commit) = commit {
        push_shader_commit(edit, commit);
    }
}

fn draw_h2_create_template_color_value(
    ui: &mut Ui,
    cell: &ShaderValueCell<'_>,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    parameter: H2TemplateParameter<'_>,
) {
    let H2TemplateParameter { parameters_block_path, parameter_name, parameter_type_index, field } = parameter;
    let label = cell.label;
    if let Some([r, g, b, a]) = shader_color_cell_clicked(
        ui,
        cell.rect,
        ColorCell { current: &cell.row_edit.current, fallback: [0.0, 0.0, 0.0, 1.0], color_preview: cell.color_preview, swatch_label: false },
        edit.widget_id(("h2_shader_color_create", label)),
        "Click to edit color",
    ) {
        *color_popup = Some(
            MaterialColorPopup::new(label, r, g, b, a).with_h2_shader_param_op(
                edit.tag_key,
                H2ShaderParamOp::EditTemplateBackedValue {
                    parameters_block_path: parameters_block_path.to_owned(),
                    parameter_name: parameter_name.to_owned(),
                    parameter_type_index,
                    field: field.to_owned(),
                    input: format!("{r}, {g}, {b}"),
                },
            ),
        );
    }
}

fn draw_shader_text_value(ui: &mut Ui, cell: &ShaderValueCell<'_>, edit: &mut FieldEditContext<'_>) {
    let (rect, row_edit, buffer_key) = (cell.rect, cell.row_edit, cell.buffer_key);
    let current = row_edit.current.clone();
    let id = edit.widget_id(("shader_text", buffer_key));
    let draft = edit.buffers.draft_mut(buffer_key, &current);
    let mut commit = None;
    shader_cell_scope(ui, rect, |ui| {
        ui.visuals_mut().extreme_bg_color = foundation_input();
        let resp = shader_value_text_edit(ui, id, &mut draft.text, rect.width());
        select_all_on_double_click(ui, &resp, &draft.text);
        draft.note_response(&resp);
        if shader_should_commit(ui, draft, &resp) {
            commit = Some(field_edit_ops(&row_edit.path, &draft.text));
        }
        draft
            .keep_commit(|| single_field_commit(edit.tag_key, buffer_key, &row_edit.path));
    });
    if let Some(ops) = commit {
        edit.push_ops(ops);
    }
}
