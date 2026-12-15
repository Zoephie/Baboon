//! Tests of `crate::app::model_preview::antennas` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::objects::object_markers::markers_named;
#[allow(unused_imports)]
use std::sync::Arc;
#[allow(unused_imports)]
use blam_tags::TagFile;
#[allow(unused_imports)]
use blam_tags::bitmap::BitmapDefinition;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::object_block;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Sampler;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::length as vector_length;
#[allow(unused_imports)]
use blam_sim::math::real_math::rotate_about_axis_first;
#[allow(unused_imports)]
use blam_sim::render::render_view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use crate::app::model_preview::gen3::materials::read_gen3_bitmap;
#[allow(unused_imports)]
use crate::app::model_preview::materials::decode_image;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::attached;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::argb;
#[allow(unused_imports)]
use blam_sim::math::real_math::UNSET;
#[allow(unused_imports)]
use blam_sim::render::render_quads::AntennaQuad;
#[allow(unused_imports)]
use crate::core::shader_translate::SamplerKind;
#[allow(unused_imports)]
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};
#[allow(unused_imports)]
use blam_sim::objects::antennas::spring::AntennaSpring;
#[allow(unused_imports)]
use blam_sim::objects::antennas::spring::posed_marker;

use crate::app::export::load_referenced_tag_from_source;
#[allow(unused_imports)]
use blam_sim::objects::antennas::*;
use blam_sim::math::real_math::length;
use crate::app::model_preview::harness::kit::kit_source;
use crate::core::game::GameId;

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
}

#[test]
fn a_link_keeps_its_offset_along_plus_z() {
    assert!(close(
        aimed([0.1, 0.2, 0.3], [0.0, 0.0, 2.0]),
        [0.1, 0.2, 0.3]
    ));
}

#[test]
fn a_link_swings_plus_z_onto_the_way_the_last_points() {
    assert!(close(
        aimed([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        [1.0, 0.0, 0.0]
    ));
    assert!(close(
        aimed([0.0, 0.0, 1.0], [0.0, -1.0, 0.0]),
        [0.0, -1.0, 0.0]
    ));
    assert!(close(
        aimed([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        [0.0, 0.0, -1.0]
    ));
}

#[test]
fn a_halo_3_antenna_rests_along_its_marker_with_links_as_the_curve_spaces_them() {
    let curve = AntennaCurve {
        total_length: 0.25,
        point_of_bend: 0.1,
        starting_bend: 0.3,
        ending_bend: 0.2,
    };
    let end = curve.rest([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let points = curve.points(
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        end,
        [0.05, 0.11, 1.0].into_iter(),
    );
    assert_eq!(points[0], [1.0, 0.0, 0.0]);
    assert!(
        points
            .iter()
            .all(|point| point[0] == 1.0 && point[1] == 0.0)
    );
    assert!((points[3][2] - 0.25).abs() < 1e-6);
    // Faster off the marker than a straight line through the tag's `t`.
    assert!((points[1][2] - 0.05 * 0.25).abs() > 0.001, "{points:?}");
    assert!((points[1][2] - 0.015243).abs() < 0.00001, "{points:?}");
}

#[test]
fn a_spring_antenna_keeps_the_view_drawing_and_a_stiff_one_does_not() {
    use crate::app::model_preview::common::features::Feature;
    let springy = reach_antenna([None, None]);
    assert!(springy.moves());
    let stiff = Antenna { spring: None, ..springy };
    assert!(!stiff.moves());
}

/// The warthog's antenna, sequence 0's sprite on each of two vertices.
fn reach_antenna(widths: [Option<f32>; 2]) -> Antenna {
    let vertex = |hermite_t: f32, width: Option<f32>| AntennaVertex {
        offset: [0.0; 3],
        color: [0.102, 0.102, 0.102, 1.0],
        rect: [0.46875, 0.921875, 0.4375, 0.625],
        registration: [0.03125, 0.09375],
        scale: 0.0,
        covered: 49.5 / 128.0,
        hermite_t,
        width,
    };
    Antenna {
        node: 0,
        position: [0.0; 3],
        forward: [0.0, 0.0, 1.0],
        vertices: vec![vertex(0.5, widths[0]), vertex(1.0, widths[1])],
        curve: Some(AntennaCurve {
            total_length: 0.4,
            point_of_bend: 0.1,
            starting_bend: 0.3,
            ending_bend: 0.2,
        }),
        spring: Some(AntennaSpring {
            strength: 0.1,
            length: 0.4,
            physics: None,
        }),
        only_under: None,
        gen3_bitmap: None,
        image: Arc::new(Image::Flat(blam_sim::bitmaps::bitmap_texels::TextureImage {
            rgba: std::sync::Arc::new(Vec::new().into()),
            width: 0,
            height: 0,
            repeat_x: true,
            repeat_y: true,
            scale: [1.0; 2],
        })),
    }
}

/// Looking at the antenna from +X, a little above.
fn side_view() -> ViewFrame {
    ViewFrame {
        eye: [2.0, 0.0, 0.2],
        forward: [-1.0, 0.0, 0.0],
        right: [0.0, -1.0, 0.0],
        up: [0.0, 0.0, 1.0],
    }
}

fn between(a: [f32; 5], b: [f32; 5]) -> [f32; 3] {
    std::array::from_fn(|axis| a[axis] - b[axis])
}

/// Reach's sprite is as wide as its `texel to world width scale` times the
/// bitmap's width, across the ray from the eye, added; Halo 3's is as wide
/// as the link's length scales it, across the view's forward, taken away.
#[test]
fn a_reach_antenna_is_as_wide_as_its_texel_scale_across_the_eyes_ray() {
    let width = 0.0006 * 128.0;
    let reach = reach_antenna([Some(width); 2]);
    let quads = reach.quads(None, &side_view(), None);
    assert_eq!(quads.len(), 2);
    let [right_top, right_bottom, left_top, left_bottom] = quads[1].corners;
    let across = between(right_top, right_bottom);
    assert!(
        (length(across) - (0.625 - 0.4375) * width).abs() < 1e-6,
        "{across:?}"
    );
    assert!(
        across[1] > 0.0 && across[0].abs() < 1e-6,
        "top toward +Y, cross(start - eye, link): {across:?}"
    );
    assert_eq!(between(left_top, left_bottom), across);
    assert_eq!(
        quads[1].color,
        [0.102, 0.102, 0.102, 1.0],
        "the tag's color as it is"
    );
    // Along the link from p(0.5) to the tip, its length over the pixels.
    let [start, end] = [0.5_f32, 1.0].map(|t| curve_point(&reach, t));
    let link = length(std::array::from_fn(|axis| end[axis] - start[axis]));
    let along = between(right_top, left_top);
    assert!(
        (length(along) - (0.921875 - 0.46875) * link * 128.0 / 49.5).abs() < 1e-5,
        "{along:?}"
    );
    let halo3 = Antenna {
        spring: None,
        ..reach_antenna([None; 2])
    };
    let [_, right_bottom, _, right_top] = halo3.quads(None, &side_view(), None)[1].corners;
    let h3_across = between(right_top, right_bottom);
    assert!(
        (length(h3_across) - (0.625 - 0.4375) * link * 128.0 / 49.5).abs() < 1e-5,
        "{h3_across:?}"
    );
    assert!(
        h3_across[1] < 0.0,
        "Halo 3 takes its side away: {h3_across:?}"
    );
}

/// A Halo 3 antenna on a node posed at twice its size is moved by the
/// node but keeps the tag's length, as Halo 2's and Reach's do.
#[test]
fn a_halo_3_antenna_keeps_its_length_on_a_scaled_node() {
    let halo3 = Antenna {
        spring: None,
        ..reach_antenna([None; 2])
    };
    let doubled = [
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ];
    let plain = halo3.quads(None, &side_view(), None);
    let scaled = halo3.quads(Some(&doubled), &side_view(), None);
    for (plain, scaled) in plain.iter().zip(&scaled) {
        for (a, b) in plain.corners.iter().zip(&scaled.corners) {
            assert!(
                (0..5).all(|axis| (a[axis] - b[axis]).abs() < 1e-5),
                "{a:?} against {b:?}"
            );
        }
    }
}

fn curve_point(antenna: &Antenna, t: f32) -> [f32; 3] {
    let curve = antenna.curve.unwrap();
    let end = curve.rest([0.0; 3], [0.0, 0.0, 1.0]);
    *curve
        .points([0.0; 3], [0.0, 0.0, 1.0], end, [t].into_iter())
        .last()
        .unwrap()
}

/// The curve runs to where the spring has the far end, and a sprite with
/// no pixels is left out while the next still starts where it ended.
#[test]
fn a_reach_antenna_bends_to_its_tip_and_skips_a_sprite_without_pixels() {
    let curve = AntennaCurve {
        total_length: 0.4,
        point_of_bend: 0.1,
        starting_bend: 0.3,
        ending_bend: 0.2,
    };
    let tip = [0.1, 0.0, 0.387];
    let points = curve.points([0.0; 3], [0.0, 0.0, 1.0], tip, [0.5, 1.0].into_iter());
    assert_eq!(points[2], tip);
    let width = 0.0006 * 128.0;
    let resting = reach_antenna([Some(width); 2]).quads(None, &side_view(), None);
    let sprung = reach_antenna([Some(width); 2]).quads(None, &side_view(), Some(tip));
    assert_ne!(resting[1].corners, sprung[1].corners);
    let skipped = reach_antenna([None, Some(width)]).quads(None, &side_view(), None);
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].corners, resting[1].corners);
}

/// With `BLAM_TEST_HREK`: the warthog antenna's sprite is 128 texels
/// wide, and Reach takes half a pixel off its 58 where the others take one.
#[test]
fn kit_reach_takes_half_a_pixel_off_an_antenna_sprite() {
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let path = "objects\\vehicles\\human\\warthog\\bitmaps\\antenna";
    let bitmap = load_referenced_tag_from_source(&source, path, "bitmap", *b"bitm").unwrap();
    let reach = antenna_sprite(
        &bitmap,
        0,
        crate::app::model_preview::reach::antennas::REACH_ANTENNA_TRIM,
    )
    .unwrap();
    assert_eq!(reach.width, 128.0);
    assert!(
        (reach.covered * reach.width - 49.5).abs() < 1e-4,
        "{reach:?}"
    );
    let others = antenna_sprite(&bitmap, 0, ANTENNA_TRIM).unwrap();
    assert!(
        (others.covered * others.width - 49.0).abs() < 1e-4,
        "{others:?}"
    );
}

#[test]
fn a_link_pointed_straight_down_turns_about_the_games_fallback_axis() {
    assert!(close(
        aimed([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]),
        [0.0, 0.0, -1.0]
    ));
    assert!(close(
        aimed([0.0, 1.0, 0.0], [0.0, 0.0, -1.0]),
        [0.0, 1.0, 0.0]
    ));
}
