//! Classic Halo 2 shader and template model construction.

use super::*;
mod standard;
use standard::*;
mod template;
pub(super) use template::*;
mod postprocess;
use postprocess::*;
mod raw;
pub(in crate::app) use raw::*;
#[cfg(test)]
mod tests;

pub(in crate::app) fn build_h2ek_shader_editor_model(
    tag: &TagFile,
    entry: &TagEntry,
    names: &TagNameIndex,
    source: Option<&TagSource>,
    templates: &mut H2TemplateCache,
) -> Option<ShaderEditorModel> {
    if tag.classic_engine()? != blam_tags::classic::ClassicEngine::Halo2V4 {
        return None;
    }
    if !is_h2ek_shader_family_group(entry.group_tag) {
        return None;
    }

    let root = tag.root();
    let template_tag = h2_load_shader_template(source, root, templates);
    let template_root = template_tag.as_ref().map(|template| template.root());
    let mut top_rows = Vec::new();
    h2_push_direct_field_row(root, "template", "", names, &mut top_rows);
    let mut sections = Vec::new();
    h2_push_section(
        &mut sections,
        "STANDARD_PARAMETERS",
        h2_standard_parameter_rows(root, template_root, names),
    );
    sections.extend(h2_parameter_sections(root, template_root, names));
    h2_push_section(&mut sections, "RAW PARAMETERS", h2_raw_parameter_rows(root));

    if sections.is_empty() {
        return None;
    }

    Some(ShaderEditorModel {
        has_material_row: false,
        materials: Vec::new(),
        definition_path: String::new(),
        // Halo 2 shows its template through its own row, which already carries
        // an edit; these two belong to the Halo 3-era render_method grid.
        definition_edit_path: String::new(),
        shader_template_edit_path: String::new(),
        template_rows: Vec::new(),
        template_note: None,
        shader_template_path: None,
        categories: Vec::new(),
        unused_parameters: template_root
            .map(|template| h2_unused_parameters(root, template, names))
            .unwrap_or_default(),
        top_rows,
        sections,
        atmosphere_flags: ShaderFlagsRow {
            label: String::new(),
            path: String::new(),
            raw: 0,
            options: Vec::new(),
        },
        custom_fog_setting_index: empty_shader_grid_row(),
        sort_layer: empty_shader_grid_row(),
        has_template_marks: false,
    }
    .with_template_marks())
}

fn h2_load_shader_template(
    source: Option<&TagSource>,
    root: TagStruct<'_>,
    templates: &mut H2TemplateCache,
) -> Option<Arc<TagFile>> {
    let source = source?;
    let reference = h2_shader_template_reference(root)?;
    templates.get(source, &reference)
}

/// The `.shader_template`s the H2 shader grid has read, and the
/// `.material_shader`s the Halo 4 material grid has, by reference.
///
/// The grid model is kept per shader document revision, and each rebuild used
/// to read and parse the template off disk. An entry is reused while the
/// file's size and modified time are unchanged, so a template saved elsewhere
/// is picked up by the next rebuild (the next edit of the shader, or its
/// reopening), not on the next frame; sources that cannot change underneath
/// (caches, paks) keep theirs for the session. A failed read is cached the
/// same way, so a missing template is not retried by every rebuild, but is as
/// soon as it appears.
#[derive(Default)]
pub(in crate::app) struct H2TemplateCache {
    entries: HashMap<String, CachedTemplate>,
    #[cfg(test)]
    pub(in crate::app) loads: usize,
}

struct CachedTemplate {
    stamp: Option<(u64, std::time::SystemTime)>,
    tag: Option<Arc<TagFile>>,
}

impl H2TemplateCache {
    fn get(&mut self, source: &TagSource, reference: &str) -> Option<Arc<TagFile>> {
        self.get_tag(source, reference, "shader_template", *b"stem")
    }

    /// A tag the grid reads beside the one it edits: a Halo 2 shader's
    /// `.shader_template`, or a Halo 4 material's `.material_shader`, by
    /// reference and extension.
    pub(in crate::app) fn get_tag(
        &mut self,
        source: &TagSource,
        reference: &str,
        extension: &str,
        group: [u8; 4],
    ) -> Option<Arc<TagFile>> {
        let key = format!("{extension}|{reference}");
        let stamp = template_stamp(source, reference, extension);
        if let Some(cached) = self.entries.get(&key)
            && cached.stamp == stamp
        {
            return cached.tag.clone();
        }
        #[cfg(test)]
        {
            self.loads += 1;
        }
        let tag = load_referenced_tag_from_source(source, reference, extension, group)
            .ok()
            .map(Arc::new);
        self.entries.insert(
            key,
            CachedTemplate {
                stamp,
                tag: tag.clone(),
            },
        );
        tag
    }
}

/// Size and modified time of a loose template, the one kind of source whose
/// files can change during a session. `None` for everything else, and for a
/// loose file that is not there.
fn template_stamp(source: &TagSource, reference: &str, extension: &str) -> Option<(u64, std::time::SystemTime)> {
    let root = match source {
        TagSource::LooseFolder { root, .. } => root.clone(),
        TagSource::SingleFile { path } => blam_tags::paths::derive_tags_root(path)
            .or_else(|| path.parent().map(Path::to_path_buf))?,
        TagSource::MonolithicCache { .. } | TagSource::IoStoreContainerSet { .. } => return None,
    };
    let metadata = std::fs::metadata(resolve_tag_path(&root, reference, extension)).ok()?;
    Some((metadata.len(), metadata.modified().ok()?))
}

fn h2_shader_template_reference(root: TagStruct<'_>) -> Option<String> {
    let value = root.field("template")?.value()?;
    let TagFieldData::TagReference(reference) = value else {
        return None;
    };
    let (group_tag, path) = reference.group_tag_and_name.as_ref()?;
    if *group_tag != u32::from_be_bytes(*b"stem") || path.is_empty() {
        return None;
    }
    Some(h2_normalize_shader_template_reference(path))
}

pub(super) fn h2_normalize_shader_template_reference(path: &str) -> String {
    let mut normalized = path.trim_end_matches('\0').to_owned();
    let lower = normalized.to_ascii_lowercase();
    for suffix in [".shader_template", ".stem"] {
        if lower.ends_with(suffix) {
            normalized.truncate(normalized.len() - suffix.len());
            break;
        }
    }
    normalized
}

#[cfg(test)]
fn h2_template_parameter_rows(
    shader_root: TagStruct<'_>,
    template_root: TagStruct<'_>,
    names: &TagNameIndex,
) -> Vec<ShaderGridRow> {
    h2_template_parameter_sections(shader_root, template_root, names)
        .into_iter()
        .flat_map(|section| section.rows)
        .collect()
}

#[cfg(test)]
pub(in crate::app) fn first_halo2_byte_block_function_row(
    model: &ShaderEditorModel,
) -> Option<(Vec<u8>, String)> {
    for row in model
        .sections
        .iter()
        .flat_map(|section| section.rows.iter())
        .chain(model.top_rows.iter())
    {
        if let Some(view) = row.function.as_ref()
            && let Some(edit) = view.edit.as_ref()
                && let FunctionDataStorage::Halo2ByteBlock(path) = &edit.data {
                    return Some((view.function.to_bytes(), path.clone()));
                }
    }
    None
}

#[cfg(test)]
pub(in crate::app) fn shader_row_edit_path_and_kind(
    model: &ShaderEditorModel,
    label: &str,
) -> Option<(String, &'static str)> {
    let edit = model
        .sections
        .iter()
        .flat_map(|section| section.rows.iter())
        .chain(model.top_rows.iter())
        .find(|row| row.label == label)?
        .edit
        .as_ref()?;
    let kind = shader_row_edit_kind_name(&edit.kind);
    Some((edit.path.clone(), kind))
}

#[cfg(test)]
pub(in crate::app) fn shader_row_value_text_for_test(
    model: &ShaderEditorModel,
    label: &str,
) -> Option<String> {
    model
        .sections
        .iter()
        .flat_map(|section| section.rows.iter())
        .chain(model.top_rows.iter())
        .find(|row| row.label == label)
        .map(|row| row.value_cell.text.clone())
}

#[cfg(test)]
pub(in crate::app) fn h2_function_data_range_for_test(data: &[u8]) -> (bool, Option<f32>) {
    (
        h2_function_range_enabled(data),
        h2_function_range_value(data),
    )
}

#[cfg(test)]
pub(in crate::app) fn h2_function_data_with_range_for_test(
    data: &[u8],
    enabled: bool,
    value: Option<f32>,
) -> Vec<u8> {
    h2_function_data_with_range(data, enabled, value)
}

#[cfg(test)]
fn shader_row_edit_kind_name(kind: &ShaderRowEditKind) -> &'static str {
    match kind {
        ShaderRowEditKind::Scalar => "scalar",
        ShaderRowEditKind::Int => "int",
        ShaderRowEditKind::StringId => "string_id",
        ShaderRowEditKind::BitmapRef { .. } => "bitmap_ref",
        ShaderRowEditKind::ShaderTemplateRef => "shader_template_ref",
        ShaderRowEditKind::StructuralRef { .. } => "structural_ref",
        ShaderRowEditKind::Bool { .. } => "bool",
        ShaderRowEditKind::Enum(_) => "enum",
        ShaderRowEditKind::Flags(_) => "flags",
        ShaderRowEditKind::FunctionScalar { .. } => "function_scalar",
        ShaderRowEditKind::FunctionColor { .. } => "function_color",
        ShaderRowEditKind::ColorField { .. } => "color",
        ShaderRowEditKind::CreateFunctionColor { .. } => "create_function_color",
        ShaderRowEditKind::CreateFunctionScalar { .. } => "create_function_scalar",
        ShaderRowEditKind::H2FunctionScalar { .. } => "h2_function_scalar",
        ShaderRowEditKind::H2CreateFunctionScalar { .. } => "h2_create_function_scalar",
        ShaderRowEditKind::H2FunctionColor { .. } => "h2_function_color",
        ShaderRowEditKind::H2CreateFunctionColor { .. } => "h2_create_function_color",
        ShaderRowEditKind::CreateScalarParam { .. } => "create_scalar_param",
        ShaderRowEditKind::H2CreateTemplateValue { .. } => "h2_create_template_value",
        ShaderRowEditKind::H2CreateTemplateColor { .. } => "h2_create_template_color",
        ShaderRowEditKind::CreateFromAction(_) => "create_from_action",
    }
}

#[cfg(test)]
pub(in crate::app) fn h2_template_row_labels_for_test(
    shader: &TagFile,
    template: &TagFile,
) -> Vec<String> {
    h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default())
        .into_iter()
        .map(|row| row.label)
        .collect()
}

#[cfg(test)]
pub(in crate::app) fn h2_template_row_edit_kind_for_test(
    shader: &TagFile,
    template: &TagFile,
    label: &str,
) -> Option<&'static str> {
    let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    let edit = rows.iter().find(|row| row.label == label)?.edit.as_ref()?;
    Some(shader_row_edit_kind_name(&edit.kind))
}

#[cfg(test)]
pub(in crate::app) fn h2_template_row_value_text_for_test(
    shader: &TagFile,
    template: &TagFile,
    label: &str,
) -> Option<String> {
    let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    rows.into_iter()
        .find(|row| row.label == label)
        .map(|row| row.value_cell.text)
}

/// What a row's override would parse out of its `current` text -- the one thing
/// `push_shader_override_create` reads for a template colour or value.
#[cfg(test)]
pub(in crate::app) fn h2_template_row_edit_current_for_test(
    shader: &TagFile,
    template: &TagFile,
    label: &str,
) -> Option<String> {
    let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    rows.into_iter()
        .find(|row| row.label == label)?
        .edit
        .map(|edit| edit.current)
}

#[cfg(test)]
pub(in crate::app) fn h2_template_row_value_color_for_test(
    shader: &TagFile,
    template: &TagFile,
    label: &str,
) -> Option<(u8, u8, u8, u8)> {
    let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    rows.into_iter()
        .find(|row| row.label == label)
        .and_then(|row| row.value_cell.color)
        .map(|color| {
            let color = color.color32();
            (color.r(), color.g(), color.b(), color.a())
        })
}

#[cfg(test)]
pub(in crate::app) fn h2_template_row_function_data_path_for_test(
    shader: &TagFile,
    template: &TagFile,
    label: &str,
) -> Option<String> {
    let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    let row = rows.into_iter().find(|row| row.label == label)?;
    let view = row
        .function
        .as_ref()
        .or(row.constant_function_view.as_ref())?;
    let edit = view.edit.as_ref()?;
    let FunctionDataStorage::Halo2ByteBlock(path) = &edit.data else {
        return None;
    };
    Some(path.clone())
}

#[cfg(test)]
pub(in crate::app) fn h2_shader_template_reference_for_test(tag: &TagFile) -> Option<String> {
    h2_shader_template_reference(tag.root())
}

#[cfg(test)]
pub(in crate::app) struct H2FunctionEditSummary {
    pub(in crate::app) bytes: Vec<u8>,
    pub(in crate::app) output_index: Option<i32>,
    pub(in crate::app) input_name: String,
    pub(in crate::app) range_name: String,
    pub(in crate::app) time_period: f32,
    pub(in crate::app) data_path: String,
    pub(in crate::app) parameter_type_path: String,
    pub(in crate::app) input_name_path: String,
    pub(in crate::app) range_name_path: String,
    pub(in crate::app) time_period_path: String,
}

#[cfg(test)]
pub(in crate::app) fn first_h2_function_edit_summary(
    model: &ShaderEditorModel,
) -> Option<H2FunctionEditSummary> {
    for row in model
        .sections
        .iter()
        .flat_map(|section| section.rows.iter())
        .chain(model.top_rows.iter())
    {
        let Some(view) = row.function.as_ref() else {
            continue;
        };
        let Some(edit) = view.edit.as_ref() else {
            continue;
        };
        let FunctionDataStorage::Halo2ByteBlock(data_path) = &edit.data else {
            continue;
        };
        return Some(H2FunctionEditSummary {
            bytes: view.function.to_bytes(),
            output_index: view.output_index,
            input_name: view.input_name.clone(),
            range_name: view.range_name.clone(),
            time_period: view.time_period_in_seconds,
            data_path: data_path.clone(),
            parameter_type_path: edit.parameter_type.clone(),
            input_name_path: edit.input_name.clone(),
            range_name_path: edit.range_name.clone(),
            time_period_path: edit.time_period.clone(),
        });
    }
    None
}
