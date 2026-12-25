//! Classic Halo 2 shader and template model construction.

use super::*;
use crate::core::format::TagNameIndexExt as _;
use blam_sim::render_methods::render_method_definitions_halo2::{H2ShaderTemplate, H2TemplateParameter, ParameterKind};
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

pub(super) struct H2GridDefinitions {
    names: TagNameIndex,
    baseline: Option<TagFile>,
    docs: DefDocs,
}

/// Read what a Halo 2 grid takes from the bundled definitions, so that the
/// first one drawn does not have to. The bundled definition is fixed for the
/// run, so the forms share it. Worker only.
pub(super) fn h2_read_definitions() -> &'static H2GridDefinitions {
    static DEFINITIONS: std::sync::LazyLock<H2GridDefinitions> = std::sync::LazyLock::new(|| {
        let root = crate::core::bundled::definitions_root();
        H2GridDefinitions {
            names: TagNameIndex::load_game(root, GameId::Halo2).unwrap_or_default(),
            baseline: TagFile::new(root.join("halo2_mcc/shader.json")).ok(),
            docs: build_def_docs(root, GameId::Halo2, "shader"),
        }
    });
    &DEFINITIONS
}

pub(in crate::app) fn build_h2_shader_editor_model(
    tag: &TagFile,
    group_tag: u32,
    forms: &GridForms,
) -> Option<ShaderEditorModel> {
    if tag.classic_engine()? != blam_tags::tag_files::tag_files_dx9::ClassicEngine::Halo2V4 {
        return None;
    }
    if !is_h2ek_shader_family_group(group_tag) {
        return None;
    }
    build_h2_shader_grid(tag.root(), H2ShaderFields::SHADER, forms)
}

/// The grid of the Halo 2 shader whose template and parameters `fields` names on `root`:
/// a shader tag's, or the one a particle carries. Only a shader tag has the standard
/// parameters (a particle's `flags` are its own).
pub(in crate::app) fn build_h2_shader_grid(
    root: TagStruct<'_>,
    fields: H2ShaderFields,
    forms: &GridForms,
) -> Option<ShaderEditorModel> {
    let empty_names = TagNameIndex::default();
    let definitions = forms.h2_definitions();
    let names = definitions.map_or(&empty_names, |definitions| &definitions.names);
    let loaded = h2_shader_template_reference(fields, root).and_then(|path| forms.h2_template(&path));
    let template = loaded.and_then(Result::ok).map(|template| &**template);
    let mut top_rows = Vec::new();
    h2_push_direct_field_row(root, fields.template, "", names, &mut top_rows);
    if let Some(Err(why)) = loaded {
        top_rows.push(missing_form_note("shader template", why));
    }
    let mut sections = Vec::new();
    if fields.template == H2ShaderFields::SHADER.template {
        h2_push_section(
            &mut sections,
            "STANDARD_PARAMETERS",
            h2_standard_parameter_rows(root, template, names, definitions),
        );
    }
    sections.extend(h2_parameter_sections(fields, root, template, names));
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
        unused_parameters: template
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

/// The template the shader on `root` names; `None` for none, or a reference
/// that is not a shader template.
pub(super) fn h2_shader_template_reference(fields: H2ShaderFields, root: TagStruct<'_>) -> Option<String> {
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
