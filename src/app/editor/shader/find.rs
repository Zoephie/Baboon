//! What Find searches in a shader grid: the section titles, row labels and values the
//! grid paints, in the order it paints them, each at a path of its own under the grid.
//!
//! A grid is not the tag's field tree: its rows are named by the shader's definition and
//! options, show values the template supplies, and leave out the fields that only back
//! them. So Find searches a shader page, and a shader a tag embeds, as the grid shows it
//! rather than through the fields. A grid's paths start with an `@grid` segment, after the
//! path of the struct an embedded grid is drawn at, so a jump to one opens that struct;
//! nothing else in a tag has such a segment.

use super::*;
use crate::app::search::FindTargetKind;

/// The path segment every grid path carries.
pub(in crate::app) const GRID_SEGMENT: &str = "@grid";

/// Whether `path` is a place in a shader grid rather than a field of the tag.
pub(in crate::app) fn is_shader_grid_find_path(path: &str) -> bool {
    path.split('/').any(|segment| segment == GRID_SEGMENT)
}

/// Where a grid's texts are found: its root path, the struct an embedded grid is drawn at
/// (empty for a shader page's own grid) and the grid segment after it.
pub(in crate::app) fn shader_grid_find_root(at: &str) -> String {
    if at.is_empty() { GRID_SEGMENT.to_owned() } else { format!("{at}/{GRID_SEGMENT}") }
}

/// A grid path's segment for `text`: the characters field paths give a meaning to
/// (separators, ordinals and subscripts) become plain ones.
fn push_segment(path: &mut String, text: &str) {
    path.push('/');
    path.extend(text.chars().map(|ch| match ch {
        '/' => '\\',
        '#' => '_',
        '[' => '(',
        ']' => ')',
        other => other,
    }));
}

/// A section's path under the grid at `root`.
pub(in crate::app) fn shader_grid_section_path(root: &str, section: &str) -> String {
    let mut path = root.to_owned();
    push_segment(&mut path, section);
    path
}

/// A row's path under the grid at `root`, in `section` (`None` for the rows above the
/// sections).
pub(in crate::app) fn shader_grid_row_path(root: &str, section: Option<&str>, label: &str) -> String {
    let mut path = root.to_owned();
    if let Some(section) = section {
        push_segment(&mut path, section);
    }
    push_segment(&mut path, label);
    path
}

/// Where a grid text is painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum GridPlace<'m> {
    /// A section's header.
    Section(&'m str),
    /// A row, in a section or above them all.
    Row { section: Option<&'m str>, label: &'m str },
    /// A row drawn at the tag's own field path: a flags row, which marks its options at
    /// the path the field tree gives the field.
    Field(&'m str),
}

impl GridPlace<'_> {
    /// The place's path under the grid at `root`.
    pub(in crate::app) fn path(self, root: &str) -> String {
        match self {
            Self::Section(section) => shader_grid_section_path(root, section),
            Self::Row { section, label } => shader_grid_row_path(root, section, label),
            Self::Field(path) => path.to_owned(),
        }
    }
}

/// The section titles the grid draws over its fixed sections.
pub(in crate::app) const MATERIAL_SECTION: &str = "MATERIAL";
pub(in crate::app) const TEMPLATE_SECTION: &str = "TEMPLATE";
pub(in crate::app) const CATEGORIES_SECTION: &str = "CATEGORIES";
pub(in crate::app) const UNUSED_SECTION: &str = "UNUSED PARAMETERS";
pub(in crate::app) const ATMOSPHERE_SECTION: &str = "ATMOSPHERE PROPERTIES";
pub(in crate::app) const SORTING_SECTION: &str = "SORTING PROPERTIES";

/// The value a row shows as text, for Find: what its box holds for a text box (a
/// number without the cell's `value: `), none for a checkbox or a set of flags, which
/// show their state rather than words, and the cell's text for the rest.
pub(in crate::app) fn row_value_text(row: &ShaderGridRow) -> Option<&str> {
    let text = match &row.edit {
        Some(edit) if matches!(edit.kind, ShaderRowEditKind::Bool { .. } | ShaderRowEditKind::Flags(_)) => return None,
        Some(edit) if edit.kind.is_text() => edit.current.as_str(),
        _ => row.value_cell.text.as_str(),
    };
    Some(text).filter(|text| !text.is_empty())
}

/// Every text `model`'s grid paints, in the order it paints them, with where and as what
/// (a section title is a [`FindTargetKind::Block`], a row's or category's name a
/// [`FindTargetKind::Label`], what it holds a flag option, a [`FindTargetKind::Value`]
/// where Replace can rewrite it, or else a [`FindTargetKind::GridShownValue`]).
/// Rows shown only in expert mode come only with `expert_mode`, as the grid draws them.
pub(in crate::app) fn visit_shader_grid_texts<'m>(
    model: &'m ShaderEditorModel,
    expert_mode: bool,
    visit: impl FnMut(GridPlace<'m>, FindTargetKind, &'m str),
) {
    walk_shader_grid(model, expert_mode, GridTexts { visit, rows: |_: GridPlace<'m>, _: &'m ShaderGridRow| {} });
}

/// The walk [`visit_shader_grid_texts`] and [`shader_grid_row_at`] share.
fn walk_shader_grid<'m>(
    model: &'m ShaderEditorModel,
    expert_mode: bool,
    mut texts: GridTexts<impl FnMut(GridPlace<'m>, FindTargetKind, &'m str), impl FnMut(GridPlace<'m>, &'m ShaderGridRow)>,
) {
    let header = &model.header;
    for row in &model.top_rows {
        texts.row(None, row);
    }
    if model.has_material_row && !header.materials.is_empty() {
        texts.section(MATERIAL_SECTION);
        for row in &header.materials {
            texts.row(Some(MATERIAL_SECTION), row);
        }
    }
    let expert = usize::from(expert_mode);
    for row in [&header.definition[expert], &header.template[expert]].into_iter().flatten() {
        texts.row(None, row);
    }
    if !model.template_rows.is_empty() {
        texts.section(TEMPLATE_SECTION);
        for row in &model.template_rows {
            texts.row(Some(TEMPLATE_SECTION), row);
        }
    }
    if !model.categories.is_empty() {
        texts.section(CATEGORIES_SECTION);
        for category in &model.categories {
            let place = GridPlace::Row { section: Some(CATEGORIES_SECTION), label: &category.name };
            (texts.visit)(place, FindTargetKind::Label, &category.name);
            if let Some(option) = category.options.get(category.selected_option()) {
                (texts.visit)(place, FindTargetKind::GridShownValue, option);
            }
        }
    }
    for (index, section) in model.sections.iter().enumerate() {
        let title = section.title.as_str();
        texts.section(title);
        if let Some(Some(row)) = header.option_rows.get(index) {
            texts.row(Some(title), row);
        }
        for row in &section.rows {
            if expert_mode || !section.expert_only.contains(&row.label) {
                texts.row(Some(title), row);
            }
        }
        for unused in model.unused_parameters.iter().filter(|unused| unused.category.as_deref() == Some(title)) {
            for row in &unused.rows {
                texts.row(Some(title), row);
            }
        }
    }
    if model.unused_parameters.iter().any(|unused| unused.category.is_none()) {
        texts.section(UNUSED_SECTION);
        for unused in model.unused_parameters.iter().filter(|unused| unused.category.is_none()) {
            for row in &unused.rows {
                texts.row(Some(UNUSED_SECTION), row);
            }
        }
    }
    let flags = &model.atmosphere_flags;
    if !flags.options.is_empty() || !model.custom_fog_setting_index.label.is_empty() {
        texts.section(ATMOSPHERE_SECTION);
        if !flags.options.is_empty() {
            texts.flags(Some(ATMOSPHERE_SECTION), flags);
        }
        if !model.custom_fog_setting_index.label.is_empty() {
            texts.row(Some(ATMOSPHERE_SECTION), &model.custom_fog_setting_index);
        }
    }
    if !model.sort_layer.label.is_empty() {
        texts.section(SORTING_SECTION);
        texts.row(Some(SORTING_SECTION), &model.sort_layer);
    }
}

/// The row of `model`'s grid found at `path` under `root` (see [`GridPlace::path`]),
/// as [`visit_shader_grid_texts`] walks it.
pub(in crate::app) fn shader_grid_row_at<'m>(
    model: &'m ShaderEditorModel,
    expert_mode: bool,
    root: &str,
    path: &str,
) -> Option<&'m ShaderGridRow> {
    let mut found = None;
    walk_shader_grid(model, expert_mode, GridTexts {
        visit: |_: GridPlace<'m>, _: FindTargetKind, _: &'m str| {},
        rows: |place: GridPlace<'m>, row: &'m ShaderGridRow| {
            if found.is_none() && place.path(root) == path {
                found = Some(row);
            }
        },
    });
    found
}

/// [`visit_shader_grid_texts`]'s visitor, fed a section, row or flags row at a time,
/// and told of each row as it passes.
struct GridTexts<F, R> {
    visit: F,
    rows: R,
}

impl<'m, F: FnMut(GridPlace<'m>, FindTargetKind, &'m str), R: FnMut(GridPlace<'m>, &'m ShaderGridRow)> GridTexts<F, R> {
    fn section(&mut self, title: &'m str) {
        (self.visit)(GridPlace::Section(title), FindTargetKind::Block, title);
    }

    fn row(&mut self, section: Option<&'m str>, row: &'m ShaderGridRow) {
        let place = GridPlace::Row { section, label: &row.label };
        (self.visit)(place, FindTargetKind::Label, &row.label);
        if let Some(value) = row_value_text(row) {
            let kind = if shader_row_is_replaceable(row) { FindTargetKind::Value } else { FindTargetKind::GridShownValue };
            (self.visit)(place, kind, value);
        }
        (self.rows)(place, row);
    }

    /// A flags row: its name, then each option by bit, at the field tree's path for the
    /// field when it has one ([`ShaderFlagsRow::find_path`]).
    fn flags(&mut self, section: Option<&'m str>, flags: &'m ShaderFlagsRow) {
        let place = flags_row_place(section, flags);
        (self.visit)(place, FindTargetKind::Label, &flags.label);
        for option in &flags.options {
            (self.visit)(place, FindTargetKind::FlagOption(option.bit), &option.label);
        }
    }
}

/// Where a flags row is found: at its field's path when it has one, as the field tree
/// marks a flags field, else as a row of its section.
pub(in crate::app) fn flags_row_place<'m>(section: Option<&'m str>, flags: &'m ShaderFlagsRow) -> GridPlace<'m> {
    if flags.find_path.is_empty() {
        GridPlace::Row { section, label: &flags.label }
    } else {
        GridPlace::Field(&flags.find_path)
    }
}

/// Where the grid being drawn is found, kept while Find has matches to show: its root
/// path and the section being drawn, which its rows' paths are under.
#[derive(Clone)]
struct GridFindScope {
    root: Arc<str>,
    section: Option<Arc<str>>,
}

fn grid_find_scope_id() -> egui::Id {
    egui::Id::unique("shader_grid_find_scope")
}

/// Whether Find has matches to show, so the grid marks what it paints.
fn finding(ui: &Ui) -> bool {
    ui.data(|data| {
        data.get_temp::<Arc<crate::app::search::FindRenderSnapshot>>(crate::app::search::find_render_snapshot_id())
            .is_some()
    })
}

/// Start drawing a grid found at `at` (see [`shader_grid_find_root`]): while Find has
/// matches, its rows mark themselves for them.
pub(super) fn begin_grid_find(ui: &Ui, at: &str) {
    if finding(ui) {
        let root = Arc::from(shader_grid_find_root(at));
        ui.data_mut(|data| data.insert_temp(grid_find_scope_id(), GridFindScope { root, section: None }));
    } else {
        end_grid_find(ui);
    }
}

/// The grid is drawn: rows drawn after it (another grid's, a field's) mark nothing of
/// its, and no row looks up Find's matches against its last one.
pub(super) fn end_grid_find(ui: &Ui) {
    ui.data_mut(|data| data.remove::<GridFindScope>(grid_find_scope_id()));
    crate::app::search::clear_find_render_cell(ui);
}

/// Move the grid being drawn into `section` (`None`: the rows above the sections), and
/// mark its header for Find. The section's path, while Find has matches.
pub(super) fn enter_grid_find_section(ui: &Ui, tag_key: &str, section: Option<&str>) -> Option<String> {
    let mut scope = ui.data(|data| data.get_temp::<GridFindScope>(grid_find_scope_id()))?;
    let path = section.map(|section| shader_grid_section_path(&scope.root, section));
    scope.section = section.map(Arc::from);
    ui.data_mut(|data| data.insert_temp(grid_find_scope_id(), scope));
    match &path {
        Some(path) => crate::app::search::mark_find_render_cell(ui, tag_key, path),
        None => crate::app::search::clear_find_render_cell(ui),
    }
    path
}

/// The path of the row labelled `label` in the grid and section being drawn, while Find
/// has matches.
pub(super) fn grid_find_row_path(ui: &Ui, label: &str) -> Option<String> {
    let scope = ui.data(|data| data.get_temp::<GridFindScope>(grid_find_scope_id()))?;
    Some(shader_grid_row_path(&scope.root, scope.section.as_deref(), label))
}

/// The path of the flags row `flags` in the section being drawn, while Find has matches.
pub(super) fn grid_find_flags_path(ui: &Ui, flags: &ShaderFlagsRow) -> Option<String> {
    let scope = ui.data(|data| data.get_temp::<GridFindScope>(grid_find_scope_id()))?;
    Some(flags_row_place(scope.section.as_deref(), flags).path(&scope.root))
}

/// Whether a section at `path` holds the field a Find or reference jump is heading
/// for, so it opens to show it.
pub(super) fn grid_section_holds_jump(ui: &Ui, edit: &FieldEditContext<'_>, path: &str) -> bool {
    let inside = |target: &str| {
        target.strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    edit.rows.nav.is_some_and(|nav| nav.tag_key == edit.tag_key && inside(&nav.field_path))
        || ui.data(|data| data.get_temp::<String>(field_jump_target_id(edit.tag_key))).is_some_and(|target| inside(&target))
}

/// A grid row at `path`, drawn in `rect`: marked for Find's highlights, scrolled to when a
/// jump is for it (the jump then ends), and glowing while the jump's glow lasts. Call once
/// the row is drawn, with [`mark_grid_find_row`] before. Its place is recorded among
/// the pane's rows, so Find's scroll bar marks find it.
pub(super) fn finish_grid_find_row(ui: &Ui, edit: &mut FieldEditContext<'_>, path: &str, rect: egui::Rect) {
    // Where the row is, for Find's marks along the scroll bar.
    if let Some(heights) = edit.rows.heights.as_deref_mut() {
        heights.enter(path, rect.top());
        heights.record(path, rect.height(), 0.0);
    }
    let target = field_jump_target_id(edit.tag_key);
    if ui.data(|data| data.get_temp::<String>(target)).as_deref() == Some(path) {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
        ui.data_mut(|data| {
            data.remove::<String>(target);
            if data.get_temp::<String>(jump_target_id(edit.tag_key)).as_deref() == Some(path) {
                data.remove::<String>(jump_target_id(edit.tag_key));
            }
        });
        ui.ctx().request_repaint();
    }
    if edit.rows.nav.is_some() && edit.field_nav_glow(path, ui.input(|input| input.time)) {
        ui.painter().rect_filled(rect, 0.0, jump_glow());
    }
}

/// Mark the grid row at `path` as the one being painted, for Find's highlights.
pub(super) fn mark_grid_find_row(ui: &Ui, edit: &FieldEditContext<'_>, path: &str) {
    crate::app::search::mark_find_render_cell(ui, edit.tag_key, path);
}

/// The kind of match the value of the grid row being drawn is (see
/// [`visit_shader_grid_texts`]): a [`FindTargetKind::GridShownValue`] where Find found
/// one there, else a [`FindTargetKind::Value`]. Its value draws its matches as either.
pub(super) fn grid_value_kind(ui: &Ui) -> FindTargetKind {
    use crate::app::search::{FindRenderCell, FindRenderSnapshot, find_render_cell_id, find_render_snapshot_id};
    let shown = ui.data(|data| {
        let snapshot = data.get_temp::<Arc<FindRenderSnapshot>>(find_render_snapshot_id())?;
        let cell = data.get_temp::<FindRenderCell>(find_render_cell_id())?;
        Some(snapshot.matching_cells.contains(&cell.tag_key, &cell.field_path, FindTargetKind::GridShownValue))
    });
    if shown == Some(true) { FindTargetKind::GridShownValue } else { FindTargetKind::Value }
}
