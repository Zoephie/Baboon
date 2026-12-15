//! Tests of `crate::app::model_preview::h2::light_volumes` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::objects::attachment_markers_halo2::LIGHT_MARKERS;
#[allow(unused_imports)]
use blam_sim::objects::attachment_markers_halo2::h2_attachments;
#[allow(unused_imports)]
use blam_sim::objects::attachment_markers_halo2::h2_markers;
#[allow(unused_imports)]
use std::sync::Arc;
#[allow(unused_imports)]
use blam_tags::{TagFile, TagFunction, TagStruct};
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::math::function_definitions::function_of;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use blam_sim::effects::effects::for_each_attached_part;
#[allow(unused_imports)]
use blam_sim::effects::effects::part_markers;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::FunctionValues;
#[allow(unused_imports)]
use blam_sim::tag_files::lazy::Tried;
#[allow(unused_imports)]
use crate::app::model_preview::materials::decode_image;
#[allow(unused_imports)]
use blam_sim::render::rasterizer_glow::read_glow;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use blam_sim::effects::effect_parts_halo2::H2EffectPart;
#[allow(unused_imports)]
use blam_sim::effects::effect_parts_halo2::H2PartPlacement;
#[allow(unused_imports)]
use blam_sim::objects::lights_halo2::AttachmentDraw;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::render::render_quads::AntennaQuad;
#[allow(unused_imports)]
use blam_sim::render::render_quads::facing_quad;
#[allow(unused_imports)]
use blam_sim::render::render_quads::screen_axes;
#[allow(unused_imports)]
use crate::core::shader_translate::SamplerKind;

use crate::app::export::load_referenced_tag_from_source;
#[allow(unused_imports)]
use blam_sim::effects::light_volumes_halo2::*;
use blam_sim::objects::object_attachments::Attached;
use crate::app::model_preview::harness::kit::{kit_root, kit_source_at, tags_under};
use crate::core::game::GameId;

/// With one pass the samples stay where they start, even, and those are
/// the offsets, not a table left at 0.
#[test]
fn a_single_pass_solve_spaces_the_sprites_evenly() {
    use blam_tags::tag_function::{FunctionEncoding, FunctionType, H2Function};
    let function = H2Function::new(FunctionType::Identity);
    let radius = TagFunction::parse_encoded(FunctionEncoding::H2, &function.to_bytes()).unwrap();
    let solver = Solver {
        min_fraction: 0.25,
        spacing: 2,
        min_iterations: 1,
        max_iterations: 1,
        tolerance: 0.01,
    };
    let table = solve_offsets(&radius, 5, &solver, (0.0, 1.0));
    for (sprite, entry) in table.iter().enumerate() {
        let even = sprite as f32 / 4.0;
        assert!((entry[0] - even).abs() < 1e-6 && (entry[1] - even).abs() < 1e-6, "{table:?}");
    }
}

/// A held weapon's firing-effect volume answers its owner's panel under
/// the weapon's name, as its flares and lights do; a volume an ordinary
/// function scales stays with the weapon.
#[test]
fn an_attached_event_volume_moves_to_its_owner() {
    let volume = |scale_by: &str| H2LightVolume {
        object: 1,
        only_under: None,
        node: 0,
        position: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        falloff: [0.0; 2],
        scale_by: scale_by.to_owned(),
        marker_scale: 1.0,
        change_color: None,
        not_scaled_by_duration: false,
        volumes: Arc::new(Vec::new()),
        effect: None,
    };
    let fired = volume("firing effect: firing").on_attached("gun");
    assert_eq!(
        (fired.scale_by.as_str(), fired.object),
        ("gun: firing effect: firing", 0)
    );
    let steady = volume("heat").on_attached("gun");
    assert_eq!((steady.scale_by.as_str(), steady.object), ("heat", 1));
}

#[test]
fn geometric_sprites_run_from_the_start_to_the_end() {
    let geometric = Geometric {
        first: 0.5,
        ratio: 2.0f32.powf(1.0 / 3.0),
        scale: 2.0,
        shift: -1.0,
    };
    assert!(geometric.place(0).abs() < 1e-6);
    assert!(
        (geometric.place(3) - 1.0).abs() < 1e-5,
        "r0 0.5 to r1 1.0 over four sprites"
    );
    assert!(geometric.place(1) < 1.0 / 3.0, "the small end packs closer");
}

/// `BLAM_TEST_H2EK`: every light volume's solved offsets climb from the
/// start toward the end, as tool's solver leaves them.
#[test]
fn every_solved_table_climbs() {
    let Some(tags) = kit_root(GameId::Halo2) else {
        return;
    };
    let source = kit_source_at(&tags, GameId::Halo2);
    let (mut kinds, mut tables) = ([0usize; 4], 0);
    // Each volume's read, which solves its offsets (WP15-12), for
    // `BABOON_TIMING_LOG`.
    let mut timed = Vec::new();
    for name in tags_under(&tags, &tags, "light_volume") {
        let tag =
            load_referenced_tag_from_source(&source, &name, "light_volume", *b"MGS2").unwrap();
        for (index, volume) in elements(tag.root(), "volumes").into_iter().enumerate() {
            let reader = crate::app::model_preview::load::TagReader::new(&source);
            let start = std::time::Instant::now();
            let read = read_volume(&reader, volume, None);
            let spent = start.elapsed();
            let Some(read) = read else {
                continue;
            };
            let solved = matches!(read.spacing, Spacing::Table(_));
            timed.push((format!("{name}[{index}]{}", if solved { " (solved)" } else { "" }), spent));
            match &read.spacing {
                Spacing::Linear => kinds[0] += 1,
                Spacing::Geometric => kinds[1] += 1,
                Spacing::Nowhere => kinds[3] += 1,
                Spacing::Table(table) => {
                    kinds[2] += 1;
                    tables += 1;
                    for range in 0..2 {
                        let column: Vec<f32> = table.iter().map(|entry| entry[range]).collect();
                        assert!(
                            column.windows(2).all(|pair| pair[1] >= pair[0] - 1e-5),
                            "{name}: {column:?}"
                        );
                        assert!(
                            column.iter().all(|x| (0.0..=1.0 + 1e-5).contains(x)),
                            "{name}: {column:?}"
                        );
                    }
                }
            }
        }
    }
    eprintln!(
        "linear {}, geometric {}, table {}, nowhere {}",
        kinds[0], kinds[1], kinds[2], kinds[3]
    );
    blam_sim::game::game_time::timing_log("light volume read_volume (solve_offsets)", &mut timed);
    assert!(tables > 0, "no volume needed the solver");
}

#[test]
fn a_volume_goes_out_between_its_camera_distances() {
    assert_eq!(camera_fade([90.0, 100.0], 80.0), 1.0);
    assert_eq!(camera_fade([90.0, 100.0], 95.0), 0.5);
    assert_eq!(camera_fade([90.0, 100.0], 120.0), 0.0);
    assert_eq!(camera_fade([0.0, 0.0], 500.0), 1.0, "no range is no fade");
}

#[test]
fn the_aspect_comes_in_as_the_axis_turns_side_on() {
    assert_eq!(aspect_amount(0.0, 1.0, 1.0), 0.0, "end on, none");
    assert!(
        (aspect_amount(0.0, 1.0, 0.0) - 1.0).abs() < 1e-5,
        "side on, all"
    );
    assert_eq!(
        aspect_amount(std::f32::consts::FRAC_PI_4, 1.0, 0.9),
        0.0,
        "short of the threshold"
    );
    let half = aspect_amount(0.0, 2.0, std::f32::consts::FRAC_PI_4.cos());
    assert!((half - 0.25).abs() < 1e-5, "{half}");
}
