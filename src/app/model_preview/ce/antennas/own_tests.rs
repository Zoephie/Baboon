//! Tests of `crate::app::model_preview::ce::antennas` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use std::sync::Arc;
#[allow(unused_imports)]
use blam_tags::TagFile;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use blam_sim::objects::antennas::ANTENNA_TRIM;
#[allow(unused_imports)]
use blam_sim::objects::antennas::AntennaSprite;
#[allow(unused_imports)]
use blam_sim::objects::antennas::aimed;
#[allow(unused_imports)]
use blam_sim::objects::antennas::antenna_sprite;
#[allow(unused_imports)]
use blam_sim::objects::antennas::vertex_rest_offset;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::object_block;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::nonzero_unit;
#[allow(unused_imports)]
use blam_sim::render::render_quads::AntennaQuad;
#[allow(unused_imports)]
use blam_sim::render::render_view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use crate::app::model_preview::materials::decode_image;
#[allow(unused_imports)]
use blam_sim::objects::object_markers_halo1::CeObjectMarkers;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::argb;
#[allow(unused_imports)]
use crate::core::shader_translate::SamplerKind;

#[allow(unused_imports)]
use blam_sim::objects::antennas::antenna_halo1::*;

use crate::app::model_preview::ce::lights::tests::VIEW;

#[test]
fn an_antenna_runs_straight_out_of_its_marker_facing_the_viewer() {
    let segment = CeAntennaSegment {
        offset: [0.0, 0.0, 0.05],
        color: [1.0; 4],
        rect: [0.0, 1.0, 0.25, 0.75],
        registration: [0.0, 0.25],
        scale: 0.05,
        image: 0,
    };
    let antenna = CeAntenna {
        node: 0,
        position: [0.0, 0.0, 1.0],
        forward: [0.0, 0.0, 2.0],
        segments: vec![
            segment.clone(),
            CeAntennaSegment {
                image: 1,
                ..segment
            },
        ],
        fade: 1.0,
        images: vec![Arc::new(Image::Flat(
            blam_sim::bitmaps::bitmap_texels::TextureImage {
                rgba: std::sync::Arc::new(Vec::new().into()),
                width: 0,
                height: 0,
                repeat_x: true,
                repeat_y: true,
                scale: [1.0; 2],
            },
        ))],
    };
    let drawn = antenna.quads(None, &VIEW);
    // Each segment draws from its own sprite's image.
    assert_eq!(drawn.iter().map(|(image, _)| *image).collect::<Vec<_>>(), [0, 1]);
    let quads: Vec<AntennaQuad> = drawn.into_iter().map(|(_, quad)| quad).collect();
    assert_eq!(quads.len(), 2);
    let [first, _, _, last] = quads[0].corners;
    assert!((first[2] - 1.0).abs() < 1e-6);
    assert!((last[2] - 1.05).abs() < 1e-6);
    // The second starts where the first ends.
    assert!((quads[1].corners[0][2] - 1.05).abs() < 1e-6);
    // Facing the viewer down y, its width lies along x.
    assert!(first[1].abs() < 1e-6);
    assert!((first[0] - last[0]).abs() > 0.02);
}

/// A pitched vertex bends the antenna: its rest offset, from `angles`
/// and `length` as tool's postprocess fills it, swings off the link
/// before it. Pitched a quarter turn at yaw 0 off a marker facing up,
/// the first link runs along +x; the second, pitched 0, runs straight
/// on from it, along +x too, not back up the marker.
#[test]
fn a_pitched_antenna_vertex_bends_its_link_off_the_last() {
    let quarter = blam_tags::math::RealEulerAngles2d {
        yaw: 0.0,
        pitch: std::f32::consts::FRAC_PI_2,
    };
    let straight = blam_tags::math::RealEulerAngles2d { yaw: 0.0, pitch: 0.0 };
    let segment = |angles| CeAntennaSegment {
        offset: vertex_rest_offset(angles, 0.05),
        color: [1.0; 4],
        rect: [0.0, 1.0, 0.25, 0.75],
        registration: [0.0, 0.25],
        scale: 0.05,
        image: 0,
    };
    let antenna = CeAntenna {
        node: 0,
        position: [0.0, 0.0, 1.0],
        forward: [0.0, 0.0, 1.0],
        segments: vec![segment(quarter), segment(straight)],
        fade: 1.0,
        images: Vec::new(),
    };
    let quads: Vec<AntennaQuad> = antenna
        .quads(None, &VIEW)
        .into_iter()
        .map(|(_, quad)| quad)
        .collect();
    assert_eq!(quads.len(), 2);
    let start = |quad: &AntennaQuad| quad.corners[0];
    let end = |quad: &AntennaQuad| quad.corners[3];
    // The first runs from the marker out along +x, about its height.
    assert!((start(&quads[0])[0]).abs() < 1e-6);
    assert!((end(&quads[0])[0] - 0.05).abs() < 1e-5, "{:?}", end(&quads[0]));
    // Square to the eye's ray, the sprite's width tilts it a little in z,
    // but nowhere near the 0.05 a link up the marker would climb.
    assert!((end(&quads[0])[2] - 1.0).abs() < 0.02);
    // The second starts where the first's link ends and keeps on along +x.
    assert!((start(&quads[1])[0] - 0.05).abs() < 1e-5, "{:?}", start(&quads[1]));
    assert!((end(&quads[1])[0] - 0.1).abs() < 1e-5, "{:?}", end(&quads[1]));
    assert!((end(&quads[1])[2] - 1.0).abs() < 0.02);
}
