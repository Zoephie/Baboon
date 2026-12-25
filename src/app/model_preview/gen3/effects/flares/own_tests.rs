//! Tests of `crate::app::model_preview::gen3::effects::flares` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
use std::sync::Arc;
use blam_sim::render::render_lens_flares_halo4::{H4FlareInput, bare_flare, bare_reflection};
use blam_sim::render::render_view::PartFollow;
use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::effects::lens_flares::{FlareCurve, FlarePass, FlareRules, OcclusionOffset};
use blam_sim::effects::lens_flares_halo4::{H4FlareView, H4LensFlare, H4Reflection};
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;

use blam_sim::effects::lens_flares_gen3::*;

/// The games whose flares are read here.
const GAMES: [&FlareRules; 3] = [&FlareRules::HALO3, &FlareRules::ODST, &FlareRules::REACH];

/// WP16a-30: a `root` (or unnamed) flare hangs once on node 0, even beside a
/// marker named `root` (H3 Sapien 0x14085F990, ODST 0x1408D4820, Reach
/// 0x140BDC940); any other name needs its marker.
#[test]
fn a_root_flare_hangs_on_node_zero_not_on_a_root_marker() {
    let root_marker = RenderModelPreviewMarker {
        name: "root".to_owned(),
        node_index: 3,
        position: [1.0, 2.0, 3.0],
        axes: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        scale: 1.0,
        only_under: Some(("body".to_owned(), "base".to_owned())),
    };
    let light = |x: f32| RenderModelPreviewMarker {
        name: "light".to_owned(),
        position: [x, 0.0, 0.0],
        ..root_marker.clone()
    };
    let markers = [light(1.0), root_marker.clone(), light(2.0)];
    let root = flare_attachment_markers(&markers, "root");
    assert_eq!(root.len(), 1);
    assert_eq!(root[0].node_index, 0);
    assert_eq!(root[0].position, [0.0; 3]);
    assert!(root[0].only_under.is_none());
    assert_eq!(
        flare_attachment_markers(&[], "root").len(),
        1,
        "no markers at all still hangs on node 0"
    );
    let lights = flare_attachment_markers(&markers, "light");
    assert_eq!(
        lights.iter().map(|marker| marker.position[0]).collect::<Vec<_>>(),
        [1.0, 2.0],
        "one on each marker of the name"
    );
    assert!(flare_attachment_markers(&markers, "lamp").is_empty());
}

/// The brightness left of a half hidden flare: its falloff function's, taken
/// twice in Halo 3 (H3 Sapien 0x140836330) and once in the others.
#[test]
fn a_half_hidden_flare_follows_its_falloff_table() {
    use blam_render::render::render_lens_flares_halo4::occluded;
    use blam_tags::math::periodic_functions::transition_function_evaluate;
    // `0x1808A0E70`'s row 4 in `halo3.dll`: 10 of 255 at entry 460.
    let hidden = transition_function_evaluate(4, 460.0 / 1023.0);
    assert!((hidden - 10.0 / 255.0).abs() < 0.01, "{hidden}");
    for (rules, times) in GAMES.into_iter().zip([2, 1, 1]) {
        let left = |falloff_function: u8, visibility: f32| {
            let flare = H4LensFlare { falloff_function, ..distant_flare(rules, [0.0; 2]) };
            let draws = flare.reflection_draws(whole(&flare), None, &ahead(100.0));
            let drawn = occluded(&draws, flare.occlusion_rule(), visibility);
            drawn.first().map(|draw| draw.modulation[2])
        };
        let once = |share: f32| transition_function_evaluate(4, share);
        let eased = if times == 2 { once(once(0.75)) } else { once(0.75) };
        assert_eq!(left(4, 0.75), Some(eased), "{rules:?}");
        assert_eq!(left(4, 1.0), Some(1.0), "{rules:?}");
        assert_eq!(left(0, 0.5), Some(0.5), "linear takes no table: {rules:?}");
        assert_eq!(left(0, 0.05), None, "too little to draw: {rules:?}");
    }
}

/// The share of a flare its occlusion patch covers: the whole of a speck, its
/// inner share once its box is 600 pixels round (H3 Sapien 0x140836330, Reach
/// 0x140B93860), or the inner share at any size: ODST's rule, and the others'
/// for `use simple occlusion box test`.
#[test]
fn a_flare_occludes_against_its_inner_share_only_once_it_is_large() {
    for (rules, always) in GAMES.into_iter().zip([false, true, false]) {
        let covered = |simple: bool, size: f32| {
            let mut flare = H4LensFlare { inner_scale: 0.25, ..distant_flare(rules, [0.0; 2]) };
            flare.flags.simple_occlusion_box = simple;
            let patch = flare.occlusion_patch(whole(&flare), None, &ahead(size)).expect("a patch");
            patch.corners[2][0] / 5.0
        };
        // Ten units off, a flare of a unit is a tenth of the view across.
        for (size, share) in [(1500.0, 0.625), (3000.0, 0.25), (9000.0, 0.25)] {
            assert_eq!(covered(false, size), if always { 0.25 } else { share }, "{rules:?} at {size}");
            assert_eq!(covered(true, size), 0.25, "{rules:?} at {size}");
        }
        assert_eq!(covered(false, 3.0) > 0.99, !always, "{rules:?}");
    }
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
        assert!(matches!(flare.reflections[0].radius, FlareCurve::Function(_)));
        assert_eq!(flare.inner_scale, 0.075, "a number");
    }
    if let Some(halo3) = kit_source(blam_tags::game::GameId::Halo3) {
        let path = "objects\\vehicles\\warthog\\fx\\running\\headlights";
        let flare = read_h3_flare(
            &crate::app::model_preview::load::reader::TagReader::new(&halo3),
            path,
        )
        .unwrap();
        assert!(matches!(flare.reflections[0].radius, FlareCurve::Bounds([0.15, 0.25])), "{:?}", flare.reflections[0]);
        assert_eq!(flare.reflections[0].pass, FlarePass::Legacy);
        assert_eq!(flare.inner_scale, 0.125, "`1/8`, an option");
        // A flare made for the MCC has curves and no bounds, and each
        // reflection a map of its own.
        let curved = "levels\\multi\\s3d_sky_bridgenew\\shaders\\lighting\\flare_projector_illum";
        let flare = read_h3_flare(
            &crate::app::model_preview::load::reader::TagReader::new(&halo3),
            curved,
        )
        .unwrap();
        assert_eq!((flare.reflections.len(), flare.images.len()), (3, 3));
        for reflection in &flare.reflections {
            assert!(matches!(reflection.radius, FlareCurve::Function(_)), "{reflection:?}");
            assert!(matches!(reflection.brightness, FlareCurve::Function(_)), "{reflection:?}");
            assert_eq!(reflection.pass, FlarePass::Upright);
        }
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
            assert_eq!(flare.offset_direction, direction, "{path}");
        }
    }
}

/// A flare of one reflection half a unit in radius whatever its scale, which
/// its distance scales.
fn distant_flare(rules: &'static FlareRules, far_fade: [f32; 2]) -> H4LensFlare {
    let mut reflection = H4Reflection {
        radius: FlareCurve::Bounds([0.5; 2]),
        ..bare_reflection()
    };
    reflection.flags.radius_by_distance = true;
    H4LensFlare {
        rules,
        far_fade,
        inner_scale: 1.0,
        reflections: vec![reflection],
        ..bare_flare()
    }
}

/// `flare` on an object 10 units ahead of the eye, with no function to scale
/// it.
fn hung(flare: H4LensFlare) -> Gen3FlareAt {
    Gen3FlareAt {
        object: 0,
        node: 0,
        position: [0.0, 10.0, 0.0],
        forward: [0.0, -1.0, 0.0],
        only_under: None,
        scale_by: String::new(),
        secondary_by: String::new(),
        change_color: None,
        by_effect: None,
        event: None,
        flare: Arc::new(flare),
        light: None,
        follow: PartFollow::Turned,
    }
}

/// What [`hung`]'s flare draws from: no values or bones, at time 0.
fn whole(flare: &H4LensFlare) -> H4FlareInput {
    hung(flare.clone()).input(None, &[[1.0; 3]; 4], None, 0.0, 0.0)
}

/// From the origin along y, a right angle across a square view `size` pixels
/// a side.
fn ahead(size: f32) -> H4FlareView<'static> {
    fn project([x, depth, z]: [f32; 3]) -> Option<([f32; 2], [f32; 2])> {
        (depth > 0.0).then(|| ([x / depth, z / depth], [1.0; 2]))
    }
    H4FlareView {
        eye: [0.0; 3],
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        viewport: [size; 2],
        project: &project,
    }
}

#[test]
fn an_occlusion_patch_is_as_wide_as_the_flare_it_gates() {
    for rules in GAMES {
        let flare = distant_flare(rules, [0.0; 2]);
        let patch = flare
            .occlusion_patch(whole(&flare), None, &ahead(100.0))
            .expect("a patch");
        assert_eq!(patch.corners[2], [5.0, 10.0, 5.0], "the radius times the distance: {rules:?}");
        let drawn = flare.reflection_draws(whole(&flare), None, &ahead(100.0));
        assert_eq!(drawn.len(), 1);
        // The corner's place on screen, sized before or after its turn.
        let [width, height, across, up] = drawn[0].draw.scale;
        assert_eq!([width * across, height * up], [0.5; 2], "{rules:?}");
    }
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
        fn age(&self, time: f32, onset: f32) -> f32 {
            time - onset
        }
        fn moves(&self) -> bool {
            self.0
        }
    }
    let with = |moving: bool| Gen3FlareAt {
        light: Some(Arc::new(Light(moving))),
        ..hung(distant_flare(&FlareRules::HALO3, [0.0; 2]))
    };
    assert!(with(true).animates());
    assert!(!with(false).animates());
}

#[test]
fn a_flare_faded_out_tests_no_patch() {
    // Past its far fade's end at 10 units: nothing drawn, nothing tested.
    for rules in GAMES {
        let flare = distant_flare(rules, [2.0, 5.0]);
        assert!(flare.reflection_draws(whole(&flare), None, &ahead(100.0)).is_empty(), "{rules:?}");
        assert!(flare.occlusion_patch(whole(&flare), None, &ahead(100.0)).is_none(), "{rules:?}");
    }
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
