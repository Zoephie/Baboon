//! Classic Halo 2 shader and template model construction.

use super::*;
mod standard;
use standard::*;
mod template;
pub(super) use template::*;
mod raw;
pub(in crate::app) use raw::*;
#[cfg(test)]
mod tests;

/// Where a Halo 2 shader's template reference and parameters block live: a shader tag's
/// own `template` and `parameters`, or the `shader template` and `shader parameters` a
/// particle carries for the shader it draws with. Both sit on the tag's root.
#[derive(Clone, Copy)]
pub(in crate::app) struct H2ShaderFields {
    pub(in crate::app) template: &'static str,
    pub(in crate::app) parameters: &'static str,
}

impl H2ShaderFields {
    pub(in crate::app) const SHADER: Self = Self { template: "template", parameters: "parameters" };
    pub(in crate::app) const PARTICLE: Self = Self { template: "shader template", parameters: "shader parameters" };
}

pub(in crate::app) fn build_h2ek_shader_editor_model(
    tag: &TagFile,
    entry: &TagEntry,
    names: &TagNameIndex,
    source: Option<&TagSource>,
    templates: &mut H2TemplateCache,
) -> Option<ShaderEditorModel> {
    if tag.classic_engine()? != blam_tags::tag_files::tag_files_dx9::ClassicEngine::Halo2V4 {
        return None;
    }
    if !is_h2ek_shader_family_group(entry.group_tag) {
        return None;
    }
    build_h2_shader_grid(tag.root(), H2ShaderFields::SHADER, names, source, templates)
}

/// The grid of the Halo 2 shader whose template and parameters `fields` names on `root`:
/// a shader tag's, or the one a particle carries. Only a shader tag has the standard
/// parameters (a particle's `flags` are its own).
pub(in crate::app) fn build_h2_shader_grid(
    root: TagStruct<'_>,
    fields: H2ShaderFields,
    names: &TagNameIndex,
    source: Option<&TagSource>,
    templates: &mut H2TemplateCache,
) -> Option<ShaderEditorModel> {
    let template_tag = h2_load_shader_template(fields, source, root, templates);
    let template_root = template_tag.as_ref().map(|template| template.root());
    let mut top_rows = Vec::new();
    h2_push_direct_field_row(root, fields.template, "", names, &mut top_rows);
    let mut sections = Vec::new();
    if fields.template == H2ShaderFields::SHADER.template {
        h2_push_section(
            &mut sections,
            "STANDARD_PARAMETERS",
            h2_standard_parameter_rows(root, template_root, names),
        );
    }
    sections.extend(h2_parameter_sections(fields, root, template_root, names));
    h2_push_section(&mut sections, "RAW PARAMETERS", h2_raw_parameter_rows(fields, root));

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
            .map(|template| h2_unused_parameters(fields, root, template, names))
            .unwrap_or_default(),
        top_rows,
        sections,
        atmosphere_flags: ShaderFlagsRow {
            label: String::new(),
            path: String::new(),
            find_path: String::new(),
            raw: 0,
            options: Vec::new(),
        },
        custom_fog_setting_index: empty_shader_grid_row(),
        sort_layer: empty_shader_grid_row(),
        has_template_marks: false,
        header: ShaderHeaderRows::default(),
    }
    .with_template_marks())
}

fn h2_load_shader_template(
    fields: H2ShaderFields,
    source: Option<&TagSource>,
    root: TagStruct<'_>,
    templates: &mut H2TemplateCache,
) -> Option<Arc<TagFile>> {
    let source = source?;
    let reference = h2_shader_template_reference(fields, root)?;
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

fn h2_shader_template_reference(fields: H2ShaderFields, root: TagStruct<'_>) -> Option<String> {
    let value = root.field(fields.template)?.value()?;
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
