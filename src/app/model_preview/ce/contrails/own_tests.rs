//! Tests of `crate::app::model_preview::ce::contrails` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::attachments_of;
#[allow(unused_imports)]
use std::sync::Arc;
#[allow(unused_imports)]
use blam_tags::bitmap::BitmapDefinition;
#[allow(unused_imports)]
use blam_tags::{TagFile, TagStruct};
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::ContrailScales;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::ContrailSequence;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::contrail_fade;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::contrail_frames;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::points_due;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::spread_point;
#[allow(unused_imports)]
use blam_sim::effects::contrails_common::trim_done_tail;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::function_slot_of;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::render::render_view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use blam_sim::game::game_clock::SimClock;
#[allow(unused_imports)]
use blam_sim::game::game_clock::frame_steps;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use blam_sim::objects::object_markers_halo1::CeObjectMarkers;
#[allow(unused_imports)]
use blam_sim::math::random_math_halo1::CeRandom;
#[allow(unused_imports)]
use blam_sim::game::game_time_halo1::PRE_ROLL;
#[allow(unused_imports)]
use blam_sim::render::render_blend_halo1::FramebufferBlend;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_options_halo1::CeOption;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_options_halo1::FadeMode;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::argb_alpha_first;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::unit_or_up;
#[allow(unused_imports)]
use blam_sim::physics::point_physics::PointPhysics;

#[allow(unused_imports)]
use blam_sim::effects::contrails_halo1::*;

/// With `BLAM_TEST_HCEEK`: the Banshee's `wingtip` contrail hangs on the
/// markers of the permutation its body shows (`model_get_marker_by_name`
/// skips the others): two of the four, and the damaged pair once that
/// permutation is picked.
#[test]
fn a_contrail_hangs_on_the_shown_permutations_markers() {
    use crate::app::model_preview::harness::kit::{kit_preview_with, kit_root};
    use blam_sim::models::render_model_markers::ModelRegionSelection;
    use crate::app::model_preview::load::PreviewLoadSettings;
    use crate::core::game::GameId;
    let Some(root) = kit_root(GameId::HaloCe) else {
        return;
    };
    let wingtips = |permutation: Option<&str>| {
        let mut settings = PreviewLoadSettings::default();
        settings.ce.picks = permutation.map(|permutation| {
            [(
                "__unnamed".to_owned(),
                ModelRegionSelection {
                    enabled: true,
                    permutation: permutation.to_owned(),
                },
            )]
            .into()
        });
        let data = kit_preview_with(
            &root,
            GameId::HaloCe,
            "vehicles\\banshee\\banshee",
            "vehicle",
            *b"vehi",
            &settings,
        );
        let markers: Vec<[f32; 3]> = data.preview.ce.contrails[0]
            .markers
            .iter()
            .map(|(_, position, _)| *position)
            .collect();
        let wingtip: Vec<(String, [f32; 3])> = data
            .preview
            .markers
            .iter()
            .filter(|marker| marker.name == "wingtip")
            .map(|marker| (marker.only_under.clone().unwrap().1, marker.position))
            .collect();
        (markers, wingtip)
    };
    let (base, every) = wingtips(None);
    assert_eq!(every.len(), 4, "the model has two pairs");
    assert_eq!(base.len(), 2, "the shown permutation's pair alone");
    let of = |permutation: &str| -> Vec<[f32; 3]> {
        every
            .iter()
            .filter(|(at, _)| *at == permutation)
            .map(|(_, position)| *position)
            .collect()
    };
    assert_eq!(base, of("__base"));
    let (damaged, _) = wingtips(Some("~damaged"));
    assert_eq!(damaged, of("~damaged"));
}

fn state(duration: f32, transition: f32) -> PointState {
    PointState {
        duration: [duration; 2],
        transition: [transition; 2],
        physics: None,
        width: 0.1,
        colors: [[0.0; 4], [1.0; 4]],
        scaled: StateScales {
            color: true,
            ..Default::default()
        },
    }
}

#[test]
fn a_point_holds_moves_on_and_ends_at_the_last_state() {
    let states = [state(0.0, 1.0), state(0.0, 0.0)];
    let mut point = Point {
        place: [0.0; 3],
        velocity: [0.0; 3],
        state: -1,
        age: 0.0,
        inverse: 0.0,
        moving_on: true,
        done: false,
        new: true,
        density: 1.0,
    };
    let mut random = CeRandom(1);
    step_point(&mut point, &states, 0.0, 0.1, &mut random);
    assert!(point.moving_on);
    assert_eq!(point.state, 0);
    for _ in 0..12 {
        step_point(&mut point, &states, 0.0, 0.1, &mut random);
    }
    assert!(point.done);
}
