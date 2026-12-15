//! Tests of `crate::app::model_preview::reach::shadow` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_tags::TagFile;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::object_block;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::unit_or_unchanged;

#[allow(unused_imports)]
use blam_sim::render::render_lightmap_shadows_reach::*;
use crate::app::model_preview::harness::kit::kit_source;
use crate::core::game::GameId;

fn inside(point: Vector) -> bool {
    hull_planes()
        .iter()
        .all(|plane| dot([plane[0], plane[1], plane[2]], point) <= plane[3] + 1e-4)
}

#[test]
fn the_hull_holds_its_middle_and_not_its_bevelled_corner() {
    assert!(inside([0.0, 0.0, 0.0]));
    assert!(inside([0.99, 0.0, 0.0]) && inside([-0.99, 0.0, 0.0]));
    assert!(!inside([1.1, 0.0, 0.0]) && !inside([0.0, 1.1, 0.0]));
    assert!(!inside([0.0, 0.95, 0.95]), "the octagon cuts the corners");
    assert!(inside([0.9, 0.95, 0.0]), "full width at the far end");
    assert!(!inside([-0.95, 0.95, 0.0]), "the near end is bevelled");
    for vertex in HULL_VERTICES {
        assert!(inside(vertex), "{vertex:?} on the hull");
    }
}

#[test]
fn the_map_takes_the_sphere_from_the_light_plane_back() {
    let camera = ReachShadowCamera::new([0.1066, 0.6032, -0.7905], [1.0, 2.0, 3.0], 1.0, 300.0);
    let clip = |point: Vector| {
        let m = &camera.view_projection;
        std::array::from_fn::<f32, 3, _>(|column| {
            (0..3)
                .map(|row| point[row] * m[row * 4 + column])
                .sum::<f32>()
                + m[12 + column]
        })
    };
    let d = camera.direction;
    // The sphere runs from the light plane two radii into a box three
    // radii (and a little) deep.
    let near = clip(std::array::from_fn(|axis| [1.0, 2.0, 3.0][axis] - d[axis]));
    let far_point = clip(std::array::from_fn(|axis| [1.0, 2.0, 3.0][axis] + d[axis]));
    assert!(
        (near[2] + 1.0).abs() < 1e-4,
        "the light plane is the sphere's near side: {near:?}"
    );
    assert!(
        far_point[2] > near[2] && far_point[2] < 1.0,
        "{far_point:?}"
    );
    let middle = clip([1.0, 2.0, 3.0]);
    assert!(
        middle[0].abs() <= 2.0 / camera.pixels as f32
            && middle[1].abs() <= 2.0 / camera.pixels as f32
    );
    assert_eq!(camera.pixels, 600);
}

#[test]
fn resolution_picks_the_filter() {
    let camera = |diameter| ReachShadowCamera::new([0.0, 0.0, -1.0], [0.0; 3], 1.0, diameter);
    assert_eq!(camera(100.0).filter(), ReachShadowFilter::Point);
    assert_eq!(camera(300.0).filter(), ReachShadowFilter::Bilinear);
    assert_eq!(camera(4.0).pixels, 32, "the floor, doubled");
    assert_eq!(camera(5000.0).pixels, 1024, "the ceiling, doubled");
    assert_eq!(
        camera(5000.0).filter(),
        ReachShadowFilter::Fancy,
        "by the size on screen, not the clamped map"
    );
}

/// With `BLAM_TEST_HREK`: the Spartan casts on its model's own biases
/// (its slope's 81° handed over as 1.414 rad, `model_postprocess`; the
/// raw 81 is the control), and the assault rifle, a weapon left at
/// `default`, does not.
#[test]
fn the_kits_spartan_casts_and_its_rifle_does_not() {
    use crate::app::export::geometry::load_referenced_tag_from_source;
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let load = |path: &str, extension: &str, group: &[u8; 4]| {
        load_referenced_tag_from_source(&source, path, extension, *group).unwrap()
    };
    let spartan = "objects\\characters\\spartans\\spartans";
    let caster = reach_shadow_caster(
        &load(spartan, "biped", b"bipd"),
        &load(spartan, "model", b"hlmt"),
    );
    let caster = caster.expect("the spartan casts");
    assert_eq!(caster.depth_bias, 0.002);
    assert!((caster.slope_bias - 1.413_716_7).abs() < 1e-5, "{}", caster.slope_bias);
    assert_ne!(caster.slope_bias, 81.0, "the raw degrees: the control");
    let rifle = "objects\\weapons\\rifle\\assault_rifle\\assault_rifle";
    assert_eq!(
        reach_shadow_caster(
            &load(rifle, "weapon", b"weap"),
            &load(rifle, "model", b"hlmt")
        ),
        None
    );
}

#[test]
fn bipeds_and_vehicles_cast_by_default() {
    assert!(casts("default", *b"bipd") && casts("default", *b"vehi"));
    assert!(!casts("default", *b"weap") && !casts("default", *b"scen"));
    assert!(casts("always", *b"weap") && !casts("always", *b"eqip"));
    assert!(!casts("never", *b"bipd") && !casts("blur", *b"bipd"));
}
