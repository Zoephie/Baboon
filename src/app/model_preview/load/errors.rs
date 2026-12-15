//! Import-tool error report extraction for model preview overlays.

use std::sync::Arc;

use blam_sim::tag_files::tag_fields::field_name_matches;
use crate::app::model_preview::data::{RenderModelPreview};
use blam_sim::models::models::{MODEL_ERROR_FALLBACK_COLOR, ModelErrorPoint, ModelErrorPrimitive, ModelErrorShape, RenderModelLayer};
use blam_tags::{TagField, TagFieldData, TagFile, TagStruct};

/// Attach every drawable error-report primitive in `tag` to `preview`.
///
/// The three model tag families share this schema (with small naming/version
/// differences). Missing blocks and fields are intentionally tolerated: older
/// tags and stripped shipping tags commonly retain the schema but no reports.
pub(in crate::app::model_preview) fn append_model_errors(
    tag: &TagFile,
    preview: &mut RenderModelPreview,
    layer: RenderModelLayer,
) {
    let root = tag.root();
    let Some(categories) = error_field(&root, "errors").and_then(|field| field.as_block()) else {
        return;
    };

    for category in categories.iter() {
        let category_name = read_string(&category, "name")
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Model error".into());
        // One allocation per category, shared by its every primitive: a BSP
        // report runs to thousands.
        let category_label: Arc<str> = Arc::from(category_name.as_str());
        let category_severity = read_report_severity(&category, "report type");
        let Some(reports) = error_field(&category, "reports").and_then(|field| field.as_block())
        else {
            continue;
        };
        for report in reports.iter() {
            // Hover shows the concise report category ("open edge",
            // "duplicate triangle", …), not the often long per-instance log
            // sentence. Comment primitives are the one exception below.
            let label = Arc::clone(&category_label);
            let severity = read_report_severity(&report, "type")
                .or(category_severity)
                .unwrap_or_default();
            if !matches!(severity, ReportSeverity::Warning | ReportSeverity::Error) {
                continue;
            }
            let non_critical = read_non_critical_flag(&report).unwrap_or(false)
                || read_non_critical_flag(&category).unwrap_or(false);

            append_point_block(&report, "vertices", &label, non_critical, layer, preview);
            append_comment_block(&report, &label, non_critical, layer, preview);
            append_vector_block(&report, &label, non_critical, layer, preview);
            append_point_array_block(
                &report,
                "lines",
                false,
                &label,
                non_critical,
                layer,
                preview,
            );
            append_point_array_block(
                &report,
                "triangles",
                true,
                &label,
                non_critical,
                layer,
                preview,
            );
            append_point_array_block(&report, "quads", true, &label, non_critical, layer, preview);
        }
    }
}

fn append_point_block(
    report: &TagStruct<'_>,
    field_name: &str,
    label: &Arc<str>,
    non_critical: bool,
    layer: RenderModelLayer,
    preview: &mut RenderModelPreview,
) {
    let Some(block) = error_field(report, field_name).and_then(|field| field.as_block()) else {
        return;
    };
    preview.errors.extend(block.iter().filter_map(|entry| {
        read_error_point(&entry).map(|point| ModelErrorPrimitive {
            label: Arc::clone(label),
            non_critical,
            color: read_error_color(&entry),
            layer,
            shape: ModelErrorShape::Point(point),
        })
    }));
}

fn append_comment_block(
    report: &TagStruct<'_>,
    fallback_label: &Arc<str>,
    non_critical: bool,
    layer: RenderModelLayer,
    preview: &mut RenderModelPreview,
) {
    let Some(block) = error_field(report, "comments").and_then(|field| field.as_block()) else {
        return;
    };
    preview.errors.extend(block.iter().filter_map(|entry| {
        let point = read_error_point(&entry)?;
        let label = read_data_text(&entry, "text")
            .filter(|text| !text.trim().is_empty())
            .map_or_else(|| Arc::clone(fallback_label), Arc::from);
        Some(ModelErrorPrimitive {
            label,
            non_critical,
            color: read_error_color(&entry),
            layer,
            shape: ModelErrorShape::Point(point),
        })
    }));
}

fn append_vector_block(
    report: &TagStruct<'_>,
    label: &Arc<str>,
    non_critical: bool,
    layer: RenderModelLayer,
    preview: &mut RenderModelPreview,
) {
    let Some(block) = error_field(report, "vectors").and_then(|field| field.as_block()) else {
        return;
    };
    preview.errors.extend(block.iter().filter_map(|entry| {
        let point = read_error_point(&entry)?;
        let normal = read_vector(&entry, "normal")?;
        let length = match error_field(&entry, "screen length").and_then(|field| field.value()) {
            Some(TagFieldData::Real(value)) if value.is_finite() && value > 0.0 => value,
            _ => 0.1,
        };
        Some(ModelErrorPrimitive {
            label: Arc::clone(label),
            non_critical,
            color: read_error_color(&entry),
            layer,
            shape: ModelErrorShape::Vector {
                point,
                normal,
                length,
            },
        })
    }));
}

fn append_point_array_block(
    report: &TagStruct<'_>,
    field_name: &str,
    face: bool,
    label: &Arc<str>,
    non_critical: bool,
    layer: RenderModelLayer,
    preview: &mut RenderModelPreview,
) {
    let Some(block) = error_field(report, field_name).and_then(|field| field.as_block()) else {
        return;
    };
    preview.errors.extend(block.iter().filter_map(|entry| {
        let points = error_field(&entry, "points")?
            .as_array()?
            .iter()
            .filter_map(|element| read_error_point(&element))
            .collect::<Vec<_>>();
        if points.len() < 2 {
            return None;
        }
        Some(ModelErrorPrimitive {
            label: Arc::clone(label),
            non_critical,
            color: read_error_color(&entry),
            layer,
            // Two points make no face; drawn as the edge they are, so the
            // report still shows and can be hovered.
            shape: if face && points.len() >= 3 {
                ModelErrorShape::Face(points)
            } else {
                ModelErrorShape::Polyline(points)
            },
        })
    }));
}

fn read_error_point(value: &TagStruct<'_>) -> Option<ModelErrorPoint> {
    // Vertex/vector/comment elements contain the point definition directly;
    // line/triangle/quad arrays wrap it in a field also named `point`.
    let point = error_field(value, "point")
        .and_then(|field| field.as_struct())
        .unwrap_or(*value);
    let position = match error_field(&point, "position")?.value()? {
        TagFieldData::RealPoint3d(point) => [point.x, point.y, point.z],
        _ => return None,
    };
    let mut node_indices = [-1; 4];
    if let Some(array) = error_field(&point, "node indices").and_then(|field| field.as_array()) {
        for (slot, element) in array.iter().take(4).enumerate() {
            node_indices[slot] =
                match error_field(&element, "node index").and_then(|field| field.value()) {
                    Some(TagFieldData::CharInteger(index)) => index as i16,
                    // NONE in a byte.
                    Some(TagFieldData::ByteInteger(u8::MAX)) => -1,
                    Some(TagFieldData::ByteInteger(index)) => index as i16,
                    _ => -1,
                };
        }
    }
    let mut node_weights = [0.0; 4];
    if let Some(array) = error_field(&point, "node weights").and_then(|field| field.as_array()) {
        for (slot, element) in array.iter().take(4).enumerate() {
            if let Some(TagFieldData::Real(weight)) =
                error_field(&element, "node weight").and_then(|field| field.value())
            {
                node_weights[slot] = weight;
            }
        }
    }
    Some(ModelErrorPoint {
        position,
        node_indices,
        node_weights,
    })
}

fn read_string(value: &TagStruct<'_>, field_name: &str) -> Option<String> {
    match error_field(value, field_name)?.value()? {
        TagFieldData::String(text) | TagFieldData::LongString(text) => Some(text),
        TagFieldData::StringId(id) | TagFieldData::OldStringId(id) => Some(id.string),
        _ => None,
    }
}

fn read_data_text(value: &TagStruct<'_>, field_name: &str) -> Option<String> {
    let bytes = error_field(value, field_name)?.as_data()?;
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    Some(String::from_utf8_lossy(&bytes[..end]).trim().to_owned())
}

fn read_vector(value: &TagStruct<'_>, field_name: &str) -> Option<[f32; 3]> {
    match error_field(value, field_name)?.value()? {
        TagFieldData::RealVector3d(vector) => Some([vector.i, vector.j, vector.k]),
        _ => None,
    }
}

fn read_error_color(value: &TagStruct<'_>) -> [u8; 4] {
    let channel = |value: f32| {
        if value.is_finite() {
            (value.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            0
        }
    };
    match error_field(value, "color").and_then(|field| field.value()) {
        Some(TagFieldData::RealArgbColor(color)) => [
            channel(color.red),
            channel(color.green),
            channel(color.blue),
            channel(color.alpha),
        ],
        Some(TagFieldData::RealRgbColor(color)) => [
            channel(color.red),
            channel(color.green),
            channel(color.blue),
            255,
        ],
        Some(TagFieldData::ArgbColor(color)) => {
            let raw = color.0;
            [
                ((raw >> 16) & 0xFF) as u8,
                ((raw >> 8) & 0xFF) as u8,
                (raw & 0xFF) as u8,
                ((raw >> 24) & 0xFF) as u8,
            ]
        }
        Some(TagFieldData::RgbColor(color)) => {
            let raw = color.0;
            [
                ((raw >> 16) & 0xFF) as u8,
                ((raw >> 8) & 0xFF) as u8,
                (raw & 0xFF) as u8,
                255,
            ]
        }
        _ => MODEL_ERROR_FALLBACK_COLOR,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum ReportSeverity {
    Silent,
    Comment,
    Warning,
    #[default]
    Error,
}

fn read_report_severity(value: &TagStruct<'_>, field_name: &str) -> Option<ReportSeverity> {
    // By the option's name, as every game's definitions spell it
    // (`error_report_types`: silent, comment, warning, error).
    let name = match error_field(value, field_name)?.value()? {
        TagFieldData::CharEnum { name, .. }
        | TagFieldData::ShortEnum { name, .. }
        | TagFieldData::LongEnum { name, .. } => name?,
        _ => return None,
    };
    let name = blam_tags::option_display_name(&name);
    [
        ("silent", ReportSeverity::Silent),
        ("comment", ReportSeverity::Comment),
        ("warning", ReportSeverity::Warning),
        ("error", ReportSeverity::Error),
    ]
    .into_iter()
    .find(|(option, _)| name.eq_ignore_ascii_case(option))
    .map(|(_, severity)| severity)
}

/// The report's `non-critical` flag, by name (`error_report_flags`).
fn read_non_critical_flag(value: &TagStruct<'_>) -> Option<bool> {
    Some(error_field(value, "flags")?.flag("non-critical")?.is_set())
}

/// H2A definitions retain editor annotations in field names (`errors*`,
/// `name^*`, and similar), while classic H2 definitions use plain names.
/// Match through the same cleaned-name rules used by the field editor so one
/// extractor can walk both schemas.
fn error_field<'a>(value: &TagStruct<'a>, expected: &str) -> Option<TagField<'a>> {
    value
        .fields()
        .find(|field| field_name_matches(field.name(), expected))
}

#[cfg(test)]
mod tests {
    //! Real-tag coverage for model error extraction and wrapper/overlay plumbing.

    use crate::core::format::TagNameIndexExt as _;
    use crate::app::{
        GameId, model_preview::data::{RenderModelPreview},
        TagEntry, TagEntryLocation, TagNameIndex, TagSource, file_entry_key};
    use blam_sim::models::models::{ModelErrorShape, RenderModelLayer};
    use blam_tags::TagFile;
    use crate::app::model_preview::load::jobs::PreviewLoadSettings;
    use crate::app::model_preview::load::overlays::hlmt_collision_overlay;
    use crate::app::model_preview::load::render_model::build_render_preview;
    use crate::app::model_preview::load::{
        build_collision_preview, build_physics_preview, build_sbsp_preview, load_model_preview,
    };
    use super::*;
    use std::path::{Path, PathBuf};

    const H2_GAME: &str = "halo2_mcc";

    /// Severity and the non-critical flag are read by their option names:
    /// a silent report draws nothing, a warning and an error do, and a
    /// report flagged non-critical says so. A report's own type stands over
    /// its category's.
    #[test]
    fn reports_draw_by_their_severity_and_flag_names() {
        let mut tag = TagFile::new(definitions_root().join("halo3_mcc/render_model.json")).unwrap();
        {
            let mut root = tag.root_mut();
            let mut errors = root.field_mut("errors").unwrap();
            let mut categories = errors.as_block_mut().unwrap();
            let row = categories.add_element();
            let mut category = categories.element_mut(row).unwrap();
            // `error_report_types`: silent, comment, warning, error.
            category
                .field_mut("report type")
                .unwrap()
                .set(TagFieldData::ShortEnum { value: 1, name: None })
                .unwrap();
            let mut reports_field = category.field_mut("reports").unwrap();
            let mut reports = reports_field.as_block_mut().unwrap();
            for (kind, non_critical) in [(0, false), (2, true), (3, false)] {
                let row = reports.add_element();
                let mut report = reports.element_mut(row).unwrap();
                report
                    .field_mut("type")
                    .unwrap()
                    .set(TagFieldData::CharEnum { value: kind, name: None })
                    .unwrap();
                if non_critical {
                    let mut flags = report.field_mut("flags").unwrap();
                    flags.flag_mut("non-critical").unwrap().set(true).unwrap();
                }
                let mut vertices_field = report.field_mut("vertices").unwrap();
                vertices_field.as_block_mut().unwrap().add_element();
            }
        }
        let mut preview = RenderModelPreview::default();
        append_model_errors(&tag, &mut preview, RenderModelLayer::Render);
        let drawn: Vec<bool> = preview.errors.iter().map(|error| error.non_critical).collect();
        assert_eq!(drawn, [true, false], "the warning (non-critical) and the error");
    }

    fn definitions_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions")
    }

    /// The kit's `tags` folder, or a path that does not exist, so each
    /// test's own "is the tag there" check skips it.
    fn h3_tags_root() -> PathBuf {
        crate::app::model_preview::harness::kit::kit_root(GameId::Halo3)
            .unwrap_or_else(|| PathBuf::from("<set BLAM_TEST_H3EK>"))
    }

    /// The kit's `tags` folder, or a path that does not exist, so each
    /// test's own "is the tag there" check skips it.
    fn h2_tags_root() -> PathBuf {
        crate::app::model_preview::harness::kit::kit_root(GameId::Halo2)
            .unwrap_or_else(|| PathBuf::from("<set BLAM_TEST_H2EK>"))
    }

    /// Halo 2 Anniversary's kit `tags` folder from its usual variable, or a
    /// path that does not exist, so each test's own check skips it.
    fn h2r_tags_root() -> PathBuf {
        crate::app::model_preview::harness::kit::kit_root(GameId::Halo2Amp)
            .unwrap_or_else(|| PathBuf::from("<set BLAM_TEST_H2AEK>"))
    }

    fn read_h2_tag(path: &Path, definition: &str) -> TagFile {
        let bytes = std::fs::read(path).expect("read shipped Halo 2 tag");
        let layout = blam_tags::tag_files::tag_group_layout::TagLayout::from_json(
            definitions_root().join(H2_GAME).join(definition),
        )
        .expect("load Halo 2 classic layout");
        blam_tags::tag_files::tag_files_dx9::read_classic_tag_file(&bytes, layout)
            .expect("decode shipped Halo 2 tag")
    }

    fn read_h2r_tag(path: &Path, group_tag: [u8; 4]) -> TagFile {
        crate::core::source::read_tag_at_path(
            path,
            GameId::from_id(H2_GAME),
            Some(&definitions_root()),
            u32::from_be_bytes(group_tag),
        )
        .expect("read shipped H2R tag")
    }

    fn h2_source(root: PathBuf) -> TagSource {
        TagSource::LooseFolder {
            root,
            game: GameId::from_id(H2_GAME),
            definitions_root: definitions_root(),
        }
    }

    fn model_entry(path: PathBuf, display_path: &str) -> TagEntry {
        TagEntry {
            key: file_entry_key(&path),
            // Spelled as real entries spell tag paths.
            display_path: crate::core::tag_path::relative_tag_path(Path::new(display_path)),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: Some("model".into()),
            location: TagEntryLocation::LooseFile(path),
        }
    }

    #[test]
    fn shipped_h3_render_errors_have_drawable_primitives() {
        let path = h3_tags_root().join(crate::core::tag_path::to_relative(
            r"levels\ui\mainmenu\objects\spartan_cheap\spartan_cheap.render_model",
        ));
        if !path.is_file() {
            eprintln!("skipping: no shipped H3 render model at {}", path.display());
            return;
        }
        let tag = TagFile::read(&path).expect("read shipped render model");
        let mut preview = RenderModelPreview::default();
        append_model_errors(&tag, &mut preview, RenderModelLayer::Render);
        assert!(!preview.errors.is_empty());
        assert!(
            preview
                .errors
                .iter()
                .any(|error| error.label.to_ascii_lowercase().contains("triangle"))
        );
    }

    #[test]
    fn shipped_h3_collision_open_edge_is_a_hoverable_line() {
        let path = h3_tags_root().join(crate::core::tag_path::to_relative(
            r"objects\levels\solo\120_halo\plates\half_girder\half_girder.collision_model",
        ));
        if !path.is_file() {
            eprintln!(
                "skipping: no shipped H3 collision model at {}",
                path.display()
            );
            return;
        }
        let tag = TagFile::read(&path).expect("read shipped collision model");
        let mut preview = RenderModelPreview::default();
        append_model_errors(&tag, &mut preview, RenderModelLayer::Collision);
        assert!(preview.errors.iter().any(|error| {
            error.label.eq_ignore_ascii_case("open edge")
                && matches!(error.shape, ModelErrorShape::Polyline(_))
        }));
    }

    #[test]
    fn shipped_h2_render_errors_have_drawable_faces() {
        let path = h2_tags_root().join(crate::core::tag_path::to_relative(
            r"objects\cinematics\human\cairo\cairo.render_model",
        ));
        if !path.is_file() {
            eprintln!("skipping: no shipped H2 render model at {}", path.display());
            return;
        }
        let preview = build_render_preview(&read_h2_tag(&path, "render_model.json"), None)
            .expect("build Halo 2 render preview");
        assert!(preview.errors.iter().any(|error| {
            error.label.eq_ignore_ascii_case("duplicate triangle")
                && matches!(error.shape, ModelErrorShape::Face(_))
        }));
    }

    #[test]
    fn shipped_h2_model_wrapper_keeps_referenced_render_errors() {
        let root = h2_tags_root();
        let path = root.join(crate::core::tag_path::to_relative(
            r"objects\cinematics\human\cairo\cairo.model",
        ));
        if !path.is_file() {
            eprintln!("skipping: no shipped H2 model at {}", path.display());
            return;
        }
        let tag = read_h2_tag(&path, "model.json");
        let names = TagNameIndex::load_game(&definitions_root(), GameId::from_id(H2_GAME).unwrap())
            .expect("load Halo 2 tag names");
        let source = h2_source(root);
        let entry = model_entry(path, "objects/cinematics/human/cairo/cairo.model");
        let data = load_model_preview(
            &tag,
            &entry,
            &names,
            Some(&source),
            &PreviewLoadSettings::default(),
        )
        .expect("build preview through the Halo 2 model wrapper");
        assert!(data.preview.errors.iter().any(|error| {
            error.label.eq_ignore_ascii_case("duplicate triangle")
                && matches!(error.shape, ModelErrorShape::Face(_))
        }));
    }

    #[test]
    fn shipped_h2_collision_open_edge_is_a_hoverable_line() {
        let path = h2_tags_root().join(crate::core::tag_path::to_relative(
            r"scenarios\objects\multi\triplicate\kiosk_monitor\kiosk_monitor.collision_model",
        ));
        if !path.is_file() {
            eprintln!(
                "skipping: no shipped H2 collision model at {}",
                path.display()
            );
            return;
        }
        let preview = build_collision_preview(&read_h2_tag(&path, "collision_model.json"), None)
            .expect("build Halo 2 collision preview");
        assert!(preview.errors.iter().any(|error| {
            error.label.eq_ignore_ascii_case("open edge")
                && matches!(error.shape, ModelErrorShape::Polyline(_))
        }));
    }

    #[test]
    fn shipped_h2_model_wrapper_resolves_collision_errors() {
        let root = h2_tags_root();
        let path = root.join(crate::core::tag_path::to_relative(
            r"scenarios\objects\multi\triplicate\kiosk_monitor\kiosk_monitor.model",
        ));
        if !path.is_file() {
            eprintln!("skipping: no shipped H2 model at {}", path.display());
            return;
        }
        let preview = hlmt_collision_overlay(
            &read_h2_tag(&path, "model.json"),
            &crate::app::model_preview::load::TagReader::new(&h2_source(root)),
            &Default::default(),
        )
        .unwrap()
        .expect("resolve collision preview through the Halo 2 model wrapper");
        assert!(preview.errors.iter().any(|error| {
            error.label.eq_ignore_ascii_case("open edge")
                && matches!(error.shape, ModelErrorShape::Polyline(_))
        }));
    }

    #[test]
    fn shipped_h2_physics_model_builds_with_the_shared_error_schema() {
        let path = h2_tags_root().join(crate::core::tag_path::to_relative(
            r"objects\characters\brute\brute.physics_model",
        ));
        if !path.is_file() {
            eprintln!(
                "skipping: no shipped H2 physics model at {}",
                path.display()
            );
            return;
        }
        let preview = build_physics_preview(&read_h2_tag(&path, "physics_model.json"), None)
            .expect("build Halo 2 physics preview");
        assert!(!preview.batches.is_empty());
        assert!(preview.errors.is_empty());
    }

    #[test]
    fn shipped_h2r_non_critical_flag_is_preserved() {
        let path = h2r_tags_root().join(crate::core::tag_path::to_relative(
            r"!extracted\branding_iron\branding_iron.render_model",
        ));
        if !path.is_file() {
            eprintln!(
                "skipping: no shipped H2R non-critical example at {}",
                path.display()
            );
            return;
        }
        let preview =
            build_render_preview(&read_h2r_tag(&path, *b"mode"), None).expect("build H2R render preview");
        assert!(!preview.errors.is_empty());
        assert!(preview.errors.iter().all(|error| error.non_critical));
    }

    #[test]
    fn shipped_h2r_structure_bsp_reports_reach_the_preview() {
        let path = h2r_tags_root().join(crate::core::tag_path::to_relative(
            r"digsite\scenarios\multi\03_ascension\03_ascension.scenario_structure_bsp",
        ));
        if !path.is_file() {
            eprintln!(
                "skipping: no shipped H2R structure BSP example at {}",
                path.display()
            );
            return;
        }
        let preview = build_sbsp_preview(&read_h2r_tag(&path, *b"sbsp"), false, &mut Vec::new())
            .expect("build H2R structure BSP preview");
        assert!(!preview.errors.is_empty());
        assert!(preview.errors.iter().all(|error| {
            error.layer == RenderModelLayer::Render
                && error.non_critical
                && error.color == [255, 128, 0, 255]
        }));
    }

    #[test]
    fn shipped_h2r_cov_barrier_duplicate_triangle_is_a_drawable_face() {
        let root = h2r_tags_root();
        let path = root.join(crate::core::tag_path::to_relative(
            r"objects\gear\covenant\military\cov_barrier\cov_barrier.render_model",
        ));
        if !path.is_file() {
            eprintln!(
                "skipping: no shipped H2R render model at {}",
                path.display()
            );
            return;
        }
        let preview =
            build_render_preview(&read_h2r_tag(&path, *b"mode"), None).expect("build H2R render preview");
        assert!(preview.errors.iter().any(|error| {
            error.label.eq_ignore_ascii_case("duplicate triangle")
                && error.color == [255, 0, 0, 255]
                && matches!(error.shape, ModelErrorShape::Face(_))
        }));

        let model_path = root.join(crate::core::tag_path::to_relative(
            r"objects\gear\covenant\military\cov_barrier\cov_barrier.model",
        ));
        let model = read_h2r_tag(&model_path, *b"hlmt");
        let names = TagNameIndex::load_game(&definitions_root(), GameId::from_id(H2_GAME).unwrap())
            .expect("load Halo 2 tag names");
        let source = h2_source(root);
        let entry = model_entry(
            model_path,
            "objects/gear/covenant/military/cov_barrier/cov_barrier.model",
        );
        let data = load_model_preview(
            &model,
            &entry,
            &names,
            Some(&source),
            &PreviewLoadSettings::default(),
        )
        .expect("build preview through the H2R model wrapper");
        assert!(data.preview.errors.iter().any(|error| {
            error.label.eq_ignore_ascii_case("duplicate triangle")
                && matches!(error.shape, ModelErrorShape::Face(_))
        }));
    }
}
