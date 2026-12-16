//! Tests of `crate::app::model_preview::gen3::effects::flares` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::ObjectAttachment;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::object_attachments;
#[allow(unused_imports)]
use std::sync::Arc;
#[allow(unused_imports)]
use blam_tags::{TagFile, TagFunction, TagStruct};
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::render::render_view::PartFollow;
#[allow(unused_imports)]
use blam_sim::render::render_view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::effects::effects::EffectTimes;
#[allow(unused_imports)]
use blam_sim::effects::effects::for_each_attached_part;
#[allow(unused_imports)]
use blam_sim::effects::effects::part_frame;
#[allow(unused_imports)]
use blam_sim::effects::effects::part_markers;
#[allow(unused_imports)]
use blam_sim::effects::effects::read_part_placement;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::FunctionValues;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::CoronaRotation;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::FlareColorCurve;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::FlareSprite;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::OcclusionOffset;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::bitmap_aspect;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::block_function;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::corona_rotation;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::occlusion_inner_scale;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_tags::math::periodic_functions::transition_function_evaluate;
#[allow(unused_imports)]
use blam_sim::math::function_definitions::tag_function_at;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::read_gen3_bitmap;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
#[allow(unused_imports)]
use crate::app::model_preview::load::reader::TagReader;
#[allow(unused_imports)]
use blam_sim::render::render_exposure::H3_RENDER_EXPOSURE;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::attached;
#[allow(unused_imports)]
use blam_tags::math::real_math::SMALLEST;
#[allow(unused_imports)]
use blam_tags::math::real_math::dot;
#[allow(unused_imports)]
use blam_tags::math::real_math::unit_by_reciprocal;
#[allow(unused_imports)]
use blam_tags::bitmap::SamplerKind;

#[allow(unused_imports)]
use blam_sim::effects::lens_flares_gen3::*;

/// WP16a-30: Halo 3 hangs a `root` (or unnamed) flare once on node 0,
/// even beside a marker named `root`; Reach takes the marker.
#[test]
fn a_halo_3_root_flare_hangs_on_node_zero_not_on_a_root_marker() {
    let root_marker = RenderModelPreviewMarker {
        name: "root".to_owned(),
        node_index: 3,
        position: [1.0, 2.0, 3.0],
        axes: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        scale: 1.0,
        only_under: Some(("body".to_owned(), "base".to_owned())),
    };
    let markers = [root_marker];
    let halo3 = flare_attachment_markers(&markers, "root", true);
    assert_eq!(halo3.len(), 1);
    assert_eq!(halo3[0].node_index, 0);
    assert_eq!(halo3[0].position, [0.0; 3]);
    assert!(halo3[0].only_under.is_none());
    let reach = flare_attachment_markers(&markers, "root", false);
    assert_eq!(reach.len(), 1);
    assert_eq!(reach[0].node_index, 3, "Reach keeps the marker");
    assert_eq!(
        flare_attachment_markers(&[], "root", true).len(),
        1,
        "no markers at all still hangs on node 0"
    );
    assert!(flare_attachment_markers(&markers, "light", true).is_empty());
}

#[test]
fn a_half_hidden_flare_follows_its_falloff_table() {
    // `0x1808A0E70`'s row 4 in `halo3.dll`: 10 of 255 at entry 460.
    let hidden = occlusion_fraction(4, true, 460.0 / 1023.0);
    assert!((hidden - 10.0 / 255.0).abs() < 0.01, "{hidden}");
    assert_eq!(occlusion_fraction(4, true, 1.0), 1.0);
    assert_eq!(
        occlusion_fraction(0, true, 0.5),
        0.5,
        "linear takes no table"
    );
    assert_eq!(
        occlusion_fraction(0, true, MINIMUM_VISIBLE),
        0.0,
        "too little to draw"
    );
    assert_eq!(
        occlusion_fraction(0, false, 0.02),
        0.02,
        "only a tested share has a floor"
    );
}

#[test]
fn a_reach_flare_occludes_against_its_inner_share_only_once_it_is_large() {
    let reach = FlareInner::Fraction(0.25);
    assert_eq!(reach.share(0.0), 1.0, "a speck tests its whole self");
    assert_eq!(reach.share(300.0), 0.625);
    assert_eq!(reach.share(600.0), 0.25);
    assert_eq!(reach.share(5000.0), 0.25);
    assert_eq!(
        FlareInner::Halved(0.25).share(5000.0),
        0.25,
        "Halo 3's ignores its size"
    );
    assert_eq!(FlareInner::Halved(0.25).share(0.0), 0.25);
}

/// `BLAM_TEST_HREK` and `BLAM_TEST_H3EK`: the kits' tags folders.
#[test]
fn reach_flares_read_their_curves_and_halo_3s_their_bounds() {
    use crate::app::model_preview::harness::kit::kit_source;
    if let Some(reach) = kit_source(blam_tags::game::GameId::HaloReach) {
        let path = "objects\\props\\human\\unsc\\light_fixture_telescoping\\fx\\wide_flare";
        let flare = read_h3_flare(
            &crate::app::model_preview::load::reader::TagReader::new(&reach),
            path,
        )
        .unwrap();
        assert!(flare.curves.is_some());
        assert!(
            matches!(flare.inner, FlareInner::Fraction(_)),
            "{:?}",
            flare.inner
        );
    }
    if let Some(halo3) = kit_source(blam_tags::game::GameId::Halo3) {
        let path = "objects\\vehicles\\warthog\\fx\\running\\headlights";
        let flare = read_h3_flare(
            &crate::app::model_preview::load::reader::TagReader::new(&halo3),
            path,
        )
        .unwrap();
        assert!(flare.curves.is_none());
        assert!(
            matches!(flare.inner, FlareInner::Halved(_)),
            "{:?}",
            flare.inner
        );
        // A Halo 3 flare with Reach-style curves still halves: the
        // field is an enum there (the sentinel constructor's eye).
        let curved = "objects\\characters\\sentinel_constructor\\fx\\eyelight";
        let flare = read_h3_flare(
            &crate::app::model_preview::load::reader::TagReader::new(&halo3),
            curved,
        )
        .unwrap();
        println!("{curved}: curves {}", flare.curves.is_some());
        assert!(matches!(flare.inner, FlareInner::Halved(_)), "{:?}", flare.inner);
    }
}

/// `BLAM_TEST_H3EK` and `BLAM_TEST_HREK`: each `occlusion offset
/// direction` reads by its option's name, as `lens_flare_render_internal`
/// uses it: toward the viewer, along the marker, or not moved. 0 is toward
/// the viewer.
#[test]
fn flares_read_their_occlusion_offset_direction() {
    use blam_tags::game::GameId;
    let kits = [
        (
            GameId::Halo3,
            [
                "fx\\cinematics\\010la_jungle_intro\\01\\hatch",
                "levels\\multi\\s3d_sky_bridgenew\\shaders\\lighting\\flare_projector_illum",
                "levels\\multi\\s3d_avalanche\\sky\\shaders\\flare_sun_ava_01",
            ],
        ),
        (
            GameId::HaloReach,
            [
                "cinematics\\070lk_credits\\fx\\slipspace_anamorphic",
                "objects\\vehicles\\human\\warthog\\fx\\running\\headlights",
                "levels\\dlc\\cex_beaver_creek\\fx\\ca_beaver_rainbow",
            ],
        ),
    ];
    let directions = [
        OcclusionOffset::TowardViewer,
        OcclusionOffset::MarkerForward,
        OcclusionOffset::None,
    ];
    for (game, paths) in kits {
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(game) else {
            continue;
        };
        for (path, direction) in paths.into_iter().zip(directions) {
            let flare = read_h3_flare(
                &crate::app::model_preview::load::reader::TagReader::new(&source),
                path,
            )
            .unwrap_or_else(|| panic!("{path}"));
            assert_eq!(flare.occlusion_offset_direction, direction, "{path}");
        }
    }
}

/// A Halo 3 flare at 10 units ahead of the eye, scaled by distance,
/// radius 0.5 whatever its scale.
fn distant_flare(far_fade: [f32; 2]) -> Gen3FlareAt {
    use blam_sim::bitmaps::bitmap_images::Image;
    use blam_sim::bitmaps::bitmap_images::ImageTexels;
    use blam_sim::bitmaps::bitmap_texels::TextureImage;
    let image = Arc::new(Image::Flat(TextureImage {
        rgba: Arc::new(vec![0; 4].into()),
        width: 1,
        height: 1,
        repeat_x: true,
        repeat_y: true,
        scale: [1.0, 1.0],
    }));
    let flare = Gen3Flare {
        cones: [0.0, 0.0],
        near_fade: [0.0, 0.0],
        far_fade,
        tests_occlusion: true,
        falloff: 0,
        occlusion_offset: 0.0,
        occlusion_offset_direction: OcclusionOffset::None,
        inner: FlareInner::Halved(1.0),
        curves: None,
        rotation_offset: 0.0,
        radius: [0.5, 0.5],
        brightness: [1.0, 1.0],
        color: [1.0; 3],
        modulation: 0.0,
        tint_power: 0.0,
        aspect: [1.0, 1.0],
        time_brightness: None,
        age_brightness: None,
        time_rotation: None,
        age_rotation: None,
        time_color: None,
        age_color: None,
        rotation_function: CoronaRotation::None,
        rotation_scale: 0.0,
        rotates_from_center: false,
        radius_by_distance: true,
        radius_by_occlusion: false,
        ignores_external_color: false,
        bitmap: (image, ImageTexels::Linear, None),
    };
    Gen3FlareAt {
        object: 0,
        node: 0,
        position: [0.0, 10.0, 0.0],
        forward: [0.0, -1.0, 0.0],
        only_under: None,
        scale_by: String::new(),
        secondary_by: String::new(),
        by_effect: None,
        event: None,
        flare: Arc::new(flare),
        light: None,
        follow: PartFollow::Turned,
    }
}

const AHEAD: ViewFrame = ViewFrame {
    eye: [0.0; 3],
    forward: [0.0, 1.0, 0.0],
    right: [1.0, 0.0, 0.0],
    up: [0.0, 0.0, 1.0],
};

/// No light, values or bones, seen from [`AHEAD`] at time 0.
fn ahead() -> Gen3FlareFrame<'static> {
    Gen3FlareFrame {
        light: None,
        values: None,
        bones: None,
        view: &AHEAD,
        time: 0.0,
    }
}

#[test]
fn a_halo_3_occlusion_patch_is_as_wide_as_the_flare_it_gates() {
    let at = distant_flare([0.0, 0.0]);
    let patch = at
        .occlusion_patch(ahead(), &|_, _| 0.0)
        .expect("a patch");
    let drawn = at
        .sprite(ahead(), 1.0, 0)
        .expect("a sprite");
    assert_eq!(patch.extent, [5.0, 5.0], "the radius times the distance");
    assert_eq!(patch.extent, drawn.extent);
}

/// A light's own flare keeps the preview drawing while its light comes
/// on and goes out, though nothing of the flare's own moves.
#[test]
fn a_flare_moves_with_a_light_that_moves() {
    #[derive(Debug)]
    struct Light(bool);
    impl FlareLight for Light {
        fn state(
            &self,
            _: Option<&FunctionValues>,
            _: &[[f32; 3]; 4],
            _: f32,
            _: f32,
        ) -> Option<([f32; 3], f32)> {
            Some(([1.0; 3], 1.0))
        }
        fn moves(&self) -> bool {
            self.0
        }
    }
    let with = |moving: bool| Gen3FlareAt {
        light: Some(Arc::new(Light(moving))),
        ..distant_flare([0.0, 0.0])
    };
    assert!(with(true).animates());
    assert!(!with(false).animates());
}

#[test]
fn a_flare_faded_out_tests_no_patch() {
    // Past its far fade's end at 10 units: nothing drawn, nothing tested.
    let at = distant_flare([2.0, 5.0]);
    assert!(at.sprite(ahead(), 1.0, 0).is_none());
    assert!(
        at.occlusion_patch(ahead(), &|_, _| 0.0)
            .is_none()
    );
}

#[test]
fn an_effects_flare_burns_whole_while_its_function_is_on() {
    let whole = Gen3EffectScale { scaled: false };
    assert_eq!(whole.of(0.0), 0.0);
    assert_eq!(whole.of(0.25), 1.0);
    let scaled = Gen3EffectScale { scaled: true };
    assert_eq!(scaled.of(0.0), 0.0);
    assert_eq!(scaled.of(0.25), 0.25);
}
