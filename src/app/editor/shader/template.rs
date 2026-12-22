//! Reach's shader templates in the shader grid: a shader's `reference` names a
//! template whose options and parameters fill in whatever the shader leaves
//! unset, and a template can lock categories and parameters against the
//! shaders that use it.
//!
//! What a template supplies follows tool, through blam-tags
//! (`RenderMethod::usable_reference`, `resolved_option`): Reach's, Halo 4's
//! and H2A's tools all lay it in the same way. Locks are Foundation's rule
//! alone (no tool reads them), so a locked row is read-only here but never
//! stops a save, and a shader's own value under a lock is still shown, with
//! the Clear that hands the row back to the template.

use super::*;
use blam_tags::render_method::LockedPart;

/// A template shader as the grid reads it: the tag, to build its rows with
/// the same row builders, and its parsed render method.
pub(in crate::app) struct ShaderTemplate<'o> {
    tag: TemplateTag<'o>,
    edit_prefix: String,
}

/// Where a template's tag comes from.
enum TemplateTag<'o> {
    /// The file, as last saved.
    Loaded(Arc<LoadedTemplate>),
    /// Its tab, unsaved edits and all, with the render method read from it.
    Open(&'o TagFile, Box<RenderMethod>),
}

impl ShaderTemplate<'_> {
    pub(super) fn tag(&self) -> &TagFile {
        match &self.tag {
            TemplateTag::Loaded(loaded) => &loaded.tag,
            TemplateTag::Open(tag, _) => tag,
        }
    }

    /// The template's own element for the parameter `name`, which the
    /// shader's new sampler and extern overrides start from.
    pub(super) fn element(&self, name: &str) -> Option<TemplateElement<'_>> {
        let index = self.method().parameters.iter().position(|parameter| parameter.parameter_name == name)?;
        Some(TemplateElement {
            tag: self.tag(),
            edit_prefix: &self.edit_prefix,
            index,
            flags: self.method().parameters[index].bitmap_flags,
        })
    }

    /// The template's render method, borrowed from the cached file when it
    /// came from one.
    pub(super) fn method(&self) -> &RenderMethod {
        match &self.tag {
            TemplateTag::Loaded(loaded) => &loaded.method,
            TemplateTag::Open(_, method) => method,
        }
    }
}

/// A template read from its file.
pub(in crate::app) struct LoadedTemplate {
    tag: TagFile,
    method: RenderMethod,
}

/// Template shaders read from their files, by group and path; `None` is a
/// cached miss. Dropped with the render-method caches when a render method is
/// saved or changes on disk.
pub(in crate::app) type ShaderTemplateCache = HashMap<String, Option<Arc<LoadedTemplate>>>;

/// Tags open in Baboon, by reference. Foundation reads a template through
/// the one copy its tag system has loaded (ManagedBlam's reference lookup,
/// 0x181171C50, resolves into it), so a template open for editing gives its
/// shaders its unsaved values; the grid does the same through this.
pub(in crate::app) trait OpenTags {
    fn open_tag(&self, group_tag: u32, path: &str) -> Option<&TagFile>;

    /// The open document of the tag with file `extension` (its group's name)
    /// at `path`, with its key and stamps: for an editor that writes into
    /// another open document (the scenario view's resource tags). `None`
    /// where the tags are not this kind of source, or the tag is not open.
    fn open_document(&self, _extension: &str, _path: &str) -> Option<OpenDocument<'_>> {
        None
    }

    /// The complete loose document set, when available. Callers can use its
    /// keys to rule out closed tags before resolving references on disk.
    fn loose_documents(&self) -> Option<&OpenDocuments<'_>> {
        None
    }
}

/// One open document, as [`OpenTags::open_document`] finds it.
pub(in crate::app) struct OpenDocument<'a> {
    /// The kit's key for it (`EditorCommand::ApplyPopupOps`' `tag_key`).
    pub(in crate::app) key: String,
    pub(in crate::app) tag: &'a TagFile,
    /// `(id, edit revision)`, as `FieldEditContext::document_revision`.
    pub(in crate::app) revision: (u64, u64),
    pub(in crate::app) layout: crate::core::document::LayoutStamp,
}

/// A loose kit's open documents, found by reference as the browser keys them.
pub(in crate::app) struct OpenDocuments<'a> {
    pub(in crate::app) documents: &'a HashMap<String, TagDocument>,
    pub(in crate::app) root: &'a Path,
}

impl OpenDocuments<'_> {
    /// The key a tab opened by reference has for the file `path`.`extension`.
    fn key_of(&self, extension: &str, path: &str) -> Option<String> {
        let file = blam_tags::paths::resolve_tag_path(self.root, path, extension);
        if !file.exists() {
            return None;
        }
        // Keyed as the scan spells the file, as a tab opened by reference is.
        let file = crate::core::source::path_spelled_on_disk(self.root, &file);
        Some(file_entry_key(&file))
    }
}

impl OpenTags for OpenDocuments<'_> {
    fn open_tag(&self, group_tag: u32, path: &str) -> Option<&TagFile> {
        let extension = blam_tags::paths::group_tag_to_extension(group_tag)?;
        self.documents.get(&self.key_of(extension, path)?).map(|document| document.tag())
    }

    fn open_document(&self, extension: &str, path: &str) -> Option<OpenDocument<'_>> {
        let key = self.key_of(extension, path)?;
        let document = self.documents.get(&key)?;
        Some(OpenDocument { revision: (document.id, document.dirty.revision()), layout: document.layout_stamp(), tag: document.tag(), key })
    }

    fn loose_documents(&self) -> Option<&OpenDocuments<'_>> {
        Some(self)
    }
}

/// `tag`'s render method, as the shader's own is read: `RenderMethod::from_tag`
/// reports what it cannot resolve, so there is nothing left to catch. See the note
/// in `build_shader_editor_model` for what used to be guarded and why.
fn read_render_method(tag: &TagFile) -> Option<RenderMethod> {
    RenderMethod::from_tag(tag).ok()
}

fn cached_shader_template(
    source: &TagSource,
    group_tag: u32,
    path: &str,
    cache: &mut ShaderTemplateCache,
) -> Option<Arc<LoadedTemplate>> {
    let key = format!("{group_tag:08x}:{}", path.to_ascii_lowercase());
    if let Some(cached) = cache.get(&key) {
        return cached.clone();
    }
    let template = blam_tags::paths::group_tag_to_extension(group_tag)
        .and_then(|extension| {
            load_referenced_tag_from_source(source, path, extension, group_tag.to_be_bytes()).ok()
        })
        .and_then(|tag| {
            let method = read_render_method(&tag)?;
            Some(Arc::new(LoadedTemplate { tag, method }))
        });
    cache.insert(key, template.clone());
    template
}

/// The template `reference` names: its open tab, else its file.
fn shader_template<'o>(
    source: &TagSource,
    group_tag: u32,
    path: &str,
    cache: &mut ShaderTemplateCache,
    open: Option<&'o dyn OpenTags>,
) -> Option<ShaderTemplate<'o>> {
    if let Some(tag) = open.and_then(|open| open.open_tag(group_tag, path)) {
        let method = read_render_method(tag)?;
        return Some(ShaderTemplate { edit_prefix: render_method_edit_prefix(tag), tag: TemplateTag::Open(tag, Box::new(method)) });
    }
    let loaded = cached_shader_template(source, group_tag, path, cache)?;
    Some(ShaderTemplate {
        edit_prefix: render_method_edit_prefix(&loaded.tag),
        tag: TemplateTag::Loaded(loaded),
    })
}

/// What a shader's `reference` amounts to.
pub(in crate::app) enum TemplateLink<'o> {
    /// No reference.
    None,
    /// A template tool lays under the shader.
    Usable(Box<ShaderTemplate<'o>>),
    /// A reference tool ignores, and why.
    Ignored(&'static str),
}

impl<'o> TemplateLink<'o> {
    pub(super) fn template(&self) -> Option<&ShaderTemplate<'o>> {
        match self {
            Self::Usable(template) => Some(template),
            _ => None,
        }
    }
}

pub(super) fn template_link<'o>(
    method: &RenderMethod,
    source: &TagSource,
    cache: &mut ShaderTemplateCache,
    open: Option<&'o dyn OpenTags>,
) -> TemplateLink<'o> {
    let Some((group_tag, path)) = method.reference.as_ref().filter(|(_, path)| !path.is_empty()) else {
        return TemplateLink::None;
    };
    let Some(template) = shader_template(source, *group_tag, path, cache, open) else {
        return TemplateLink::Ignored("The reference does not load, so nothing comes from it.");
    };
    if method.usable_reference(Some(template.method())).is_some() {
        return TemplateLink::Usable(Box::new(template));
    }
    TemplateLink::Ignored(if method.is_template {
        "A template's own reference is ignored: tool lays no template under a template."
    } else if !template.method().is_template {
        "The reference is not a template (its \"is template\" is off), so tool ignores it."
    } else if !template.method().definition_path.eq_ignore_ascii_case(&method.definition_path) {
        "The reference uses another render method definition, so tool ignores it."
    } else {
        "A shader's reference must be a shader, so tool ignores this one."
    })
}

/// How a shader's rows relate to templates while they are built.
#[derive(Clone, Copy)]
pub(in crate::app) enum RowTemplateContext<'a> {
    /// No template is involved.
    None,
    /// A shader that uses `template`; the rows belong to category `category`.
    Child { template: &'a ShaderTemplate<'a>, category: usize },
    /// A template, whose locks are edited; the rows belong to `category`.
    Template { category: usize },
}

/// The part of `parameter` a row shows, as a template locks it: `Some(None)`
/// for the parameter's own row, `Some(Some(part))` for one of its parts (the
/// part its builder marked), and `None` for a row no lock covers.
fn locked_part(parameter: &str, row: &ShaderGridRow) -> Option<Option<LockedPart>> {
    match row.part {
        Some(part) => Some(Some(part)),
        None => (row.label == parameter).then_some(None),
    }
}

/// The animated parameter type a part's row writes, for the parts a shader
/// can override by adding a constant function.
fn animated_output(part: LockedPart) -> Option<blam_tags::render_method::RenderMethodAnimatedParameterType> {
    use blam_tags::render_method::RenderMethodAnimatedParameterType as Animated;
    match part {
        LockedPart::Animated(
            kind @ (Animated::ScaleUniform
            | Animated::ScaleX
            | Animated::ScaleY
            | Animated::TranslationX
            | Animated::TranslationY
            | Animated::FrameIndex
            | Animated::Alpha),
        ) => Some(kind),
        _ => None,
    }
}

fn is_create_kind(kind: &ShaderRowEditKind) -> bool {
    matches!(
        kind,
        ShaderRowEditKind::BitmapRef { create: Some(_), .. }
            | ShaderRowEditKind::Bool { create: Some(_) }
            | ShaderRowEditKind::CreateScalarParam { .. }
            | ShaderRowEditKind::CreateFunctionColor { .. }
            | ShaderRowEditKind::CreateFunctionScalar { .. }
            | ShaderRowEditKind::CreateFromAction(_)
    )
}

/// Take a template row's edits away, so none of its paths lead anywhere.
fn strip_edits(row: &mut ShaderGridRow) {
    row.edit = None;
    row.context_menu = None;
    row.create_anim_op = None;
    for view in [row.function.as_mut(), row.constant_function_view.as_mut()].into_iter().flatten() {
        view.edit = None;
    }
}

/// A row the template locks: read-only, keeping only the Clear that removes
/// the shader's own value, if it has one, so the template's applies again.
/// `whole` says the row is the parameter's own, not one of its parts.
fn lock_row(row: &mut ShaderGridRow, whole: bool) {
    let revert = reset_op_for_row(row).or_else(|| animated_backing_revert(row, whole));
    strip_edits(row);
    if let Some(template) = row.template.as_mut() {
        template.locked = true;
        template.revert = revert;
    }
}

/// The Clear of a row the shader backs with an animated parameter (a value
/// or color function, an alpha, a bitmap transform), whose edit path ends in
/// `function/data` and so names no element to delete. A part's function is
/// deleted alone, so the template's applies to it; the parameter's own row
/// deletes the whole element, as Clear does for a plain value.
fn animated_backing_revert(row: &ShaderGridRow, whole: bool) -> Option<BlockOp> {
    if !row.is_overridden {
        return None;
    }
    let (block_path, block_index) = match row.edit.as_ref().map(|edit| &edit.kind) {
        Some(
            ShaderRowEditKind::FunctionScalar { block_path, block_index }
            | ShaderRowEditKind::FunctionColor { block_path, block_index },
        ) => (block_path.clone(), *block_index),
        _ => [row.function.as_ref(), row.constant_function_view.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|view| view.edit.as_ref().map(|edit| (edit.block_path.clone(), edit.block_index)))?,
    };
    if block_path.is_empty() {
        return None;
    }
    if whole {
        // `parameters[i]/animated parameters`: its owner is element `i`.
        return shader_parameter_delete_op_from_field_path(&block_path);
    }
    Some(BlockOp { path: block_path, kind: BlockEdit::Delete(block_index) })
}

/// The context a child's rows for one parameter are merged in.
pub(super) struct ChildParameter<'a> {
    pub(super) template: &'a ShaderTemplate<'a>,
    pub(super) category: usize,
    pub(super) parameter: &'a RenderMethodOptionParameter,
    /// The shader's own `parameters[]` element for this parameter, and its
    /// index.
    pub(super) own: Option<&'a RenderMethodParameter>,
    pub(super) own_index: Option<usize>,
    pub(super) edit_prefix: &'a str,
}

/// The template's rows for `cx`'s parameter, built as the shader's are.
pub(super) fn template_parameter_rows(option: &RenderMethodOption, cx: &ChildParameter<'_>) -> Vec<ShaderGridRow> {
    let template = cx.template;
    let index = template
        .method()
        .parameters
        .iter()
        .position(|value| value.parameter_name == cx.parameter.parameter_name);
    shader_parameter_rows(
        option,
        cx.parameter,
        index.map(|index| &template.method().parameters[index]),
        &template.edit_prefix,
        index,
        template.tag(),
        None,
    )
}

/// A shader's rows for one parameter with its template's laid in: the
/// template's values as the defaults, the template's parts the shader lacks
/// as rows of their own, and the template's locks.
pub(super) fn merge_template_rows(
    own: Vec<ShaderGridRow>,
    mut template_rows: Vec<ShaderGridRow>,
    cx: &ChildParameter<'_>,
) -> Vec<ShaderGridRow> {
    let name = &cx.parameter.parameter_name;
    let kind = cx.parameter.parameter_type.map(|kind| kind.get());
    let locked = |row: &ShaderGridRow| {
        locked_part(name, row)
            .is_some_and(|part| cx.template.method().parameter_locked(cx.category, name, kind, part))
    };
    use blam_tags::render_method::RenderMethodParameterType as ParameterType;
    // Tool copies a template's parameter whole only where the shader has no
    // element for it. Where the shader has one, only a bitmap or an ARGB
    // color takes anything more from the template (its unset sampler fields
    // and missing animations); every other type keeps the option's defaults
    // for what the shader leaves out (`append_parameters_from_reference_shader`).
    if cx.own.is_some() && !matches!(kind, Some(ParameterType::Bitmap | ParameterType::ArgbColor)) {
        template_rows.clear();
    }
    let own_bitmap_empty = kind == Some(ParameterType::Bitmap)
        && cx.own.is_some_and(|own| own.bitmap_path.is_empty());
    // Tool fills an unset x wrap mode from the template's *y* mode when the
    // shader has its own element (`inherit_bitmap`, reproduced as tool does
    // it), so the x row shows that.
    let template_y_wrap = (kind == Some(ParameterType::Bitmap) && cx.own.is_some())
        .then(|| {
            template_rows.iter().find(|template_row| {
                template_row.is_overridden
                    && template_row.part == Some(LockedPart::AddressModeY)
            })
        })
        .flatten()
        .map(|template_row| {
            (template_row.value_cell.clone(), template_row.edit.as_ref().map(|edit| edit.current.clone()))
        });
    let is_x_wrap = |row: &ShaderGridRow| row.part == Some(LockedPart::AddressModeX);
    let mut rows = Vec::with_capacity(own.len().max(template_rows.len()));
    for mut row in own {
        let from_template = template_rows
            .iter()
            .position(|template_row| template_row.label == row.label)
            .map(|at| template_rows.remove(at))
            .filter(|template_row| template_row.is_overridden);
        let supplies = from_template.is_some();
        if let Some(mut template_row) = from_template {
            if is_x_wrap(&row)
                && let Some((cell, current)) = template_y_wrap.clone()
            {
                template_row.value_cell = cell;
                if let (Some(edit), Some(current)) = (template_row.edit.as_mut(), current) {
                    edit.current = current;
                }
            }
            let template_value = template_row.edit.as_ref().map(|edit| edit.current.clone());
            strip_edits(&mut template_row);
            // Foundation starts an override from the template's value.
            if !row.is_overridden {
                if let (Some(own_edit), Some(value)) = (row.edit.as_mut(), template_value)
                    && is_create_kind(&own_edit.kind)
                {
                    own_edit.current = value;
                }
                row.value_cell = template_row.value_cell.clone();
            } else if own_bitmap_empty && locked_part(name, &row) == Some(None) {
                // The shader's element names no bitmap, so tool takes the
                // template's: show that, not the option's default.
                if let (Some(own_edit), Some(value)) = (row.edit.as_mut(), template_value) {
                    own_edit.current = value;
                }
                row.value_cell = template_row.value_cell.clone();
            }
            row.default_cell = Some(template_row.value_cell);
        }
        row.template = Some(RowTemplate { supplies, ..RowTemplate::default() });
        if locked(&row) {
            let whole = locked_part(name, &row) == Some(None);
            lock_row(&mut row, whole);
        }
        rows.push(row);
    }
    // Parts only the template sets, which tool copies onto the shader.
    for mut template_row in template_rows.into_iter().filter(|row| row.is_overridden) {
        if is_x_wrap(&template_row)
            && let Some((cell, current)) = template_y_wrap.clone()
        {
            template_row.value_cell = cell;
            if let (Some(edit), Some(current)) = (template_row.edit.as_mut(), current) {
                edit.current = current;
            }
        }
        let value = template_row.edit.as_ref().map(|edit| edit.current.clone());
        let mut row = template_row;
        strip_edits(&mut row);
        row.default_cell = Some(row.value_cell.clone());
        row.is_overridden = false;
        let part = row.part;
        let sampler = part.and_then(bitmap_sampler_override);
        let output = part.and_then(animated_output);
        // The template's own short for the part, read from its element: the y
        // mode for an x row that shows it (as tool fills it, above).
        let sampler_value = sampler.and_then(|sampler| {
            let read = match part {
                Some(LockedPart::AddressModeX) if template_y_wrap.is_some() => {
                    bitmap_sampler_override(LockedPart::AddressModeY)?
                }
                _ => sampler,
            };
            cx.template.element(name)?.claimed_sampler(read)
        });
        if let (Some(sampler), Some(value)) = (sampler, sampler_value) {
            let own_flags = cx.own.map(|own| own.bitmap_flags).unwrap_or(0);
            row.edit = Some(ShaderRowEdit {
                path: None,
                current: value.to_string(),
                kind: ShaderRowEditKind::CreateFromAction(sampler_override_action(
                    sampler,
                    cx.parameter,
                    cx.edit_prefix,
                    cx.own_index,
                    own_flags,
                    value,
                    None,
                )),
            });
        } else if let (Some(output), Some(value), None) = (output, value, row.function.as_ref()) {
            let target = match cx.own_index {
                Some(index) => existing_shader_function_target(cx.edit_prefix, index, output),
                None => new_shader_function_target(
                    cx.edit_prefix,
                    name,
                    shader_parameter_kind(cx.parameter),
                    output,
                ),
            };
            row.edit = Some(ShaderRowEdit {
                path: None,
                current: value,
                kind: ShaderRowEditKind::CreateFunctionScalar { target },
            });
        }
        row.template = Some(RowTemplate { supplies: true, ..RowTemplate::default() });
        if locked(&row) {
            let whole = locked_part(name, &row) == Some(None);
            lock_row(&mut row, whole);
        }
        rows.push(row);
    }
    rows
}

/// A template's rows for one parameter of category `category`, each with the
/// lock its author can toggle. Foundation offers a parameter's locks only
/// inside a locked category.
///
/// A part's padlock on a parameter with no `locked parameters` element
/// creates one holding just the part's bit, as ManagedBlam's set-locked does
/// (Reach `ManagedBlam_patched.reach.dll` sub_181173230,
/// `c_render_method_interface` vtable 0x181740AC0 slot 91: on a template it
/// finds the element by name and type, sub_181170C30, and makes one when
/// there is none). Tool reads no locks; they are Foundation's alone.
pub(super) fn add_lock_toggles(
    rows: &mut [ShaderGridRow],
    method: &RenderMethod,
    category: usize,
    parameter: &RenderMethodOptionParameter,
    edit_prefix: &str,
) {
    if !method.option_locked(category) {
        return;
    }
    let name = &parameter.parameter_name;
    let kind = parameter.parameter_type.map(|kind| kind.get());
    let block = append_field_path(edit_prefix, "locked parameters");
    let element = method.locked_parameters.iter().position(|locked| {
        &locked.parameter_name == name && locked.parameter_type.map(|kind| kind.get()) == kind
    });
    let new_lock = |flags: u32| {
        ShaderContextAction::ParameterOp(ShaderParamOp {
            parameters_block_path: block.clone(),
            parameter_name: name.clone(),
            parameter_type: Some(shader_parameter_kind(parameter)),
            initial_fields: vec![
                ShaderParamInitialField { field: "animated parameter flags".to_owned(), input: flags.to_string() },
            ],
            animated_parameters: Vec::new(),
        })
    };
    for row in rows {
        let Some(part) = locked_part(name, row) else {
            continue;
        };
        let toggle = match (part, element) {
            (None, Some(index)) => ShaderContextAction::BlockOps(vec![BlockOp {
                path: block.clone(),
                kind: BlockEdit::Delete(index),
            }]),
            (None, None) => new_lock(0),
            (Some(part), Some(index)) => ShaderContextAction::FieldEdits(vec![PendingFieldEdit {
                path: format!("{block}[{index}]/animated parameter flags"),
                input: (method.locked_parameters[index].animated_parameter_flags ^ part.bit()).to_string(),
            }]),
            (Some(part), None) => new_lock(part.bit()),
        };
        row.template = Some(RowTemplate {
            lock_toggle: Some(LockToggle {
                locked: method.parameter_locked(category, name, kind, part),
                toggle,
            }),
            ..RowTemplate::default()
        });
    }
}

/// The toggle for a template's lock on category `index`.
pub(super) fn category_lock_toggle(method: &RenderMethod, index: usize, edit_prefix: &str) -> Option<LockToggle> {
    let bit = 1u32.checked_shl(u32::try_from(index).ok()?)?;
    Some(LockToggle {
        locked: method.option_locked(index),
        toggle: ShaderContextAction::FieldEdits(vec![PendingFieldEdit {
            path: append_field_path(edit_prefix, "locked options"),
            input: (method.locked_options ^ bit).to_string(),
        }]),
    })
}

/// The green or red template mark (Foundation's "T") beside a row a template
/// supplies or locks, at the right of the row's default cell. `overridden`
/// says whether the shader sets the row itself, which the hover tells apart
/// from leaving it to the template.
pub(super) fn draw_template_mark(
    ui: &Ui,
    default_rect: egui::Rect,
    mark: Option<&RowTemplate>,
    overridden: bool,
    id: impl std::hash::Hash + std::fmt::Debug,
) {
    let Some(mark) = mark.filter(|mark| mark.lock_toggle.is_none() && (mark.supplies || mark.locked)) else {
        return;
    };
    let side = 16.0;
    let badge = egui::Rect::from_center_size(
        egui::pos2(default_rect.right() - side / 2.0 - 2.0, default_rect.center().y),
        Vec2::splat(side),
    );
    let color = if mark.locked { shader_template_locked() } else { shader_template_supplied() };
    paint_button_icon_at(ui, ButtonIcon::Template, badge, color);
    ui.interact(badge, ui.make_persistent_id(("shader_template_mark", id)), Sense::hover())
        .on_hover_text(template_mark_hover(mark, overridden));
}

/// What a template mark says on hover.
fn template_mark_hover(mark: &RowTemplate, overridden: bool) -> &'static str {
    match (mark.locked, mark.supplies, overridden) {
        (true, _, _) => "Locked by the template: this shader can't override it. Its own value, if any, still builds; Clear hands the row back to the template.",
        (false, true, false) => "Supplied by the template while this shader leaves it unset.",
        (false, true, true) => "The template has a value here; this shader's own overrides it.",
        (false, false, _) => "",
    }
}

/// A template's lock toggle, a padlock left of the row's label.
pub(super) fn draw_lock_toggle(
    ui: &mut Ui,
    row_rect: egui::Rect,
    mark: Option<&RowTemplate>,
    edit: &mut FieldEditContext<'_>,
    label: &str,
) {
    let Some(toggle) = mark.and_then(|mark| mark.lock_toggle.as_ref()) else {
        return;
    };
    let rect = egui::Rect::from_center_size(egui::pos2(row_rect.left() + 14.0, row_rect.center().y), Vec2::splat(16.0));
    #[cfg(test)]
    super::record_test_rect(ui, "shader_lock_test_rects", label.to_owned(), rect);
    let response = ui
        .interact(rect, ui.make_persistent_id(("shader_lock_toggle", label)), if edit.editable { Sense::click() } else { Sense::hover() })
        .on_hover_text(if toggle.locked {
            "Locked: shaders using this template can't override it. Click to unlock."
        } else {
            "Unlocked: shaders using this template can override it. Click to lock."
        });
    let color = if toggle.locked { shader_template_locked() } else { material_muted_text() };
    paint_padlock(ui.painter(), rect.center(), toggle.locked, color);
    if response.clicked() && edit.editable {
        push_shader_context_action(edit, &toggle.toggle);
    }
}

fn paint_padlock(painter: &egui::Painter, center: egui::Pos2, locked: bool, color: Color32) {
    let body = egui::Rect::from_center_size(center + Vec2::new(0.0, 2.5), Vec2::new(10.0, 7.0));
    painter.rect_filled(body, 1.5, color);
    let stroke = Stroke::new(1.5_f32, color);
    let left = body.left() + 2.5;
    let right = body.right() - 2.5;
    let top = body.top() - 4.0;
    // An open lock's shackle stands up off its right post.
    let lift = if locked { 0.0 } else { 2.5 };
    painter.line_segment([egui::pos2(left, body.top()), egui::pos2(left, top)], stroke);
    painter.line_segment([egui::pos2(right, body.top() - lift), egui::pos2(right, top - lift)], stroke);
    painter.line_segment([egui::pos2(left, top), egui::pos2(right, top - lift)], stroke);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_mark_on_a_row_the_shader_sets_says_it_overrides() {
        let mark = RowTemplate { supplies: true, ..RowTemplate::default() };
        assert!(template_mark_hover(&mark, false).contains("leaves it unset"));
        assert!(template_mark_hover(&mark, true).contains("overrides"));
    }

    /// A lock on a row the shader backs with a function keeps a Clear: a
    /// part's deletes that function, the parameter's own row its element.
    /// Their paths end in `function/data`, which names no element, so they
    /// had none and drew read-only for good.
    #[test]
    fn a_locked_row_backed_by_a_function_keeps_its_clear() {
        let backed = |label: &str| {
            let mut row = grid_row(label, "value: 2", true);
            row.edit = Some(ShaderRowEdit {
                path: Some("parameters[3]/animated parameters[1]/function/data".to_owned()),
                current: "2".to_owned(),
                kind: ShaderRowEditKind::FunctionScalar {
                    block_path: "parameters[3]/animated parameters".to_owned(),
                    block_index: 1,
                },
            });
            row.template = Some(RowTemplate::default());
            row
        };
        let mut part = backed("base_map_scale_x");
        lock_row(&mut part, false);
        let Some(BlockOp { path, kind: BlockEdit::Delete(index) }) = part.template.and_then(|t| t.revert) else {
            panic!("the part kept no Clear");
        };
        assert_eq!((path.as_str(), index), ("parameters[3]/animated parameters", 1));

        let mut whole = backed("albedo_color");
        lock_row(&mut whole, true);
        let Some(BlockOp { path, kind: BlockEdit::Delete(index) }) = whole.template.and_then(|t| t.revert) else {
            panic!("the parameter's own row kept no Clear");
        };
        assert_eq!((path.as_str(), index), ("parameters", 3));
    }

    fn grid_row(label: &str, value: &str, overridden: bool) -> ShaderGridRow {
        ShaderGridRow {
            label: label.to_owned(),
            default_cell: None,
            value_cell: ShaderGridCell { text: value.to_owned(), color: None, value: None },
            parameter_type: None,
            is_overridden: overridden,
            function: None,
            edit: None,
            context_menu: None,
            create_anim_op: None,
            constant_function_view: None,
            template: None,
            field_reset: None,
            range_control: Default::default(),
            part: None,
        }
    }

    fn option_parameter(name: &str, kind: blam_tags::render_method::RenderMethodParameterType) -> RenderMethodOptionParameter {
        use blam_tags::render_method::{BitmapAddressMode, BitmapComparisonFunction, BitmapFilterMode};
        RenderMethodOptionParameter {
            parameter_name: name.to_owned(),
            parameter_type: Some(blam_tags::Enum::from_variant(kind)),
            source_extern: None,
            default_bitmap_path: String::new(),
            default_real_value: 0.0,
            default_int_bool_value: 0,
            flags: 0,
            default_filter_mode: blam_tags::Enum::from_variant(BitmapFilterMode::Trilinear),
            default_comparison_function: blam_tags::Enum::from_variant(BitmapComparisonFunction::Never),
            default_address_mode: blam_tags::Enum::from_variant(BitmapAddressMode::Wrap),
            default_filter_mode_index: 0,
            default_address_mode_index: 0,
            anisotropy_amount: 0,
            default_color: blam_tags::math::ArgbColor(0),
            default_bitmap_scale: 1.0,
            help_text: String::new(),
        }
    }

    /// Merges `own` and `template` rows for one parameter as a shader that
    /// has its own element `own_param` sees them.
    fn merged(
        parameter: &RenderMethodOptionParameter,
        own_param: &RenderMethodParameter,
        own: Vec<ShaderGridRow>,
        template: Vec<ShaderGridRow>,
    ) -> Vec<ShaderGridRow> {
        let tag = TagFile::new(crate::core::test_kits::definitions().join("haloreach_mcc/shader.json")).unwrap();
        let method = RenderMethod::from_tag(&tag).unwrap();
        let template_shader = ShaderTemplate { tag: TemplateTag::Open(&tag, Box::new(method)), edit_prefix: String::new() };
        let cx = ChildParameter {
            template: &template_shader,
            category: 0,
            parameter,
            own: Some(own_param),
            own_index: Some(0),
            edit_prefix: "",
        };
        merge_template_rows(own, template, &cx)
    }

    /// Tool takes nothing from a template for a plain color the shader has
    /// its own element for, so an unset part shows the option's default.
    #[test]
    fn a_color_the_shader_has_an_element_for_takes_nothing_from_the_template() {
        use blam_tags::render_method::RenderMethodParameterType as Kind;
        let parameter = option_parameter("tint", Kind::Color);
        let own_param = RenderMethodParameter { parameter_name: "tint".to_owned(), ..Default::default() };
        let rows = merged(
            &parameter,
            &own_param,
            vec![grid_row("tint", "option default", false), grid_row("tint_alpha", "0.5", true)],
            vec![grid_row("tint", "template red", true)],
        );
        let tint = rows.iter().find(|row| row.label == "tint").unwrap();
        assert_eq!(tint.value_cell.text, "option default");
        assert!(!tint.template.as_ref().is_some_and(|template| template.supplies));
    }

    /// A shader element with no bitmap builds with the template's bitmap,
    /// and an unset x wrap mode takes the template's y mode, as tool does.
    #[test]
    fn an_empty_bitmap_and_an_unset_x_wrap_show_what_the_template_supplies() {
        use blam_tags::render_method::RenderMethodParameterType as Kind;
        let parameter = option_parameter("base_map", Kind::Bitmap);
        let own_param = RenderMethodParameter { parameter_name: "base_map".to_owned(), ..Default::default() };
        let rows = merged(
            &parameter,
            &own_param,
            vec![grid_row("base_map", "option_default.bitmap", true)],
            vec![
                grid_row("base_map", "template.bitmap", true),
                ShaderGridRow { part: Some(LockedPart::AddressModeX), ..grid_row("base_map_wrap_mode_x", "clamp", true) },
                ShaderGridRow { part: Some(LockedPart::AddressModeY), ..grid_row("base_map_wrap_mode_y", "mirror", true) },
            ],
        );
        let value = |label: &str| rows.iter().find(|row| row.label == label).unwrap().value_cell.text.clone();
        assert_eq!(value("base_map"), "template.bitmap");
        assert_eq!(value("base_map_wrap_mode_x"), "mirror");
        assert_eq!(value("base_map_wrap_mode_y"), "mirror");
    }

    /// A Reach kit shader's grid, with its template read from the kit.
    fn reach_model(relative: &str) -> Option<(ShaderEditorModel, RenderMethod)> {
        let root = crate::core::test_kits::hrek_tags();
        let path = root.join(relative);
        if !path.exists() {
            eprintln!("skipping: set BLAM_TEST_HREK to the Reach kit's tags folder");
            return None;
        }
        let tag = TagFile::read(&path).unwrap();
        let method = RenderMethod::from_tag(&tag).unwrap();
        let source = TagSource::LooseFolder {
            root,
            game: Some(GameId::HaloReach),
            definitions_root: locate_definitions_root(),
        };
        let model = build_shader_editor_model(
            &tag,
            tag.header.group_tag,
            Some(&source),
            &mut RenderMethodCaches::default(),
            None,
        )
        .unwrap();
        Some((model, method))
    }

    /// One open tag, by reference.
    struct OneOpenTag(&'static str, TagFile);

    impl OpenTags for OneOpenTag {
        fn open_tag(&self, _group_tag: u32, path: &str) -> Option<&TagFile> {
            path.eq_ignore_ascii_case(self.0).then_some(&self.1)
        }
    }

    /// A template open in another tab gives its shaders its unsaved values.
    #[test]
    fn an_open_template_gives_its_unsaved_values() {
        let root = crate::core::test_kits::hrek_tags();
        let child = "objects/props/human/unsc/mobile_station_trailer/shaders/metal_tech_bits_dan_don_a.shader";
        let reference = "levels\\shared\\shaders\\shader_templates\\unsc\\t_unsc_metal_shiny";
        if !root.join(child).exists() {
            eprintln!("skipping: set BLAM_TEST_HREK to the Reach kit's tags folder");
            return;
        }
        let mut template = TagFile::read(root.join("levels/shared/shaders/shader_templates/unsc/t_unsc_metal_shiny.shader")).unwrap();
        assert_eq!(RenderMethod::from_tag(&template).unwrap().options[1], 2, "saved: detail");
        crate::core::document::apply::apply_field_edit(&mut template, "render_method/options[1]/short", "1").unwrap();
        let open = OneOpenTag(reference, template);
        let tag = TagFile::read(root.join(child)).unwrap();
        let source = TagSource::LooseFolder { root, game: Some(GameId::HaloReach), definitions_root: locate_definitions_root() };
        let build = |open: Option<&dyn OpenTags>| {
            build_shader_editor_model(&tag, tag.header.group_tag, Some(&source), &mut RenderMethodCaches::default(), open).unwrap()
        };
        assert_eq!(build(Some(&open)).categories[1].default_option, 1, "the open tab's edit");
        assert_eq!(build(None).categories[1].default_option, 2, "the file's, with no tab open");
    }

    /// A kit's open tab is found from the reference that names it, as the
    /// browser keys it, whatever letter case the reference uses.
    #[test]
    fn open_documents_are_found_by_reference() {
        let root = crate::core::test_kits::hrek_tags();
        let file = root.join("levels/shared/shaders/shader_templates/unsc/t_unsc_metal_shiny.shader");
        if !file.exists() {
            eprintln!("skipping: set BLAM_TEST_HREK to the Reach kit's tags folder");
            return;
        }
        let mut documents = HashMap::new();
        documents.insert(file_entry_key(&file), TagDocument::clean(TagFile::read(&file).unwrap()));
        let open = OpenDocuments { documents: &documents, root: &root };
        let shader = u32::from_be_bytes(*b"rmsh");
        assert!(open.open_tag(shader, "levels\\shared\\shaders\\shader_templates\\unsc\\t_unsc_metal_shiny").is_some());
        assert!(open.open_tag(shader, "LEVELS\\Shared\\shaders\\shader_templates\\unsc\\T_UNSC_METAL_SHINY").is_some(), "another letter case");
        assert!(open.open_tag(shader, "levels\\shared\\shaders\\shader_templates\\unsc\\t_unsc_metal_rough").is_none(), "not open");
    }

    fn read_reach(relative: &str) -> RenderMethod {
        let tag = TagFile::read(crate::core::test_kits::hrek_tags().join(relative)).unwrap();
        RenderMethod::from_tag(&tag).unwrap()
    }

    fn row<'a>(model: &'a ShaderEditorModel, label: &str) -> &'a ShaderGridRow {
        model
            .sections
            .iter()
            .flat_map(|section| &section.rows)
            .find(|row| row.label == label)
            .unwrap_or_else(|| panic!("no row {label}"))
    }

    /// The case reported: a shader leaving its options unset (-1) shows its
    /// template's, and the sections follow them, rather than the first option.
    #[test]
    fn an_unset_option_shows_and_builds_with_the_templates() {
        let Some((model, own)) = reach_model(
            "objects/props/human/unsc/mobile_station_trailer/shaders/metal_tech_bits_dan_don_a.shader",
        ) else {
            return;
        };
        let template = read_reach("levels/shared/shaders/shader_templates/unsc/t_unsc_metal_shiny.shader");
        assert_eq!(model.template_note, None, "the template is usable");
        let bump = &model.categories[1];
        assert_eq!(own.options[1], -1, "the shader leaves bump_mapping unset");
        assert_eq!(bump.selected, -1);
        assert_eq!(bump.default_option, template.options[1] as usize, "the template's");
        assert_ne!(bump.default_option, 0, "a case that disagrees with the first option");
        assert!(bump.template.as_ref().is_some_and(|template| template.supplies));
        let section = model.sections.iter().find(|section| section.title == "BUMP_MAPPING").unwrap();
        assert_eq!(section.option_name, bump.options[bump.default_option], "the section follows the template");
        // Its own specular_mask (2) stays its own.
        assert_eq!(model.categories[3].selected_option(), 2);

        // A parameter only the template sets shows the template's value.
        let roughness = row(&model, "roughness");
        assert!(!roughness.is_overridden);
        assert!(roughness.template.as_ref().is_some_and(|template| template.supplies));
        assert_eq!(roughness.default_cell.as_ref().map(|cell| &cell.text), Some(&roughness.value_cell.text));
        let edit = roughness.edit.as_ref().expect("an override is still offered");
        assert!(matches!(
            edit.kind,
            ShaderRowEditKind::CreateFunctionScalar { .. } | ShaderRowEditKind::CreateScalarParam { .. }
        ));
    }

    /// A template's locks: its locked categories and the parameters it locks
    /// in them draw read-only on the shaders using it.
    #[test]
    fn a_templates_locks_make_its_shaders_rows_read_only() {
        let Some((model, _)) = reach_model(
            "levels/multi/dlc/dlc_invasion/shaders/metal/dlc_clean_metal_oni_int_panel_d.shader",
        ) else {
            return;
        };
        let template = read_reach("levels/multi/dlc/dlc_invasion/shaders/metal/templates/dlc_invasion_metal_template.shader");
        let locked = |index: usize| model.categories[index].template.as_ref().is_some_and(|template| template.locked);
        assert!(locked(4) && locked(9) && locked(11), "0xA10");
        assert!(!locked(0) && !locked(10));
        let section = model.sections.iter().find(|section| section.title == "MATERIAL_MODEL").unwrap();
        let locked_rows: Vec<_> = section
            .rows
            .iter()
            .filter(|row| row.template.as_ref().is_some_and(|template| template.locked))
            .collect();
        assert!(!locked_rows.is_empty(), "the template locks parameters of material_model");
        for row in &locked_rows {
            assert!(row.edit.is_none() && row.context_menu.is_none(), "{} is read-only", row.label);
            let name = row.label.as_str();
            assert!(
                template.locked_parameters.iter().any(|locked| {
                    name.starts_with(locked.parameter_name.as_str()) && locked_part(&locked.parameter_name, row).is_some()
                }),
                "{name} is in the template's locked parameters"
            );
        }
        // Wetness is not a locked category, so its parameters stay open even
        // though the template lists some of them.
        if let Some(wetness) = model.sections.iter().find(|section| section.title == "WETNESS") {
            assert!(wetness.rows.iter().all(|row| !row.template.as_ref().is_some_and(|template| template.locked)));
        }
    }

    /// A template's own grid offers its locks, a parameter's only inside a
    /// locked category; a shader without a template shows no marks.
    #[test]
    fn a_template_offers_its_locks_and_a_plain_shader_none() {
        let Some((model, _)) = reach_model(
            "levels/multi/dlc/dlc_invasion/shaders/metal/templates/dlc_invasion_metal_template.shader",
        ) else {
            return;
        };
        let toggle = |index: usize| model.categories[index].template.as_ref().and_then(|template| template.lock_toggle.as_ref());
        assert!(toggle(4).is_some_and(|toggle| toggle.locked));
        assert!(toggle(0).is_some_and(|toggle| !toggle.locked));
        for section in &model.sections {
            let category_locked = model
                .categories
                .iter()
                .find(|category| category.name.to_ascii_uppercase() == section.title)
                .is_some_and(|category| category.template.as_ref().and_then(|template| template.lock_toggle.as_ref()).is_some_and(|toggle| toggle.locked));
            for row in &section.rows {
                let has_toggle = row.template.as_ref().is_some_and(|template| template.lock_toggle.is_some());
                assert!(!has_toggle || category_locked, "{}: a lock outside a locked category", row.label);
            }
        }
        assert!(model.template_rows.iter().any(|row| row.label == "is template"));

        let Some((plain, method)) = reach_model("objects/characters/spartans/shaders/spartan_shield_display.shader") else {
            return;
        };
        assert!(method.reference.is_none());
        assert!(plain.categories.iter().all(|category| category.template.is_none()));
        assert!(plain.sections.iter().flat_map(|section| &section.rows).all(|row| row.template.is_none()));
    }

    /// A row's lock is the part its builder marked, or the parameter's own
    /// row by name; another parameter's row or an unmarked one is none.
    #[test]
    fn rows_map_to_the_parts_a_template_locks() {
        assert_eq!(locked_part("base_map", &grid_row("base_map", "", true)), Some(None));
        let marked = ShaderGridRow { part: Some(LockedPart::FilterMode), ..grid_row("base_map_filter_mode", "", true) };
        assert_eq!(locked_part("base_map", &marked), Some(Some(LockedPart::FilterMode)));
        assert_eq!(locked_part("base_map", &grid_row("detail_map", "", true)), None, "another parameter");
        assert_eq!(locked_part("base_map", &grid_row("base_map_image_index", "", true)), None, "not a lockable part");
        for (field, part) in [
            ("bitmap filter mode", LockedPart::FilterMode),
            ("bitmap address mode x", LockedPart::AddressModeX),
            ("bitmap sharpen mode", LockedPart::SharpenMode),
            ("bitmap extern RTT mode", LockedPart::ExternMode),
        ] {
            assert_eq!(sampler_field_part(field), Some(part), "{field}");
        }
        assert_eq!(sampler_field_part("bitmap comparison function"), None);
        assert!(bitmap_sampler_override(LockedPart::SharpenMode).is_some(), "a shader can take the template's sharpen mode");
    }
}
