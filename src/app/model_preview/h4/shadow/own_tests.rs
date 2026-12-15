//! Tests of `crate::app::model_preview::h4::shadow` that read through the preview (its kits and reader).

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
use blam_sim::render::render_lightmap_shadows_halo4::*;
use crate::app::model_preview::harness::kit::kit_source;
use crate::core::game::GameId;

#[test]
fn bipeds_vehicles_weapons_and_crates_cast_by_default() {
    assert_eq!(shadow_type("default", *b"bipd"), ShadowType::DynamicAndLightmap);
    assert_eq!(
        shadow_type("default", *b"weap"),
        ShadowType::LightmapBlob,
        "weapons and crates take the blob shadow"
    );
    assert_eq!(
        shadow_type("default", *b"mach"),
        ShadowType::Dynamic,
        "a machine's shadow is dynamic, not this one"
    );
    assert!(!ShadowType::Dynamic.has_lightmap() && ShadowType::Dynamic.has_dynamic());
    assert!(ShadowType::DynamicAndLightmap.has_lightmap() && ShadowType::DynamicAndLightmap.has_dynamic());
    assert!(ShadowType::Lightmap.has_lightmap() && !ShadowType::Lightmap.has_dynamic());
    assert!(ShadowType::LightmapBlob.has_lightmap() && !ShadowType::LightmapBlob.has_dynamic());
    assert!(!ShadowType::None.has_lightmap() && !ShadowType::None.has_dynamic());
    assert_eq!(shadow_type("default", *b"scen"), ShadowType::None);
    assert_eq!(shadow_type("always", *b"scen"), ShadowType::DynamicAndLightmap);
    assert_eq!(shadow_type("always", *b"eqip"), ShadowType::None);
    assert_eq!(shadow_type("never", *b"bipd"), ShadowType::None);
}

/// The sphere sits in the box: its top on the light plane at clip depth
/// -1, its bottom inside, its middle at the map's centre.
#[test]
fn the_box_holds_the_sphere_from_the_light_plane_down() {
    let center = [1.0, 2.0, 3.0];
    let camera = H4ShadowCamera::new(H4ShadowCamera::DOWN, center, 0.5);
    let clip = |point: Vector| {
        let m = &camera.view_projection;
        std::array::from_fn::<f32, 3, _>(|column| {
            (0..3)
                .map(|row| point[row] * m[row * 4 + column])
                .sum::<f32>()
                + m[12 + column]
        })
    };
    let top = clip([1.0, 2.0, 3.5]);
    let bottom = clip([1.0, 2.0, 2.5]);
    assert!((top[2] + 1.0).abs() < 1e-5, "{top:?}");
    assert!(bottom[2] > -1.0 && bottom[2] < 1.0, "{bottom:?}");
    let middle = clip(center);
    assert!(
        middle[0].abs() < 1e-5 && middle[1].abs() < 1e-5,
        "{middle:?}"
    );
    let side = clip([1.5, 2.0, 3.0]);
    assert!(
        (side[0].abs().max(side[1].abs()) - 1.0).abs() < 1e-5,
        "the sphere's edge at the map's: {side:?}"
    );
    assert_eq!(camera.pixels, 264);
}

#[test]
fn the_shadow_direction_turns_into_the_normal_buffers_space() {
    let camera = H4ShadowCamera::new(H4ShadowCamera::DOWN, [0.0; 3], 1.0);
    let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    assert_eq!(camera.direction_in(&identity), [-0.0, -0.0, 1.0]);
    // A camera whose rows swap y and z.
    let swapped = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0];
    assert_eq!(camera.direction_in(&swapped), [-0.0, 1.0, -0.0]);
}

/// The Chief casts as a biped; the assault rifle, a weapon left at
/// `default`, casts the blob shadow.
#[test]
fn the_kits_chief_and_rifle_cast() {
    use crate::app::export::geometry::load_referenced_tag_from_source;
    let Some(source) = kit_source(GameId::Halo4) else {
        return;
    };
    let load = |path: &str, extension: &str, group: &[u8; 4]| {
        load_referenced_tag_from_source(&source, path, extension, *group).unwrap()
    };
    let chief = load(
        "objects\\characters\\storm_masterchief\\storm_masterchief",
        "biped",
        b"bipd",
    );
    assert_eq!(
        h4_shadow_caster(&chief),
        Some(H4ShadowCaster { blob: false })
    );
    let rifle = load(
        "objects\\weapons\\rifle\\storm_assault_rifle\\storm_assault_rifle",
        "weapon",
        b"weap",
    );
    assert_eq!(
        h4_shadow_caster(&rifle),
        Some(H4ShadowCaster { blob: true })
    );
}
