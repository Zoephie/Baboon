use super::*;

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

fn first_halo2_byte_block_function_row(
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

fn shader_row_edit_path_and_kind(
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

fn shader_row_value_text_for_test(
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

fn h2_function_data_range_for_test(data: &[u8]) -> (bool, Option<f32>) {
    (
        h2_function_range_enabled(data),
        h2_function_range_value(data),
    )
}

fn h2_function_data_with_range_for_test(
    data: &[u8],
    enabled: bool,
    value: Option<f32>,
) -> Vec<u8> {
    h2_function_data_with_range(data, enabled, value)
}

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

fn h2_template_row_labels_for_test(
    shader: &TagFile,
    template: &TagFile,
) -> Vec<String> {
    h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default())
        .into_iter()
        .map(|row| row.label)
        .collect()
}

fn h2_template_row_edit_kind_for_test(
    shader: &TagFile,
    template: &TagFile,
    label: &str,
) -> Option<&'static str> {
    let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    let edit = rows.iter().find(|row| row.label == label)?.edit.as_ref()?;
    Some(shader_row_edit_kind_name(&edit.kind))
}

fn h2_template_row_value_text_for_test(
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
fn h2_template_row_edit_current_for_test(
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

fn h2_template_row_value_color_for_test(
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

fn h2_template_row_function_data_path_for_test(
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

fn h2_shader_template_reference_for_test(tag: &TagFile) -> Option<String> {
    h2_shader_template_reference(tag.root())
}

struct H2FunctionEditSummary {
    bytes: Vec<u8>,
    output_index: Option<i32>,
    input_name: String,
    range_name: String,
    time_period: f32,
    data_path: String,
    parameter_type_path: String,
    input_name_path: String,
    range_name_path: String,
    time_period_path: String,
}

fn first_h2_function_edit_summary(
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


#[test]
fn h2_shader_gauge_color_uses_primary_charged_as_range_input() {
    let root = crate::core::test_kits::h2ek_tags();
    let path =
        root.join("objects/weapons/pistol/plasma_pistol/shaders/plasma_pistol_gauge.shader");
    if !path.exists() {
        eprintln!("skipping: {} not found", path.display());
        return;
    }
    let definitions = locate_definitions_root();
    let mut tag = crate::core::source::read_tag_at_path(
        &path,
        Some(GameId::Halo2),
        Some(&definitions),
        u32::from_be_bytes(*b"shad"),
    )
    .unwrap();
    // The installed kit may leave this name unset. Seed the regression's
    // input in memory so it tests the reader rather than one kit revision.
    let parameter = tag.root().field_path("parameters").unwrap().as_block().unwrap()
        .iter().position(|parameter| parameter.read_string_id("name").as_deref() == Some("meter_on_color"))
        .expect("the gauge shader has a meter_on_color parameter");
    crate::core::document::apply::apply_field_edit(
        &mut tag,
        &format!("parameters[{parameter}]/animation properties[0]/range name"),
        "primary_charged",
    ).unwrap();
    let source = TagSource::LooseFolder {
        root,
        game: Some(GameId::Halo2),
        definitions_root: definitions,
    };
    let model = build_h2ek_shader_editor_model(
        &tag,
        &h2_shader_entry(u32::from_be_bytes(*b"shad")),
        &TagNameIndex::default(),
        Some(&source),
        &mut H2TemplateCache::default(),
    )
    .unwrap();
    let row = model
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.label == "meter_on_color")
        .unwrap();
    let view = row
        .function
        .as_ref()
        .or(row.constant_function_view.as_ref())
        .unwrap();
    let range_path = &view.edit.as_ref().unwrap().range_name;
    assert_eq!(view.range_name, "primary_charged");
    assert!(range_path.ends_with("/range name"));
    assert_eq!(
        tag.root()
            .descend(range_path.rsplit_once('/').unwrap().0)
            .unwrap()
            .read_string_id("range name")
            .as_deref(),
        Some("primary_charged")
    );
}
use crate::app::editor::{
    H2TemplateCache, build_h2ek_shader_editor_model, extract_constant_color,
    h2_constant_color_function_data, h2_constant_scalar_function_data, h2_tag_function,
    halo2_function_bytes_from_struct,
};
use crate::core::document::apply::{
    apply_field_edit, apply_one_block_op, apply_one_h2_shader_param_op,
    replace_halo2_function_byte_block,
};

#[test]
fn an_unnamed_parameters_animation_row_is_labelled_with_its_own_index() {
    let mut tag = TagFile::new(test_definition_path("halo2_mcc/shader.json")).unwrap();
    for path in ["parameters", "parameters", "parameters", "parameters", "parameters[3]/animation properties"] {
        apply_one_block_op(&mut tag, &BlockOp { path: path.to_owned(), kind: BlockOpKind::Add }).unwrap();
    }
    let parameter = tag.root().descend("parameters[3]").unwrap();
    let animation = tag.root().descend("parameters[3]/animation properties[0]").unwrap();
    assert!(super::h2_animation_row_label(parameter, 3, animation).starts_with("parameter_3"));
}

#[test]
fn halo2_function_byte_block_replacement_roundtrips_bytes() {
    let mut tag = TagFile::new(test_definition_path("halo2_mcc/shader.json")).unwrap();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters[0]/animation properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    let bytes = h2_constant_scalar_function_data(-0.25, None);

    seed_halo2_function_byte_block_for_test(
        &mut tag,
        "parameters[0]/animation properties[0]/function/data",
        &bytes,
    );

    let mapping = tag
        .root()
        .descend("parameters[0]/animation properties[0]/function")
        .unwrap();
    assert_eq!(halo2_function_bytes_from_struct(mapping).unwrap(), bytes);
    let function = h2_tag_function(&bytes).unwrap();
    let reparsed =
        h2_tag_function(&halo2_function_bytes_from_struct(mapping).unwrap()).unwrap();
    assert_eq!(reparsed.to_bytes(), function.to_bytes());
}

#[test]
fn classic_halo2_shader_model_exposes_byte_block_function_row() {
    let mut tag = TagFile::new(test_definition_path("halo2_mcc/shader.json")).unwrap();
    tag.container = blam_tags::file::TagContainer::Classic {
        engine: blam_tags::classic::ClassicEngine::Halo2V4,
        header: vec![0; 64],
    };
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters[0]/animation properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    let bytes = h2_constant_scalar_function_data(0.75, None);
    seed_halo2_function_byte_block_for_test(
        &mut tag,
        "parameters[0]/animation properties[0]/function/data",
        &bytes,
    );

    let entry = h2_shader_entry(u32::from_be_bytes(*b"shad"));
    let model = build_h2ek_shader_editor_model(
        &tag,
        &entry,
        &TagNameIndex::default(),
        None,
        &mut H2TemplateCache::default(),
    )
    .unwrap();
    let (function_bytes, path) = first_halo2_byte_block_function_row(&model).unwrap();

    assert_eq!(function_bytes, bytes);
    assert_eq!(path, "parameters[0]/animation properties[0]/function/data");
}

#[test]
fn h2ek_shader_model_routes_only_classic_halo2_shader_family() {
    let entry = h2_shader_entry(u32::from_be_bytes(*b"shad"));
    let mut classic = TagFile::new(test_definition_path("halo2_mcc/shader.json")).unwrap();
    classic.container = blam_tags::file::TagContainer::Classic {
        engine: blam_tags::classic::ClassicEngine::Halo2V4,
        header: vec![0; 64],
    };
    assert!(
        build_h2ek_shader_editor_model(
            &classic,
            &entry,
            &TagNameIndex::default(),
            None,
            &mut H2TemplateCache::default()
        )
        .is_some()
    );

    let mcc = TagFile::new(test_definition_path("halo2_mcc/shader.json")).unwrap();
    assert!(
        build_h2ek_shader_editor_model(
            &mcc,
            &entry,
            &TagNameIndex::default(),
            None,
            &mut H2TemplateCache::default()
        )
        .is_none()
    );

    let non_shader = classic;
    let non_shader_entry = h2_shader_entry(u32::from_be_bytes(*b"bitm"));
    assert!(
        build_h2ek_shader_editor_model(
            &non_shader,
            &non_shader_entry,
            &TagNameIndex::default(),
            None,
            &mut H2TemplateCache::default(),
        )
        .is_none()
    );
}

#[test]
fn h2ek_shader_model_exposes_schema_backed_value_rows() {
    let mut tag = h2_classic_shader_tag();
    apply_field_edit(
        &mut tag,
        "template",
        "stem:shaders/shader_templates/transparent/plasma_mask_offset",
    )
    .unwrap();
    apply_field_edit(&mut tag, "material name", "test_material").unwrap();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut tag, "parameters[0]/name", "diffuse_map").unwrap();
    apply_field_edit(&mut tag, "parameters[0]/type", "1").unwrap();
    apply_field_edit(&mut tag, "parameters[0]/const value", "0.5").unwrap();

    let model = build_h2ek_shader_editor_model(
        &tag,
        &h2_shader_entry(u32::from_be_bytes(*b"shad")),
        &TagNameIndex::default(),
        None,
        &mut H2TemplateCache::default(),
    )
    .unwrap();

    let material_name = shader_row_edit_path_and_kind(&model, "material_name").unwrap();
    assert_eq!(material_name, ("material name".to_owned(), "string_id"));

    let template = shader_row_edit_path_and_kind(&model, "template").unwrap();
    assert_eq!(template, ("template".to_owned(), "shader_template_ref"));
    assert_eq!(model.top_rows[0].label, "template");
    assert!(
        model
            .sections
            .iter()
            .all(|section| section.rows.iter().all(|row| row.label != "template"))
    );

    let const_value = shader_row_edit_path_and_kind(&model, "diffuse_map").unwrap();
    assert_eq!(
        const_value,
        ("parameters[0]/const value".to_owned(), "scalar")
    );
}

#[test]
fn h2ek_shader_standard_rows_use_guerilla_widgets() {
    let mut tag = h2_classic_shader_tag();
    apply_field_edit(&mut tag, "flags", "5").unwrap();
    apply_field_edit(&mut tag, "specular type", "1").unwrap();
    apply_field_edit(&mut tag, "lightmap type", "2").unwrap();
    apply_field_edit(&mut tag, "shader LOD bias", "1").unwrap();

    let model = build_h2ek_shader_editor_model(
        &tag,
        &h2_shader_entry(u32::from_be_bytes(*b"shad")),
        &TagNameIndex::default(),
        None,
        &mut H2TemplateCache::default(),
    )
    .unwrap();

    assert_eq!(
        shader_row_edit_path_and_kind(&model, "flags"),
        Some(("flags".to_owned(), "flags"))
    );
    assert_eq!(
        shader_row_edit_path_and_kind(&model, "dynamic_light_specular_type"),
        Some(("specular type".to_owned(), "enum"))
    );
    // The schema's own names, not a hand-written list.
    assert_eq!(
        shader_row_value_text_for_test(&model, "dynamic_light_specular_type").as_deref(),
        Some("default")
    );
    assert_eq!(
        shader_row_value_text_for_test(&model, "lightmap_type").as_deref(),
        Some("dull specular")
    );
    assert_eq!(
        shader_row_value_text_for_test(&model, "shader_lod_bias").as_deref(),
        Some("4 times size")
    );
    let standard = model
        .sections
        .iter()
        .find(|section| section.title == "STANDARD_PARAMETERS")
        .unwrap();
    let specular = standard
        .rows
        .iter()
        .find(|row| row.label == "dynamic_light_specular_type")
        .unwrap();
    assert_eq!(specular.default_cell.as_ref().unwrap().text, "none");
    let lightmap = standard
        .rows
        .iter()
        .find(|row| row.label == "lightmap_type")
        .unwrap();
    assert_eq!(lightmap.default_cell.as_ref().unwrap().text, "diffuse");
}

/// A specular type the old hand-written list lacked (`shiny`, 3) shows
/// by name and is on offer.
#[test]
fn h2ek_shader_standard_enums_offer_every_schema_option() {
    let mut tag = h2_classic_shader_tag();
    apply_field_edit(&mut tag, "specular type", "3").unwrap();
    let model = build_h2ek_shader_editor_model(
        &tag,
        &h2_shader_entry(u32::from_be_bytes(*b"shad")),
        &TagNameIndex::default(),
        None,
        &mut H2TemplateCache::default(),
    )
    .unwrap();
    assert_eq!(
        shader_row_value_text_for_test(&model, "dynamic_light_specular_type").as_deref(),
        Some("shiny")
    );
    let row = model
        .sections
        .iter()
        .flat_map(|section| section.rows.iter())
        .find(|row| row.label == "dynamic_light_specular_type")
        .unwrap();
    let Some(ShaderRowEditKind::Enum(options)) = row.edit.as_ref().map(|edit| &edit.kind) else {
        panic!("an enum row");
    };
    assert_eq!(options, &["none", "default", "dull", "shiny"]);
}

#[test]
fn h2ek_shader_range_flag_updates_same_length_function_data() {
    let mut data = vec![0; 28];
    data[0] = 1;
    data[4..8].copy_from_slice(&1.0f32.to_le_bytes());
    data[8..12].copy_from_slice(&1.0f32.to_le_bytes());

    let ranged = h2_function_data_with_range_for_test(&data, true, Some(2.5));
    assert_eq!(ranged.len(), data.len());
    assert_eq!(h2_function_data_range_for_test(&ranged), (true, Some(2.5)));
    assert_eq!(ranged[4..8], data[4..8], "the range minimum is left alone");

    let unranged = h2_function_data_with_range_for_test(&ranged, false, None);
    assert_eq!(unranged.len(), data.len());
    assert!(!h2_function_data_range_for_test(&unranged).0);
}

/// A color function's bytes 4-19 are its color slots, not a range: a range
/// edit wrote its value over color slot 1 and set the range flag on a function
/// that has none. It now leaves a color function alone.
#[test]
fn h2ek_shader_range_edit_leaves_a_color_function_alone() {
    let mut data = vec![0; 28];
    data[0] = 1;
    data[1] = 2 << 4;
    data[4..8].copy_from_slice(&0xFF11_2233u32.to_le_bytes());
    data[8..12].copy_from_slice(&0xFF44_5566u32.to_le_bytes());

    assert_eq!(
        h2_function_data_with_range_for_test(&data, true, Some(2.5)),
        data
    );
}

#[test]
fn h2ek_shader_template_reference_accepts_h2ek_extension_path() {
    let mut tag = h2_classic_shader_tag();
    apply_field_edit(
        &mut tag,
        "template",
        "stem:shaders\\shader_templates\\transparent\\plasma_mask_offset.shader_template",
    )
    .unwrap();

    assert_eq!(
        h2_shader_template_reference_for_test(&tag).as_deref(),
        Some("shaders\\shader_templates\\transparent\\plasma_mask_offset")
    );
}

/// `value properties` are the shader's six fixed lightmap properties
/// (emissive power, resolution scale, ...), not one slot per template
/// parameter, so a template's scalar rows must neither show nor edit them.
#[test]
fn h2ek_shader_keeps_template_categories_and_leaves_lightmap_properties_alone() {
    let mut shader = h2_classic_shader_tag();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "postprocess definition".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    let categories = [
        "bump_mapping",
        "texture",
        "self_illumination",
        "environment_mapping",
        "light_response",
        "ambient_occlusion",
    ];
    for (index, category) in categories.iter().enumerate() {
        for (tag, path) in [
            (&mut template, "categories".to_owned()),
            (
                &mut shader,
                "postprocess definition[0]/value properties".to_owned(),
            ),
        ] {
            apply_one_block_op(
                tag,
                &BlockOp {
                    path,
                    kind: BlockOpKind::Add,
                },
            )
            .unwrap();
        }
        apply_field_edit(
            &mut template,
            &format!("categories[{index}]/name"),
            category,
        )
        .unwrap();
        let parameters = format!("categories[{index}]/parameters");
        apply_one_block_op(
            &mut template,
            &BlockOp {
                path: parameters.clone(),
                kind: BlockOpKind::Add,
            },
        )
        .unwrap();
        apply_field_edit(&mut template, &format!("{parameters}[0]/name"), category).unwrap();
        apply_field_edit(&mut template, &format!("{parameters}[0]/type"), "1").unwrap();
        apply_field_edit(
            &mut shader,
            &format!("postprocess definition[0]/value properties[{index}]/value"),
            &(index + 1).to_string(),
        )
        .unwrap();
    }
    let sections = h2_parameter_sections(
        shader.root(),
        Some(template.root()),
        &TagNameIndex::default(),
    );
    assert_eq!(sections.len(), categories.len());
    for (index, (section, category)) in sections.iter().zip(categories).enumerate() {
        assert_eq!(
            section.title,
            category.replace('_', " ").to_ascii_uppercase()
        );
        assert_eq!(section.rows.len(), 1);
        assert_eq!(section.rows[0].label, category);
        if let Some(edit) = section.rows[0].edit.as_ref() {
            assert!(
                !edit.path.contains("value properties"),
                "row {index} edits a lightmap property: {}",
                edit.path
            );
        }
        assert_ne!(
            section.rows[0].value_cell.text.trim().parse::<f32>().ok(),
            Some((index + 1) as f32),
            "row {index} shows the lightmap property's value"
        );
    }
}

/// A second parameter with the name of one the template uses is shown
/// by no row (they read the first), so it is listed as unused, with the
/// delete of its own element.
#[test]
fn a_second_h2_parameter_of_a_template_name_is_listed_as_unused() {
    let mut shader = h2_classic_shader_tag();
    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    for index in 0..2 {
        apply_one_block_op(&mut shader, &BlockOp { path: "parameters".to_owned(), kind: BlockOpKind::Add }).unwrap();
        apply_field_edit(&mut shader, &format!("parameters[{index}]/name"), "keep_me").unwrap();
    }
    apply_one_block_op(&mut template, &BlockOp { path: "categories".to_owned(), kind: BlockOpKind::Add }).unwrap();
    apply_one_block_op(&mut template, &BlockOp { path: "categories[0]/parameters".to_owned(), kind: BlockOpKind::Add }).unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/name", "keep_me").unwrap();
    let unused = h2_unused_parameters(shader.root(), template.root(), &TagNameIndex::default());
    assert_eq!(unused.len(), 1);
    assert!(matches!(unused[0].delete.kind, BlockOpKind::Delete(1)));
}

/// `runtime properties` is filled in by the tool: its rows show the
/// values, with no edit that a later tool pass would overwrite.
#[test]
fn h2_runtime_property_rows_are_read_only() {
    let mut shader = h2_classic_shader_tag();
    apply_one_block_op(&mut shader, &BlockOp { path: "runtime properties".to_owned(), kind: BlockOpKind::Add }).unwrap();
    let rows = h2_standard_parameter_rows(shader.root(), None, &TagNameIndex::default());
    let runtime: Vec<&ShaderGridRow> = rows
        .iter()
        .filter(|row| row.label.contains("emissive") || row.label.contains("half life"))
        .collect();
    assert!(!runtime.is_empty(), "the runtime properties have rows");
    let editable: Vec<&str> =
        runtime.iter().filter(|row| row.edit.is_some()).map(|row| row.label.as_str()).collect();
    assert!(editable.is_empty(), "runtime property rows are editable: {editable:?}");
    assert!(
        rows.iter().any(|row| row.label == "lightmap_type" && row.edit.is_some()),
        "a field the author sets stays editable"
    );
}

#[test]
fn h2_unused_parameter_preserves_its_value_until_explicitly_cleared() {
    let mut shader = h2_classic_shader_tag();
    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    for (index, name) in ["keep_me", "unused_value"].iter().enumerate() {
        apply_one_block_op(
            &mut shader,
            &BlockOp {
                path: "parameters".to_owned(),
                kind: BlockOpKind::Add,
            },
        )
        .unwrap();
        apply_field_edit(&mut shader, &format!("parameters[{index}]/name"), name).unwrap();
        apply_field_edit(&mut shader, &format!("parameters[{index}]/type"), "1").unwrap();
        apply_field_edit(
            &mut shader,
            &format!("parameters[{index}]/const value"),
            "7.5",
        )
        .unwrap();
    }
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories[0]/parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/name", "keep_me").unwrap();
    let unused = h2_unused_parameters(shader.root(), template.root(), &TagNameIndex::default());
    assert_eq!(unused.len(), 1);
    assert_eq!(unused[0].rows[0].label, "unused_value");
    assert_eq!(
        unused[0].rows[0]
            .edit
            .as_ref()
            .unwrap()
            .current
            .parse::<f32>()
            .unwrap(),
        7.5
    );
    assert_h2_write_atomic_verifies(&shader, "h2_unused_parameter");
    apply_one_block_op(&mut shader, &unused[0].delete).unwrap();
    assert!(
        h2_unused_parameters(shader.root(), template.root(), &TagNameIndex::default())
            .is_empty()
    );
    let parameters = shader
        .root()
        .field("parameters")
        .unwrap()
        .as_block()
        .unwrap();
    assert_eq!(parameters.len(), 1);
    assert_eq!(
        parameters
            .element(0)
            .unwrap()
            .read_string_id("name")
            .as_deref(),
        Some("keep_me")
    );
}

#[test]
fn h2ek_shader_missing_template_falls_back_but_empty_template_marks_parameters_unused() {
    let mut shader = h2_classic_shader_tag();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut shader, "parameters[0]/name", "brightness").unwrap();
    apply_field_edit(&mut shader, "parameters[0]/type", "1").unwrap();
    let template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    let sections = h2_parameter_sections(shader.root(), None, &TagNameIndex::default());
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].rows[0].label, "brightness");
    assert!(
        h2_parameter_sections(
            shader.root(),
            Some(template.root()),
            &TagNameIndex::default()
        )
        .is_empty()
    );
    assert_eq!(
        h2_unused_parameters(shader.root(), template.root(), &TagNameIndex::default()).len(),
        1
    );
}

#[test]
fn h2ek_shader_template_rows_drive_visible_parameters() {
    let mut shader = h2_classic_shader_tag();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut shader, "parameters[0]/name", "self_illum_color").unwrap();
    apply_field_edit(&mut shader, "parameters[0]/type", "2").unwrap();

    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/name", "transparent").unwrap();
    for index in 0..2 {
        apply_one_block_op(
            &mut template,
            &BlockOp {
                path: "categories[0]/parameters".to_owned(),
                kind: BlockOpKind::Add,
            },
        )
        .unwrap();
        let parameter_path = format!("categories[0]/parameters[{index}]");
        let name = if index == 0 {
            "noise_map1"
        } else {
            "plasma_mask"
        };
        apply_field_edit(&mut template, &format!("{parameter_path}/name"), name).unwrap();
        apply_field_edit(&mut template, &format!("{parameter_path}/type"), "0").unwrap();
    }
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/bitmap animation flags",
        "6",
    )
    .unwrap();

    let labels = h2_template_row_labels_for_test(&shader, &template);

    for expected in [
        "noise_map1",
        "noise_map1_scale_x",
        "noise_map1_scale_y",
        "noise_map1_translation_x",
        "noise_map1_translation_y",
        "plasma_mask",
    ] {
        assert!(
            labels.iter().any(|label| label == expected),
            "missing {expected} in {labels:?}"
        );
    }
    assert!(!labels.iter().any(|label| label == "self_illum_color"));
}

#[test]
fn h2ek_shader_3d_bitmap_template_rows_include_z_transform() {
    let shader = h2_classic_shader_tag();
    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/name", "transparent").unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories[0]/parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/name", "noyze0").unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/type", "0").unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/bitmap type",
        "3D",
    )
    .unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/bitmap animation flags",
        "5",
    )
    .unwrap();

    let labels = h2_template_row_labels_for_test(&shader, &template);

    for expected in [
        "noyze0",
        "noyze0_scale",
        "noyze0_translation_x",
        "noyze0_translation_y",
        "noyze0_translation_z",
    ] {
        assert!(
            labels.iter().any(|label| label == expected),
            "missing {expected} in {labels:?}"
        );
    }
}

#[test]
fn h2ek_shader_missing_function_rows_are_numeric_create_fields() {
    let shader = h2_classic_shader_tag();
    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/name", "transparent").unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories[0]/parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/name", "noyze0").unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/type", "0").unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/bitmap animation flags",
        "5",
    )
    .unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/bitmap scale",
        "7.5",
    )
    .unwrap();

    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "noyze0_scale"),
        Some("h2_create_function_scalar")
    );
    assert_eq!(
        h2_template_row_value_text_for_test(&shader, &template, "noyze0_scale").as_deref(),
        Some("value: 7.5")
    );
    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "noyze0_translation_x"),
        Some("h2_create_function_scalar")
    );
    assert_eq!(
        h2_template_row_value_text_for_test(&shader, &template, "noyze0_translation_x")
            .as_deref(),
        Some("value: 0.0")
    );
}

/// A pasted function creates its Halo 2 animation property with the
/// copied input, range and time period, whichever name the layout gives
/// the time field.
#[test]
fn a_pasted_h2_function_is_created_with_its_input_range_and_time_period() {
    let mut shader = h2_classic_shader_tag();
    let field = |field: &str, input: &str| ShaderParamInitialField {
        field: field.to_owned(),
        input: input.to_owned(),
    };
    apply_one_h2_shader_param_op(
        &mut shader,
        &H2ShaderParamOp::EnsureAnimationProperty {
            parameters_block_path: "parameters".to_owned(),
            parameter_name: "noyze0".to_owned(),
            parameter_type_index: 0,
            animation_type_index: 0,
            initial_function_data: h2_constant_scalar_function_data(7.5, None),
            wrapper_fields: vec![
                field("input name", "time"),
                field("range name", "flicker"),
                field("time period", "2.5"),
            ],
        },
    Some(crate::core::game::GameId::Halo2))
    .unwrap();
    let root = shader.root();
    let property = root.descend("parameters[0]/animation properties[0]").unwrap();
    assert_eq!(property.read_string_id("input name").as_deref(), Some("time"));
    assert_eq!(property.read_string_id("range name").as_deref(), Some("flicker"));
    let period = property
        .read_real("time period")
        .or_else(|| property.read_real("time period in seconds"));
    assert_eq!(period, Some(2.5));
}

#[test]
fn h2ek_shader_existing_constant_function_rows_stay_numeric() {
    let mut shader = h2_classic_shader_tag();
    apply_one_h2_shader_param_op(
        &mut shader,
        &H2ShaderParamOp::EnsureAnimationProperty {
            parameters_block_path: "parameters".to_owned(),
            parameter_name: "noyze0".to_owned(),
            parameter_type_index: 0,
            animation_type_index: 0,
            initial_function_data: h2_constant_scalar_function_data(7.5, None),
            wrapper_fields: Vec::new(),
        },
    Some(crate::core::game::GameId::Halo2))
    .unwrap();
    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/name", "transparent").unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories[0]/parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/name", "noyze0").unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/type", "0").unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/bitmap animation flags",
        "1",
    )
    .unwrap();

    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "noyze0_scale"),
        Some("h2_function_scalar")
    );
    assert_eq!(
        h2_template_row_value_text_for_test(&shader, &template, "noyze0_scale").as_deref(),
        Some("value: 7.5")
    );
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/bitmap scale",
        "2.25",
    )
    .unwrap();
    let rows =
        h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    let row = rows.iter().find(|row| row.label == "noyze0_scale").unwrap();
    assert_eq!(row.default_cell.as_ref().unwrap().text, "value: 2.25");
    let ShaderFunctionReset::Halo2(reset) = shader_function_default_edit(row).unwrap() else {
        panic!("Halo 2 Clear must use the byte-block writer");
    };
    apply_one_h2_shader_param_op(&mut shader, &reset, Some(crate::core::game::GameId::Halo2)).unwrap();
    assert_eq!(
        h2_template_row_value_text_for_test(&shader, &template, "noyze0_scale").as_deref(),
        Some("value: 2.25")
    );
    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "noyze0_scale"),
        Some("h2_function_scalar"),
        "the cleared function remains editable"
    );
}

/// The swatch a row would show for a popup seeded with `rgb`: the same
/// conversion, so the assertion is about the colour the row was seeded with.
fn popup_rgb(red: f32, green: f32, blue: f32) -> (u8, u8, u8, u8) {
    let color = MaterialColorPopup::new("tint", red, green, blue, 1.0).color32();
    (color.r(), color.g(), color.b(), color.a())
}

/// A template colour parameter with no instance: the row starts from the
/// template's default, in the notation everything downstream parses, and the
/// swatch and popup show that colour rather than black (WP06a-01).
#[test]
fn an_uninstanced_h2_template_colour_overrides_with_its_own_default() {
    let shader = h2_classic_shader_tag();
    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    for (path, kind) in [
        ("categories".to_owned(), BlockOpKind::Add),
        ("categories[0]/parameters".to_owned(), BlockOpKind::Add),
    ] {
        apply_one_block_op(&mut template, &BlockOp { path, kind }).unwrap();
    }
    apply_field_edit(&mut template, "categories[0]/parameters[0]/name", "tint_test").unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/type", "2").unwrap();
    // No animation flag: the shader has no instance and no function for this
    // parameter, so the row is the template default and nothing else.
    apply_field_edit(&mut template, "categories[0]/parameters[0]/flags", "0").unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/default const color",
        "0.25, 0.5, 0.75",
    )
    .unwrap();

    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "tint_test"),
        Some("h2_create_template_color"),
        "the row under test is the uninstanced template colour"
    );
    let current = h2_template_row_edit_current_for_test(&shader, &template, "tint_test")
        .expect("the row is editable");
    assert_eq!(
        parse_shader_rgba(&current),
        Some([0.25, 0.5, 0.75, 1.0]),
        "`current` is what the swatch, the popup and the override all parse, \
         and a failure there is silently black: {current:?}"
    );
    assert_eq!(
        h2_template_row_value_color_for_test(&shader, &template, "tint_test"),
        Some(popup_rgb(0.25, 0.5, 0.75)),
        "the read-only cell showed a different colour from the default it names"
    );
    // The create op's input, as `push_shader_override_create` builds it.
    let rgba = parse_shader_rgba(&current).unwrap();
    assert_eq!(format!("{}, {}, {}", rgba[0], rgba[1], rgba[2]), "0.25, 0.5, 0.75");
}

#[test]
fn h2ek_shader_color_parameters_use_one_row_with_color_animation_type() {
    let shader = h2_classic_shader_tag();
    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/name", "transparent").unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories[0]/parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/name",
        "color_wide",
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/type", "2").unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/flags", "1").unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/default const color",
        "1, 1, 1",
    )
    .unwrap();

    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "color_wide"),
        Some("h2_create_function_color")
    );
    assert_eq!(
        h2_template_row_value_color_for_test(&shader, &template, "color_wide"),
        Some((255, 255, 255, 255))
    );
    let rows =
        h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    assert_eq!(rows.iter().filter(|row| row.label == "color_wide").count(), 1);
    assert!(!rows.iter().any(|row| row.label == "color_wide_tint"));
    {
        let label = "color_wide";
        let row = rows.iter().find(|row| row.label == label).unwrap();
        let color = row
            .default_cell
            .as_ref()
            .unwrap()
            .color
            .as_ref()
            .expect("Halo 2 color defaults include a preview");
        assert_eq!(color.color32(), Color32::WHITE);
    }
}

#[test]
fn h2ek_shader_scalar_parameters_use_one_row_with_the_effective_value() {
    for parameter_type in [1, 3] {
        let mut shader = h2_classic_shader_tag();
        apply_one_h2_shader_param_op(&mut shader, &H2ShaderParamOp::EnsureAnimationProperty {
            parameters_block_path: "parameters".to_owned(),
            parameter_name: "example".to_owned(),
            parameter_type_index: parameter_type,
            animation_type_index: 11,
            initial_function_data: h2_constant_scalar_function_data(2.5, None),
            wrapper_fields: Vec::new(),
        }, Some(crate::core::game::GameId::Halo2)).unwrap();
        apply_one_h2_shader_param_op(&mut shader, &H2ShaderParamOp::EditTemplateBackedValue {
            parameters_block_path: "parameters".to_owned(),
            parameter_name: "example".to_owned(),
            parameter_type_index: parameter_type,
            field: "const value".to_owned(), input: "7".to_owned(),
        }, Some(crate::core::game::GameId::Halo2)).unwrap();
        let mut template = TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
        for path in ["categories", "categories[0]/parameters"] {
            apply_one_block_op(&mut template, &BlockOp { path: path.to_owned(), kind: BlockOpKind::Add }).unwrap();
        }
        for (field, value) in [("name", "example"), ("type", if parameter_type == 1 { "1" } else { "3" }), ("flags", "1"), ("default const value", "0.35")] {
            apply_field_edit(&mut template, &format!("categories[0]/parameters[0]/{field}"), value).unwrap();
        }
        let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
        assert_eq!(rows.iter().filter(|row| row.label == "example").count(), 1);
        assert!(!rows.iter().any(|row| row.label == "example_value"));
        let row = rows.iter().find(|row| row.label == "example").unwrap();
        let edit = row.edit.as_ref().unwrap();
        assert_eq!(edit.current, "2.5", "prefer the animation value over the base constant");
        assert!(matches!(edit.kind, ShaderRowEditKind::H2FunctionScalar { .. }));
        assert!(edit.path.contains("animation properties") && edit.path.ends_with("/function/data"));
        assert!(row.constant_function_view.is_some());
    }
}

#[test]
fn h2_animated_scalar_with_only_a_const_value_shows_the_instance_value() {
    for parameter_type in [1, 3] {
        let mut shader = h2_classic_shader_tag();
        apply_one_h2_shader_param_op(&mut shader, &H2ShaderParamOp::EditTemplateBackedValue {
            parameters_block_path: "parameters".to_owned(),
            parameter_name: "example".to_owned(),
            parameter_type_index: parameter_type,
            field: "const value".to_owned(), input: "7".to_owned(),
        }, Some(crate::core::game::GameId::Halo2)).unwrap();
        let mut template = TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
        for path in ["categories", "categories[0]/parameters"] {
            apply_one_block_op(&mut template, &BlockOp { path: path.to_owned(), kind: BlockOpKind::Add }).unwrap();
        }
        for (field, value) in [("name", "example"), ("type", if parameter_type == 1 { "1" } else { "3" }), ("flags", "1"), ("default const value", "0.35")] {
            apply_field_edit(&mut template, &format!("categories[0]/parameters[0]/{field}"), value).unwrap();
        }
        let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
        let row = rows.iter().find(|row| row.label == "example").unwrap();
        assert_eq!(row.edit.as_ref().unwrap().current.trim().parse::<f32>(), Ok(7.0), "the instance's own value, not the template's 0.35");
        assert!(row.is_overridden, "the instance value can be cleared");
        assert!(row.create_anim_op.is_some(), "the animation is offered as f()+");
    }
}

#[test]
fn h2ek_shader_existing_constant_color_functions_render_swatch() {
    let mut shader = h2_classic_shader_tag();
    apply_one_h2_shader_param_op(
        &mut shader,
        &H2ShaderParamOp::EnsureAnimationProperty {
            parameters_block_path: "parameters".to_owned(),
            parameter_name: "color_sharp".to_owned(),
            parameter_type_index: 2,
            animation_type_index: 12,
            initial_function_data: h2_constant_color_function_data(1.0, 0.0, 0.0, 1.0, None),
            wrapper_fields: Vec::new(),
        },
    Some(crate::core::game::GameId::Halo2))
    .unwrap();
    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/name", "transparent").unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories[0]/parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/name",
        "color_sharp",
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/type", "2").unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/flags", "1").unwrap();

    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "color_sharp"),
        Some("h2_function_color")
    );
    assert_eq!(
        h2_template_row_value_color_for_test(&shader, &template, "color_sharp"),
        Some((255, 0, 0, 255))
    );
    assert_h2_write_atomic_verifies(&shader, "h2_color_function_existing");
    let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    assert_eq!(rows.iter().filter(|row| row.label == "color_sharp").count(), 1);
    assert!(!rows.iter().any(|row| row.label == "color_sharp_tint"));
    let function = rows.iter().find(|row| row.label == "color_sharp").unwrap()
        .constant_function_view.as_ref().unwrap();
    let Some(FunctionDataStorage::Halo2ByteBlock(path)) = function.edit.as_ref().map(|edit| &edit.data) else {
        panic!("the canonical color row retains its Halo 2 write target");
    };
    let mut editor = TagFunctionEditor::from_function(function.function.clone());
    editor.set_function_type(FunctionType::Periodic).unwrap();
    apply_one_h2_shader_param_op(&mut shader, &H2ShaderParamOp::EditFunctionData {
        block_path: path.clone(), data: editor.to_bytes(),
    }, Some(crate::core::game::GameId::Halo2)).unwrap();
    let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    let color = rows.iter().find(|row| row.label == "color_sharp").unwrap();
    assert!(color.function.is_some(), "the single color row retains an active graph");
    assert_eq!(rows.iter().filter(|row| row.label == "color_sharp").count(), 1);
    assert!(!rows.iter().any(|row| row.label == "color_sharp_tint"));
}

/// The postprocess `value properties` and `color properties` are the
/// lightmapper's fixed slots (Tool reads value 0 as the emissive power and
/// colour 0 as the emissive colour), so filling them must not change what a
/// template parameter's row shows or where its edit writes.
#[test]
fn h2ek_shader_lightmap_properties_do_not_initialize_template_rows() {
    let mut shader = h2_classic_shader_tag();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "postprocess definition".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "postprocess definition[0]/value properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(
        &mut shader,
        "postprocess definition[0]/value properties[0]/value",
        "7.5",
    )
    .unwrap();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "postprocess definition[0]/color properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "postprocess definition[0]/color properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(
        &mut shader,
        "postprocess definition[0]/color properties[1]/color",
        "1, 0, 0",
    )
    .unwrap();

    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/name", "transparent").unwrap();
    for (index, (name, ty, flags)) in [("noyze0", "0", "1"), ("color_sharp", "2", "1")]
        .into_iter()
        .enumerate()
    {
        apply_one_block_op(
            &mut template,
            &BlockOp {
                path: "categories[0]/parameters".to_owned(),
                kind: BlockOpKind::Add,
            },
        )
        .unwrap();
        let path = format!("categories[0]/parameters[{index}]");
        apply_field_edit(&mut template, &format!("{path}/name"), name).unwrap();
        apply_field_edit(&mut template, &format!("{path}/type"), ty).unwrap();
        apply_field_edit(&mut template, &format!("{path}/flags"), flags).unwrap();
        if name == "noyze0" {
            apply_field_edit(
                &mut template,
                &format!("{path}/bitmap animation flags"),
                "1",
            )
            .unwrap();
        }
    }

    assert_ne!(
        h2_template_row_value_text_for_test(&shader, &template, "noyze0_scale").as_deref(),
        Some("value: 7.5"),
        "the bitmap scale row shows the emissive power"
    );
    assert_ne!(
        h2_template_row_value_color_for_test(&shader, &template, "color_sharp"),
        Some((255, 0, 0, 255)),
        "the colour row shows a lightmap colour"
    );
    let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    for row in &rows {
        if let Some(edit) = row.edit.as_ref() {
            assert!(
                !edit.path.contains("value properties") && !edit.path.contains("color properties"),
                "{} edits a lightmap property: {}",
                row.label,
                edit.path
            );
        }
    }
    let color = rows.iter().find(|row| row.label == "color_sharp").unwrap();
    let Some(ShaderContextAction::H2ParameterOp(H2ShaderParamOp::EnsureAnimationProperty {
        animation_type_index, initial_function_data, ..
    })) = color.create_anim_op.as_ref() else { panic!("the color row can still add an animation"); };
    assert_eq!(*animation_type_index, 12);
    assert_ne!(
        extract_constant_color(&h2_tag_function(initial_function_data).unwrap()),
        Some([1.0, 0.0, 0.0, 1.0]),
        "a new colour animation starts from a lightmap colour"
    );
    assert!(!rows.iter().any(|row| row.label == "color_sharp_tint"));
}

#[test]
fn clearing_a_value_with_both_an_instance_and_a_postprocess_slot_deletes_the_instance() {
    let mut shader = h2_classic_shader_tag();
    apply_one_block_op(&mut shader, &BlockOp { path: "parameters".to_owned(), kind: BlockOpKind::Add }).unwrap();
    apply_field_edit(&mut shader, "parameters[0]/name", "glow").unwrap();
    apply_field_edit(&mut shader, "parameters[0]/type", "1").unwrap();
    apply_field_edit(&mut shader, "parameters[0]/const value", "2").unwrap();
    apply_one_block_op(&mut shader, &BlockOp { path: "postprocess definition".to_owned(), kind: BlockOpKind::Add }).unwrap();
    apply_one_block_op(
        &mut shader,
        &BlockOp { path: "postprocess definition[0]/value properties".to_owned(), kind: BlockOpKind::Add },
    )
    .unwrap();
    apply_field_edit(&mut shader, "postprocess definition[0]/value properties[0]/value", "7.5").unwrap();

    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(&mut template, &BlockOp { path: "categories".to_owned(), kind: BlockOpKind::Add }).unwrap();
    apply_field_edit(&mut template, "categories[0]/name", "illumination").unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp { path: "categories[0]/parameters".to_owned(), kind: BlockOpKind::Add },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/name", "glow").unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/type", "1").unwrap();

    let rows = h2_template_parameter_rows(shader.root(), template.root(), &TagNameIndex::default());
    let glow = rows.iter().find(|row| row.label == "glow").unwrap();
    assert!(glow.is_overridden);
    // Template rows never bind to the postprocess `value properties`: those
    // are fixed lightmap slots in Halo 2's tool, so the row edits its own
    // parameter instance.
    assert!(!glow.edit.as_ref().unwrap().path.starts_with("postprocess definition"));
    let Some(BlockOp { path, kind: BlockOpKind::Delete(index) }) = super::super::editing::row_reset_op(glow) else {
        panic!("an overridden row can be cleared");
    };
    assert_eq!((path.as_str(), index), ("parameters", 0), "Clear removes the parameter, not the slot");
}

#[test]
fn a_cleared_bitmap_or_template_keeps_its_reference_cell() {
    let mut tag = h2_classic_shader_tag();
    apply_one_block_op(&mut tag, &BlockOp { path: "parameters".to_owned(), kind: BlockOpKind::Add }).unwrap();
    apply_field_edit(&mut tag, "parameters[0]/name", "base_map").unwrap();
    apply_field_edit(&mut tag, "parameters[0]/type", "0").unwrap();
    // What the grid's Clear commits: a reference with no group at all.
    apply_field_edit(&mut tag, "parameters[0]/bitmap", "NONE").unwrap();
    apply_field_edit(&mut tag, "template", "NONE").unwrap();
    let model = build_h2ek_shader_editor_model(
        &tag,
        &h2_shader_entry(u32::from_be_bytes(*b"shad")),
        &TagNameIndex::default(),
        None,
        &mut H2TemplateCache::default(),
    )
    .unwrap();
    assert_eq!(
        shader_row_edit_path_and_kind(&model, "base_map"),
        Some(("parameters[0]/bitmap".to_owned(), "bitmap_ref"))
    );
    assert_eq!(
        shader_row_edit_path_and_kind(&model, "template"),
        Some(("template".to_owned(), "shader_template_ref"))
    );
}

#[test]
fn the_shader_reference_groups_match_the_halo_2_schema() {
    let path = test_definition_path("halo2_mcc/shader.json");
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut references = Vec::new();
    fn walk(value: &serde_json::Value, out: &mut Vec<(String, Vec<String>)>) {
        match value {
            serde_json::Value::Object(map) => {
                if map.get("type").and_then(|ty| ty.as_str()) == Some("tag_reference") {
                    let name = map.get("name").and_then(|name| name.as_str()).unwrap_or("").to_owned();
                    let allowed = map
                        .get("definition")
                        .and_then(|definition| definition.get("allowed"))
                        .and_then(|allowed| allowed.as_array())
                        .map(|allowed| allowed.iter().filter_map(|group| group.as_str().map(str::to_owned)).collect())
                        .unwrap_or_default();
                    out.push((name, allowed));
                }
                map.values().for_each(|value| walk(value, out));
            }
            serde_json::Value::Array(items) => items.iter().for_each(|value| walk(value, out)),
            _ => {}
        }
    }
    walk(&json, &mut references);
    assert!(!references.is_empty());
    for (name, allowed) in references {
        let expected = match allowed.as_slice() {
            [group] if group.len() == 4 => Some(u32::from_be_bytes(group.as_bytes().try_into().unwrap())),
            _ => None,
        };
        assert_eq!(h2_shader_reference_group(&name), expected, "{name} allows {allowed:?}");
    }
}

#[test]
fn h2ek_shader_legacy_animation_bytes_initialize_template_rows() {
    let mut shader = h2_classic_shader_tag();
    for (index, (name, ty, anim_ty, data)) in [
        ("noyze0", "0", "0", {
            let mut data = vec![0; 28];
            data[0] = 1;
            data[4..8].copy_from_slice(&7.5f32.to_le_bytes());
            data[8..12].copy_from_slice(&1.0f32.to_le_bytes());
            data
        }),
        ("color_sharp", "2", "12", {
            let mut data = vec![0; 28];
            data[0] = 1;
            data[1] = 0x20;
            data[4] = 0;
            data[5] = 0;
            data[6] = 255;
            data[7] = 255;
            data
        }),
        ("noyze1", "0", "5", {
            let mut data = vec![0; 52];
            data[0] = 3;
            data[2] = 0x0a;
            data[10] = 0x80;
            data[11] = 0x3f;
            data[22] = 0x80;
            data[23] = 0x3f;
            data
        }),
    ]
    .into_iter()
    .enumerate()
    {
        apply_one_block_op(
            &mut shader,
            &BlockOp {
                path: "parameters".to_owned(),
                kind: BlockOpKind::Add,
            },
        )
        .unwrap();
        let path = format!("parameters[{index}]");
        apply_field_edit(&mut shader, &format!("{path}/name"), name).unwrap();
        apply_field_edit(&mut shader, &format!("{path}/type"), ty).unwrap();
        apply_one_block_op(
            &mut shader,
            &BlockOp {
                path: format!("{path}/animation properties"),
                kind: BlockOpKind::Add,
            },
        )
        .unwrap();
        apply_field_edit(
            &mut shader,
            &format!("{path}/animation properties[0]/type"),
            anim_ty,
        )
        .unwrap();
        seed_halo2_raw_function_byte_block_for_test(
            &mut shader,
            &format!("{path}/animation properties[0]/function/data"),
            &data,
        );
    }

    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/name", "transparent").unwrap();
    for (index, (name, ty, flags, bitmap_flags)) in [
        ("noyze0", "0", "1", "1"),
        ("color_sharp", "2", "1", "0"),
        ("noyze1", "0", "1", "4"),
    ]
    .into_iter()
    .enumerate()
    {
        apply_one_block_op(
            &mut template,
            &BlockOp {
                path: "categories[0]/parameters".to_owned(),
                kind: BlockOpKind::Add,
            },
        )
        .unwrap();
        let path = format!("categories[0]/parameters[{index}]");
        apply_field_edit(&mut template, &format!("{path}/name"), name).unwrap();
        apply_field_edit(&mut template, &format!("{path}/type"), ty).unwrap();
        apply_field_edit(&mut template, &format!("{path}/flags"), flags).unwrap();
        apply_field_edit(
            &mut template,
            &format!("{path}/bitmap animation flags"),
            bitmap_flags,
        )
        .unwrap();
        if name == "noyze1" {
            apply_field_edit(&mut template, &format!("{path}/bitmap type"), "3D").unwrap();
        }
    }

    assert_eq!(
        h2_template_row_value_text_for_test(&shader, &template, "noyze0_scale").as_deref(),
        Some("value: 7.5")
    );
    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "noyze0_scale"),
        Some("h2_function_scalar")
    );
    assert_eq!(
        h2_template_row_value_color_for_test(&shader, &template, "color_sharp"),
        Some((255, 0, 0, 255))
    );
    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "color_sharp"),
        Some("h2_function_color")
    );
    assert_eq!(
        h2_template_row_value_text_for_test(&shader, &template, "noyze1_translation_y")
            .as_deref(),
        Some("<function data goes here>")
    );
    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "noyze1_translation_y"),
        None
    );
    assert_eq!(
        h2_template_row_function_data_path_for_test(&shader, &template, "noyze1_translation_y")
            .as_deref(),
        Some("parameters[2]/animation properties[0]/function/data")
    );

    let mut legacy_scale = vec![0; 28];
    legacy_scale[0] = 1;
    legacy_scale[4..8].copy_from_slice(&7.5f32.to_le_bytes());
    let scale_edit = h2_constant_scalar_function_data(5.0, Some(&legacy_scale));
    assert_eq!(scale_edit.len(), 28);
    assert_eq!(
        f32::from_le_bytes(scale_edit[4..8].try_into().unwrap()),
        5.0
    );
    let color_edit = h2_constant_color_function_data(
        0.0,
        1.0,
        0.0,
        1.0,
        Some(&[
            1, 0x20, 0, 0, 0, 0, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]),
    );
    assert_eq!(&color_edit[..8], &[1, 0x20, 0, 0, 0, 255, 0, 255]);
}

/// Halo 2 packs a block index as a 9-bit start and a 7-bit count; read as
/// a plain index, any real reference (count of at least one) lands past 511.
#[test]
fn an_h2_packed_block_index_reads_as_a_nine_bit_start_and_seven_bit_count() {
    assert_eq!(h2_tag_block_index_range(0), 0..0);
    assert_eq!(h2_tag_block_index_range(512), 0..1);
    assert_eq!(h2_tag_block_index_range((3 << 9) | 7), 7..10);
    // A full start and the largest count, as the signed short stores it.
    assert_eq!(h2_tag_block_index_range(i128::from(-1i16)), 511..638);
}

/// Tool tags each overlay reference with the transform it drives, from a
/// table keyed by animation type; uniform scale shares transform 1 with
/// scale x, and value/colour animations carry none.
#[test]
fn an_h2_animation_type_selects_the_overlay_transform_tool_writes() {
    assert_eq!(h2_overlay_transform_index(0), Some(1));
    assert_eq!(h2_overlay_transform_index(1), Some(1));
    assert_eq!(h2_overlay_transform_index(4), Some(4));
    assert_eq!(h2_overlay_transform_index(5), Some(5));
    assert_eq!(h2_overlay_transform_index(8), Some(7));
    assert_eq!(h2_overlay_transform_index(10), Some(9));
    assert_eq!(h2_overlay_transform_index(11), None);
    assert_eq!(h2_overlay_transform_index(12), None);
    assert_eq!(h2_overlay_transform_index(13), Some(0));
    assert_eq!(h2_overlay_transform_index(14), None);
}

#[test]
fn h2ek_shader_postprocess_color_overlay_initializes_tint_swatch() {
    let mut shader = h2_classic_shader_tag();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "postprocess definition".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "postprocess definition[0]/overlays".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "postprocess definition[0]/overlay references".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(
        &mut shader,
        "postprocess definition[0]/overlay references[0]/overlay index",
        "0",
    )
    .unwrap();
    apply_field_edit(
        &mut shader,
        "postprocess definition[0]/overlay references[0]/transform index",
        "0",
    )
    .unwrap();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "postprocess definition[0]/animated parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(
        &mut shader,
        "postprocess definition[0]/animated parameters[0]/overlay references/block index data",
        // Start 0, count 1, packed the way Tool writes it (count << 9).
        "512",
    )
    .unwrap();
    apply_one_block_op(
        &mut shader,
        &BlockOp {
            path: "postprocess definition[0]/animated parameter references".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(
        &mut shader,
        "postprocess definition[0]/animated parameter references[0]/parameter index",
        "0",
    )
    .unwrap();
    seed_halo2_wrapped_function_byte_block_for_test(
        &mut shader,
        "postprocess definition[0]/overlays[0]/function",
        &h2_constant_color_function_data(1.0, 1.0, 0.0, 1.0, None),
    );

    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/name", "transparent").unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories[0]/parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/name",
        "center_line",
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/type", "2").unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/flags", "1").unwrap();

    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "center_line"),
        Some("h2_function_color")
    );
    assert_eq!(
        h2_template_row_value_color_for_test(&shader, &template, "center_line"),
        Some((255, 255, 0, 255))
    );

    apply_one_h2_shader_param_op(
        &mut shader,
        &H2ShaderParamOp::EditFunctionData {
            block_path: "postprocess definition[0]/overlays[0]/function/function/data"
                .to_owned(),
            data: h2_constant_color_function_data(0.0, 0.0, 0.0, 1.0, None),
        },
    Some(crate::core::game::GameId::Halo2))
    .unwrap();
    let overlay = shader
        .root()
        .descend("postprocess definition[0]/overlays[0]/function")
        .unwrap();
    let function_struct = overlay
        .fields()
        .find(|field| field.name() == "function" && field.field_type() == TagFieldType::Struct)
        .and_then(|field| field.as_struct())
        .unwrap();
    let bytes = halo2_function_bytes_from_struct(function_struct).unwrap();
    let function = h2_tag_function(&bytes).unwrap();
    assert_eq!(
        extract_constant_color(&function),
        Some([0.0, 0.0, 0.0, 1.0])
    );
}

#[test]
fn h2_shader_color_function_create_and_edit_reparse() {
    let mut tag = h2_classic_shader_tag();
    let red = h2_constant_color_function_data(1.0, 0.0, 0.0, 1.0, None);
    apply_one_h2_shader_param_op(
        &mut tag,
        &H2ShaderParamOp::EnsureAnimationProperty {
            parameters_block_path: "parameters".to_owned(),
            parameter_name: "center_line".to_owned(),
            parameter_type_index: 2,
            animation_type_index: 12,
            initial_function_data: red,
            wrapper_fields: Vec::new(),
        },
    Some(crate::core::game::GameId::Halo2))
    .unwrap();

    let parameters = tag
        .root()
        .field("parameters")
        .and_then(|field| field.as_block())
        .unwrap();
    let animation = parameters
        .element(0)
        .unwrap()
        .field("animation properties")
        .and_then(|field| field.as_block())
        .and_then(|block| block.element(0))
        .unwrap();
    assert_eq!(animation.read_int_any("type"), Some(12));
    let data_path = "parameters[0]/animation properties[0]/function/data";
    let grey = h2_constant_color_function_data(0.5, 0.5, 0.5, 1.0, None);
    apply_one_h2_shader_param_op(
        &mut tag,
        &H2ShaderParamOp::EditFunctionData {
            block_path: data_path.to_owned(),
            data: grey.clone(),
        },
    Some(crate::core::game::GameId::Halo2))
    .unwrap();

    let mapping = tag
        .root()
        .descend("parameters[0]/animation properties[0]/function")
        .unwrap();
    assert_eq!(halo2_function_bytes_from_struct(mapping).unwrap(), grey);
    let function =
        h2_tag_function(&halo2_function_bytes_from_struct(mapping).unwrap()).unwrap();
    let color = extract_constant_color(&function).unwrap();
    for (actual, expected) in
        color
            .iter()
            .zip([128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0])
    {
        assert!((actual - expected).abs() < 0.0001);
    }
    assert_h2_write_atomic_verifies(&tag, "h2_color_function_edit");
}

#[test]
fn h2ek_shader_missing_template_value_row_is_create_editable() {
    let shader = h2_classic_shader_tag();
    let mut template =
        TagFile::new(test_definition_path("halo2_mcc/shader_template.json")).unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut template,
        &BlockOp {
            path: "categories[0]/parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/name",
        "plasma_factor",
    )
    .unwrap();
    apply_field_edit(&mut template, "categories[0]/parameters[0]/type", "1").unwrap();
    apply_field_edit(
        &mut template,
        "categories[0]/parameters[0]/default const value",
        "0.35",
    )
    .unwrap();

    assert_eq!(
        h2_template_row_edit_kind_for_test(&shader, &template, "plasma_factor"),
        Some("h2_create_template_value")
    );
}

#[test]
fn h2_shader_template_value_edit_creates_single_parameter() {
    let mut tag = h2_classic_shader_tag();
    apply_one_h2_shader_param_op(
        &mut tag,
        &H2ShaderParamOp::EditTemplateBackedValue {
            parameters_block_path: "parameters".to_owned(),
            parameter_name: "plasma_brightness".to_owned(),
            parameter_type_index: 1,
            field: "const value".to_owned(),
            input: "1.25".to_owned(),
        },
    Some(crate::core::game::GameId::Halo2))
    .unwrap();

    let parameters = tag
        .root()
        .field("parameters")
        .and_then(|field| field.as_block())
        .unwrap();
    assert_eq!(parameters.len(), 1);
    let parameter = parameters.element(0).unwrap();
    assert_eq!(
        parameter.read_string_id("name").as_deref(),
        Some("plasma_brightness")
    );
    assert_eq!(parameter.read_int_any("type"), Some(1));
    assert_eq!(parameter.read_real("const value"), Some(1.25));
}

#[test]
fn h2_shader_template_function_create_materializes_backing_data() {
    let mut tag = h2_classic_shader_tag();
    let bytes = h2_constant_scalar_function_data(0.5, None);
    apply_one_h2_shader_param_op(
        &mut tag,
        &H2ShaderParamOp::EnsureAnimationProperty {
            parameters_block_path: "parameters".to_owned(),
            parameter_name: "noise_map1".to_owned(),
            parameter_type_index: 0,
            animation_type_index: 5,
            initial_function_data: bytes.clone(),
            wrapper_fields: Vec::new(),
        },
    Some(crate::core::game::GameId::Halo2))
    .unwrap();

    let parameters = tag
        .root()
        .field("parameters")
        .and_then(|field| field.as_block())
        .unwrap();
    assert_eq!(parameters.len(), 1);
    let parameter = parameters.element(0).unwrap();
    assert_eq!(
        parameter.read_string_id("name").as_deref(),
        Some("noise_map1")
    );
    assert_eq!(parameter.read_int_any("type"), Some(0));
    let animation = parameter
        .field("animation properties")
        .and_then(|field| field.as_block())
        .and_then(|block| block.element(0))
        .unwrap();
    assert_eq!(animation.read_int_any("type"), Some(5));
    let mapping = animation
        .field("function")
        .and_then(|field| field.as_struct())
        .unwrap();
    assert_eq!(halo2_function_bytes_from_struct(mapping).unwrap(), bytes);
    assert_h2_write_atomic_verifies(&tag, "h2_function_create");
}

#[test]
fn h2ek_shader_function_row_exposes_byte_block_and_wrapper_paths() {
    let mut tag = h2_classic_shader_tag();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut tag, "parameters[0]/name", "animated_scalar").unwrap();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters[0]/animation properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_field_edit(&mut tag, "parameters[0]/animation properties[0]/type", "8").unwrap();
    apply_field_edit(
        &mut tag,
        "parameters[0]/animation properties[0]/input name",
        "time",
    )
    .unwrap();
    apply_field_edit(
        &mut tag,
        "parameters[0]/animation properties[0]/range name",
        "random",
    )
    .unwrap();
    apply_field_edit(
        &mut tag,
        "parameters[0]/animation properties[0]/time period",
        "2.5",
    )
    .unwrap();
    let bytes = h2_constant_scalar_function_data(0.75, None);
    seed_halo2_function_byte_block_for_test(
        &mut tag,
        "parameters[0]/animation properties[0]/function/data",
        &bytes,
    );

    let model = build_h2ek_shader_editor_model(
        &tag,
        &h2_shader_entry(u32::from_be_bytes(*b"shad")),
        &TagNameIndex::default(),
        None,
        &mut H2TemplateCache::default(),
    )
    .unwrap();
    let summary = first_h2_function_edit_summary(&model).expect("function row");

    assert_eq!(summary.bytes, bytes);
    assert_eq!(summary.output_index, Some(8));
    assert_eq!(summary.input_name, "time");
    assert_eq!(summary.range_name, "random");
    assert_eq!(summary.time_period, 2.5);
    assert_eq!(
        summary.data_path,
        "parameters[0]/animation properties[0]/function/data"
    );
    assert_eq!(
        summary.parameter_type_path,
        "parameters[0]/animation properties[0]/type"
    );
    assert_eq!(
        summary.input_name_path,
        "parameters[0]/animation properties[0]/input name"
    );
    assert_eq!(
        summary.range_name_path,
        "parameters[0]/animation properties[0]/range name"
    );
    assert_eq!(
        summary.time_period_path,
        "parameters[0]/animation properties[0]/time period"
    );
}

#[test]
fn h2ek_shader_input_name_edit_writes_without_truncated_struct_panic() {
    let mut tag = h2_classic_shader_tag();
    for _ in 0..2 {
        apply_one_block_op(
            &mut tag,
            &BlockOp {
                path: "parameters".to_owned(),
                kind: BlockOpKind::Add,
            },
        )
        .unwrap();
    }
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters[1]/animation properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    let bytes = h2_constant_scalar_function_data(0.75, None);
    seed_halo2_function_byte_block_for_test(
        &mut tag,
        "parameters[1]/animation properties[0]/function/data",
        &bytes,
    );

    apply_field_edit(
        &mut tag,
        "parameters[1]/animation properties[0]/input name",
        "shield_strength",
    )
    .unwrap();

    assert_h2_write_atomic_verifies(&tag, "h2_input_name_edit");
    let written = tag.write_to_bytes().expect("write edited h2 shader");
    assert!(
        written
            .windows("shield_strength".len())
            .any(|window| { window == "shield_strength".as_bytes() })
    );
}

#[test]
fn halo2_function_byte_block_rejects_invalid_mapping_function_before_clear() {
    let mut tag = h2_classic_shader_tag();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters[0]/animation properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    let original = h2_constant_scalar_function_data(0.25, None);
    let block_path = "parameters[0]/animation properties[0]/function/data";
    seed_halo2_function_byte_block_for_test(&mut tag, block_path, &original);

    assert!(replace_halo2_function_byte_block(&mut tag, block_path, &[1, 2, 3]).is_err());

    let mapping = tag
        .root()
        .descend("parameters[0]/animation properties[0]/function")
        .unwrap();
    assert_eq!(halo2_function_bytes_from_struct(mapping).unwrap(), original);
}

#[test]
fn halo2_function_byte_block_same_length_edit_writes_in_place() {
    let mut tag = h2_classic_shader_tag();
    for _ in 0..7 {
        apply_one_block_op(
            &mut tag,
            &BlockOp {
                path: "parameters".to_owned(),
                kind: BlockOpKind::Add,
            },
        )
        .unwrap();
    }
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters[6]/animation properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    let block_path = "parameters[6]/animation properties[0]/function/data";
    let original = h2_constant_scalar_function_data(0.25, None);
    seed_halo2_function_byte_block_for_test(&mut tag, block_path, &original);
    let edited = h2_constant_scalar_function_data(0.75, None);

    replace_halo2_function_byte_block(&mut tag, block_path, &edited).unwrap();

    let mapping = tag
        .root()
        .descend("parameters[6]/animation properties[0]/function")
        .unwrap();
    assert_eq!(halo2_function_bytes_from_struct(mapping).unwrap(), edited);
    assert_h2_write_atomic_verifies(&tag, "h2_function_same_len");
}

#[test]
fn damage_effect_vibration_byte_block_same_length_edit_preserves_36_bytes() {
    let mut tag = h2_classic_shader_tag();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters[0]/animation properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    let block_path = "parameters[0]/animation properties[0]/function/data";
    let mut original = vec![0; 36];
    original[0] = 2;
    original[1] = 0;
    original[2] = 1;
    original[20..24].copy_from_slice(&0.8f32.to_le_bytes());
    original[24..28].copy_from_slice(&0.4f32.to_le_bytes());
    original[32..36].copy_from_slice(&1.0f32.to_le_bytes());
    seed_halo2_raw_function_byte_block_for_test(&mut tag, block_path, &original);
    let mut edited = original.clone();
    edited[2] = 2;
    edited[20..24].copy_from_slice(&1.0f32.to_le_bytes());
    edited[24..28].copy_from_slice(&0.7f32.to_le_bytes());

    replace_halo2_function_byte_block(&mut tag, block_path, &edited).unwrap();

    let mapping = tag
        .root()
        .descend("parameters[0]/animation properties[0]/function")
        .unwrap();
    let written = halo2_function_bytes_from_struct(mapping).unwrap();
    assert_eq!(written.len(), 36);
    assert_eq!(written, edited);
    assert_eq!(&written[32..36], &original[32..36]);
}

#[test]
fn halo2_function_byte_block_existing_length_change_rebuilds_block() {
    let mut tag = h2_classic_shader_tag();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters[0]/animation properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    let block_path = "parameters[0]/animation properties[0]/function/data";
    seed_halo2_function_byte_block_for_test(
        &mut tag,
        block_path,
        &h2_constant_scalar_function_data(0.25, None),
    );
    let mut linear_key = vec![0u8; 32];
    linear_key[0] = 5;
    linear_key[4..8].copy_from_slice(&0.0f32.to_le_bytes());
    linear_key[8..12].copy_from_slice(&1.0f32.to_le_bytes());
    for &(x, y) in &[(0.0_f32, 0.0_f32), (0.25, 1.0), (0.75, 1.0), (1.0, 0.0)] {
        linear_key.extend_from_slice(&x.to_le_bytes());
        linear_key.extend_from_slice(&y.to_le_bytes());
    }
    for _ in 0..12 {
        linear_key.extend_from_slice(&0.0_f32.to_le_bytes());
    }

    replace_halo2_function_byte_block(&mut tag, block_path, &linear_key).unwrap();

    let mapping = tag
        .root()
        .descend("parameters[0]/animation properties[0]/function")
        .unwrap();
    assert_eq!(
        halo2_function_bytes_from_struct(mapping).unwrap(),
        linear_key
    );
    assert_h2_write_atomic_verifies(&tag, "h2_function_resize");
}

#[test]
fn halo2_function_byte_block_empty_creation_rebuilds_block() {
    let mut tag = h2_classic_shader_tag();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    apply_one_block_op(
        &mut tag,
        &BlockOp {
            path: "parameters[0]/animation properties".to_owned(),
            kind: BlockOpKind::Add,
        },
    )
    .unwrap();
    let bytes = h2_constant_scalar_function_data(0.25, None);
    replace_halo2_function_byte_block(
        &mut tag,
        "parameters[0]/animation properties[0]/function/data",
        &bytes,
    )
    .unwrap();

    let mapping = tag
        .root()
        .descend("parameters[0]/animation properties[0]/function")
        .unwrap();
    assert_eq!(halo2_function_bytes_from_struct(mapping).unwrap(), bytes);
    assert_h2_write_atomic_verifies(&tag, "h2_function_empty_create");
}

fn h2_classic_shader_tag() -> TagFile {
    let mut tag = TagFile::new(test_definition_path("halo2_mcc/shader.json")).unwrap();
    let mut header = vec![0; 64];
    header[36..40].copy_from_slice(b"hsmr");
    header[56..58].copy_from_slice(&0u16.to_le_bytes());
    header[60..64].copy_from_slice(b"!MLB");
    tag.container = blam_tags::file::TagContainer::Classic {
        engine: blam_tags::classic::ClassicEngine::Halo2V4,
        header,
    };
    tag
}

fn assert_h2_write_atomic_verifies(tag: &TagFile, name: &str) {
    let mut path = std::env::temp_dir();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    path.push(format!(
        "baboon_{name}_{}_{}.shader",
        std::process::id(),
        stamp
    ));
    let _ = fs::remove_file(&path);
    tag.write_atomic(&path).unwrap_or_else(|error| {
        panic!(
            "write_atomic verification failed for {}: {error}",
            path.display()
        )
    });
    let _ = fs::remove_file(&path);
}

fn seed_halo2_function_byte_block_for_test(tag: &mut TagFile, block_path: &str, data: &[u8]) {
    h2_tag_function(data).expect("seed data is an H2 block");
    seed_halo2_raw_function_byte_block_for_test(tag, block_path, data);
}

fn seed_halo2_raw_function_byte_block_for_test(
    tag: &mut TagFile,
    block_path: &str,
    data: &[u8],
) {
    apply_one_block_op(
        tag,
        &BlockOp {
            path: block_path.to_owned(),
            kind: BlockOpKind::DeleteAll,
        },
    )
    .unwrap();
    for (index, byte) in data.iter().copied().enumerate() {
        apply_one_block_op(
            tag,
            &BlockOp {
                path: block_path.to_owned(),
                kind: BlockOpKind::Add,
            },
        )
        .unwrap();
        apply_field_edit(
            tag,
            &format!("{block_path}[{index}]/Value"),
            &(byte as i8).to_string(),
        )
        .unwrap();
    }
}

fn seed_halo2_wrapped_function_byte_block_for_test(
    tag: &mut TagFile,
    wrapper_path: &str,
    data: &[u8],
) {
    h2_tag_function(data).expect("seed data is an H2 block");
    let mut root = tag.root_mut();
    let mut wrapper_field = root.field_path_mut(wrapper_path).unwrap();
    let mut wrapper = wrapper_field.as_struct_mut().unwrap();
    let mut wrote = false;
    wrapper.for_each_field_mut(|mut field| {
        if wrote
            || field.as_ref().name() != "function"
            || field.as_ref().field_type() != TagFieldType::Struct
        {
            return;
        }
        let Some(mut mapping) = field.as_struct_mut() else {
            return;
        };
        let Some(mut data_field) = mapping.field_mut("data") else {
            return;
        };
        let Some(mut block) = data_field.as_block_mut() else {
            return;
        };
        block.clear();
        for byte in data.iter().copied() {
            let index = block.add_element();
            let mut element = block.element_mut(index).unwrap();
            element
                .field_mut("Value")
                .unwrap()
                .set(TagFieldData::CharInteger(byte as i8))
                .unwrap();
        }
        wrote = true;
    });
    assert!(wrote, "failed to seed wrapped H2 function bytes");
}

/// Each rebuild of the H2 shader grid used to read and parse its
/// `.shader_template` off disk. Now the template is read once, and again
/// only when the file changes.
#[test]
fn the_h2_shader_grid_reads_its_template_once_per_change() {
    let root = std::env::temp_dir().join(format!(
        "baboon-h2-template-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("shaders")).unwrap();
    let template_path = root.join("shaders/test.shader_template");
    std::fs::write(&template_path, b"not a template").unwrap();

    let mut tag = h2_classic_shader_tag();
    crate::core::document::apply::apply_field_edit(&mut tag, "template", "stem:shaders/test")
        .unwrap();
    let entry = h2_shader_entry(u32::from_be_bytes(*b"shad"));
    let source = TagSource::LooseFolder {
        root: root.clone(),
        game: None,
        definitions_root: PathBuf::new(),
    };
    let mut templates = H2TemplateCache::default();
    let frames = |templates: &mut H2TemplateCache| {
        for _ in 0..3 {
            build_h2ek_shader_editor_model(
                &tag,
                &entry,
                &TagNameIndex::default(),
                Some(&source),
                templates,
            );
        }
    };

    frames(&mut templates);
    assert_eq!(templates.loads, 1, "three frames, one read");
    // A different size is a different file, whatever the clock says.
    std::fs::write(&template_path, b"still not a template, but longer").unwrap();
    frames(&mut templates);

    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(templates.loads, 2, "a changed file is read again, once");
}

fn h2_shader_entry(group_tag: u32) -> TagEntry {
    TagEntry {
        key: "objects/test/example.shader".into(),
        display_path: "objects/test/example.shader".into(),
        group_tag,
        group_name: Some("shader".into()),
        location: TagEntryLocation::LooseFile(PathBuf::from("example.shader")),
    }
}
