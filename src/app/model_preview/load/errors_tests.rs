//! The engine's error reports (`blam_sim::render::render_error_report`) over
//! the preview's loads of kit tags.

//! Real-tag coverage for model error extraction and wrapper/overlay plumbing.

use crate::core::format::TagNameIndexExt as _;
use crate::app::{
    GameId, TagEntry, TagEntryLocation, TagNameIndex, TagSource, file_entry_key};
use blam_sim::models::models::{ModelErrorShape, RenderModelLayer};
use blam_tags::TagFile;
use crate::app::model_preview::load::jobs::PreviewLoadSettings;
use crate::app::model_preview::load::overlays::hlmt_collision_overlay;
use blam_sim::geometry::derived_geometry::{physics_model_geometry as build_physics_preview, structure_bsp_geometry as build_sbsp_preview};
use crate::app::model_preview::load::render_model::build_render_preview;
use crate::app::model_preview::load::{
    build_collision_preview, load_model_preview,
};
use blam_sim::render::render_error_report::*;
use blam_tags::TagFieldData;
use blam_sim::models::models::LoadedRenderModel;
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
    let mut preview = LoadedRenderModel::default();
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
    let mut preview = LoadedRenderModel::default();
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
    let mut preview = LoadedRenderModel::default();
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
    assert!(data.model.errors.iter().any(|error| {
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
    assert!(data.model.errors.iter().any(|error| {
        error.label.eq_ignore_ascii_case("duplicate triangle")
            && matches!(error.shape, ModelErrorShape::Face(_))
    }));
}
