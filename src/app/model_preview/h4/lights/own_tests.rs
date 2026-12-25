//! Tests of `crate::app::model_preview::h4::lights` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
use std::f32::consts::PI;
use std::sync::Arc;
use blam_tags::TagFunction;
use blam_sim::math::function_definitions::NamedFunction;
use blam_sim::objects::object_functions::FunctionValues;

use blam_sim::objects::object_lights_halo4::*;

/// `EffectsSubmitCheapAttachment`'s camera fade: no distances, whole;
/// a near fade distance of 2 dark at 2 and whole from 4; a far fade from
/// 8 to 10 half at 9 and dark past 10; at or under 1e-4, dropped (0).
/// The control: the same distances with no fades stay whole.
#[test]
fn effect_cheap_lights_fade_from_the_camera() {
    assert_eq!(cheap_light_fade([0.0; 3], 50.0), 1.0);
    assert_eq!(cheap_light_fade([2.0, 0.0, 0.0], 2.0), 0.0);
    assert!((cheap_light_fade([2.0, 0.0, 0.0], 3.0) - 0.5).abs() < 1e-6);
    assert_eq!(cheap_light_fade([2.0, 0.0, 0.0], 5.0), 1.0);
    assert!((cheap_light_fade([0.0, 8.0, 10.0], 9.0) - 0.5).abs() < 1e-6);
    assert_eq!(cheap_light_fade([0.0, 8.0, 10.0], 11.0), 0.0);
    assert_eq!(cheap_light_fade([0.0, 8.0, 10.0], 9.99999), 0.0, "1e-4 or less is not drawn");
    for d in [2.0, 3.0, 9.0, 11.0] {
        assert_eq!(cheap_light_fade([0.0; 3], d), 1.0, "the control at {d}");
    }
}
use crate::app::model_preview::harness::kit::kit_source;
use crate::core::game::GameId;

fn lit(physical: bool, spot: bool) -> H4LitLight {
    H4LitLight {
        physical,
        spot,
        specular: 0.0,
        diffuse: 1.0,
        position: [1.0, 2.0, 3.0],
        forward: [0.0, 0.0, -1.0],
        up: [1.0, 0.0, 0.0],
        color: [2.0, 1.0, 0.5],
        start: 1.0,
        end: 5.0,
        outer: 60f32.to_radians(),
        inner: 30f32.to_radians(),
    }
}

/// An artistic light whose start is at its end still hands the shader
/// finite constants, rather than infinities that turn to NaN there.
#[test]
fn an_artistic_light_with_no_ramp_has_finite_constants() {
    let light = H4LitLight {
        start: 5.0,
        end: 5.0,
        ..lit(false, true)
    };
    let c = light.constants(&IDENTITY, [0.0; 3], 0.5);
    assert!(c.iter().flatten().all(|value| value.is_finite()), "{c:?}");
}

fn attached(tag: H4LightTag) -> H4Light {
    H4Light {
        object: 0,
        node: 0,
        marker: String::new(),
        position: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        only_under: None,
        scale_by: String::new(),
        change_color: None,
        lone_weapon: false,
        tag: Arc::new(tag),
        tick_rate: blam_sim::game::game_rules::MCC_TICK_RATE,
    }
}

/// A constant `value` with no input or range named.
fn constant(value: f32) -> H4LightFunction {
    let mut bytes = [0u8; 32];
    bytes[0] = 1; // Constant, unranged, scalar graph.
    bytes[4..8].copy_from_slice(&value.to_le_bytes());
    bytes[8..12].copy_from_slice(&value.to_le_bytes());
    H4LightFunction(NamedFunction {
        input: String::new(),
        range: String::new(),
        function: Arc::new(TagFunction::parse(&bytes).unwrap()),
    })
}

/// A white artistic point of intensity 1 that ends at 5, its cone wide
/// open, with no colour interpolation.
fn white_point() -> H4LightTag {
    H4LightTag {
        kind: H4LightKind::Point,
        physical: false,
        color: [1.0; 3],
        target_color: [1.0; 3],
        intensity: constant(1.0),
        end: constant(5.0),
        start: 1.0,
        inner: 90.0,
        outer: constant(180.0),
        interpolation: None,
        fade: [0.0; 2],
        screenspace: true,
        specular: 0.0,
        diffuse: 1.0,
        first_person_only: false,
        always_on_for_weapon: false,
        lens_flare: None,
        never_priority_cull: false,
        shadow_casting: false,
    }
}

/// A light the level cannot place where it stands is looked for at its
/// object, unless it casts shadows, and last an attenuation end past its
/// bounds' centre. A spot's bounds are its cone's.
#[test]
fn an_attached_light_is_looked_for_on_its_object_and_at_its_end() {
    use blam_sim::objects::light_locations::LightOwner;
    use blam_tags::math::real_math::BoundingSphere;
    let owner = LightOwner { sphere: BoundingSphere { center: [9.0, 0.0, 0.0], radius: 2.0 }, position: [8.0, 0.0, 0.0] };
    let point = attached(white_point()).search(0.0, Some(owner));
    assert_eq!((point.point, point.bounds), ([0.0; 3], BoundingSphere { center: [0.0; 3], radius: 5.0 }));
    assert_eq!((point.falls_back, point.owner, point.end), (true, Some(owner), Some([5.0, 0.0, 0.0])));
    let caster = H4LightTag { kind: H4LightKind::Spot, inner: 60.0, shadow_casting: true, ..white_point() };
    let spot = attached(caster).search(0.0, None);
    assert!(!spot.falls_back && spot.owner.is_none());
    let rim = 3.0 / 30f32.to_radians().cos();
    assert!((spot.bounds.radius - rim).abs() < 1e-4 && (spot.bounds.center[0] - rim).abs() < 1e-4, "{spot:?}");
    assert!((spot.end.expect("a tag light's end")[0] - rim - 5.0).abs() < 1e-4, "{spot:?}");
}

/// A light whose scale reads 0 gives none, `force always on` or not: the
/// game keeps a forced one alive but scales its colour to 0
/// (`light_update_state`), and `AddDatumLightToDrawList` skips it. The
/// controls: the scale at 1, and a light that names no scale.
#[test]
fn a_light_gives_none_while_its_scale_reads_0() {
    let scaled = H4Light {
        scale_by: "power".to_owned(),
        ..attached(white_point())
    };
    let at = |value: f32| -> FunctionValues { [("power".to_owned(), value)].into_iter().collect() };
    let eye = [3.0, 0.0, 0.0];
    assert!(scaled.lit(Some(&at(0.0)), &[[1.0; 3]; 4], None, 0.0, eye).is_none(), "dark at 0");
    let on = scaled
        .lit(Some(&at(1.0)), &[[1.0; 3]; 4], None, 0.0, eye)
        .expect("the control: lit at 1");
    assert_eq!(on.color, [1.0; 3]);
    assert!(
        attached(white_point()).lit(Some(&at(0.0)), &[[1.0; 3]; 4], None, 0.0, eye).is_some(),
        "the control: no scale, always lit"
    );
}

/// `AddDatumLightToDrawList` asks whether the datum's colour is too dark
/// before the colour interpolation mixes in the target colour: a light
/// tinted black by its change colour gives none even though a full
/// interpolation would hand it the white target. The control: a white
/// change colour, which the interpolation turns wholly to the target.
#[test]
fn an_interpolation_cannot_light_a_dark_light() {
    let light = H4Light {
        change_color: Some(0),
        ..attached(H4LightTag {
            target_color: [0.0, 0.0, 1.0],
            interpolation: Some(constant(1.0)),
            ..white_point()
        })
    };
    let eye = [3.0, 0.0, 0.0];
    assert!(light.lit(None, &[[0.0; 3]; 4], None, 0.0, eye).is_none(), "black before the target");
    let lit = light
        .lit(None, &[[1.0; 3]; 4], None, 0.0, eye)
        .expect("the control: a white light");
    assert_eq!(lit.color, [0.0, 0.0, 1.0], "wholly the target");
}

/// The forge's white light is a physically correct point that draws
/// from the first frame: its outer cone is the identity on
/// `game seconds + 1`, and its default colour interpolation leaves the
/// colour alone.
/// The Marines' monocle light, colour 0 in the kit, never draws.
#[test]
fn the_forge_light_draws_and_the_monocle_light_does_not() {
    let Some(source) = kit_source(GameId::Halo4) else {
        return;
    };
    let forge = read_light_tag(
        &crate::app::model_preview::load::TagReader::new(&source),
        "objects\\levels\\forge\\ff_light_white\\ff_light_white",
    )
    .unwrap();
    assert!(forge.physical && forge.kind == H4LightKind::Point);
    let lit = attached(forge.clone())
        .lit(None, &[[1.0; 3]; 4], None, 0.0, [3.0, 0.0, 0.0])
        .expect("the forge light");
    assert_eq!(lit.color, [80.0; 3]);
    assert_eq!(lit.end, 100.0);
    assert!(
        (lit.outer - 1f32.to_radians()).abs() < 1e-6,
        "{}",
        lit.outer
    );
    let monocle = read_light_tag(
        &crate::app::model_preview::load::TagReader::new(&source),
        "objects\\characters\\marine\\fx\\monocle_light",
    )
    .unwrap();
    assert!(
        attached(monocle)
            .lit(None, &[[1.0; 3]; 4], None, 0.0, [3.0, 0.0, 0.0])
            .is_none()
    );
    // A weapon on its own wants `always on for weapon`, which it lacks.
    let lone = H4Light {
        lone_weapon: true,
        ..attached(forge)
    };
    assert!(
        lone.lit(None, &[[1.0; 3]; 4], None, 0.0, [3.0, 0.0, 0.0])
            .is_none()
    );
}

/// The Jackal's sniper-eye cheap light runs on its attachment's scale
/// (`alive`), off while that is 0, and starts falling off two thirds of
/// the way out.
#[test]
fn the_jackal_eye_light_runs_on_its_scale() {
    let Some(source) = kit_source(GameId::Halo4) else {
        return;
    };
    let light = H4CheapLight {
        scale_by: "alive".to_owned(),
        ..read_cheap_light(
            &crate::app::model_preview::load::TagReader::new(&source),
            "objects\\characters\\storm_jackal\\fx\\sniper_eye",
        )
        .unwrap()
    };
    assert!(!light.on_time);
    assert!(
        light.lit(None, &[[1.0; 3]; 4], None, 0.0).is_none(),
        "a scale no one answers reads 0"
    );
    let mut values = FunctionValues::default();
    values.insert("alive".to_owned(), 1.0);
    let lit = light
        .lit(Some(&values), &[[1.0; 3]; 4], None, 0.0)
        .expect("lit while alive");
    assert!(!lit.physical && lit.diffuse == 1.0 && lit.specular == 0.0);
    assert!(
        (lit.start - lit.end * 0.66).abs() < 1e-5,
        "{} {}",
        lit.start,
        lit.end
    );
}

const IDENTITY: [[f32; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// The artistic falloff `saturate(c5.x + d·c5.y)` is 1 at the start and
/// 0 at the end; a spot's `saturate(dot·c5.w + c5.z)` is 1 inside the
/// inner cone and 0 at the outer.
#[test]
fn an_artistic_light_falls_off_from_its_start_to_its_end_and_across_its_cone() {
    let c = lit(false, true).constants(&IDENTITY, [0.0; 3], 0.5);
    let falloff = |d: f32| (c[5][0] + d * c[5][1]).clamp(0.0, 1.0);
    assert!(
        (falloff(1.0) - 1.0).abs() < 1e-5
            && falloff(5.0).abs() < 1e-5
            && (falloff(3.0) - 0.5).abs() < 1e-5
    );
    let cone = |angle: f32| (angle.to_radians().cos() * c[5][3] + c[5][2]).clamp(0.0, 1.0);
    assert!(
        (cone(15.0) - 1.0).abs() < 1e-4 && cone(30.0).abs() < 1e-4,
        "{} {}",
        cone(15.0),
        cone(30.0)
    );
    assert_eq!(
        &c[4],
        &[1.0, 0.5, 0.25, SPOT_POWER],
        "the colour takes the exposure"
    );
    assert_eq!(&c[6][..3], &[1.0, 2.0, 3.0], "camera to light");
    assert_eq!(
        &c[9][..3],
        &[0.0, 0.0, -1.0],
        "a spot shines along its marker"
    );
    assert_eq!(c[13], [1.0, 0.0, 0.0, 1.0 / PI]);
}

/// Shader 204 ends where `sqrt(max|rgb| / π)` says, and its colour takes
/// a further `1/π`; a point has no cone, whatever its tag's angles.
#[test]
fn a_physically_correct_point_ends_at_its_physical_radius() {
    let light = lit(true, false);
    let c = light.constants(&IDENTITY, [0.0; 3], 0.5);
    assert!((c[5][0] - (2.0 / PI).sqrt()).abs() < 1e-6);
    assert!((c[4][0] - 1.0 / PI).abs() < 1e-6);
    assert_eq!((c[5][2], c[5][3]), (0.0, f32::MAX), "no cutoff");
    assert_eq!(&c[9][..3], &[1.0, 0.0, 0.0], "the world's forward");
    assert_eq!(light.technique(), 0);
    assert_eq!(lit(false, true).technique(), TECHNIQUE_SPOT);
    let wide = H4LitLight {
        outer: PI,
        specular: 1.0,
        ..lit(false, true)
    };
    assert_eq!(
        wide.technique(),
        TECHNIQUE_SPECULAR,
        "a cone open to a half space has no spot falloff"
    );
}

/// The pixel-to-world matrix goes in as columns, as `mul(clip, M)` reads
/// its rows of `c0..c3`.
#[test]
fn the_pixel_to_world_registers_are_its_columns() {
    let mut matrix = IDENTITY;
    matrix[0][3] = 7.0;
    let c = lit(false, false).constants(&matrix, [0.0; 3], 1.0);
    assert_eq!(c[3], [7.0, 0.0, 0.0, 1.0]);
    assert_eq!(c[0], [1.0, 0.0, 0.0, 0.0]);
}

#[test]
fn a_light_adds_while_any_channel_is_lit_and_takes_away_otherwise() {
    assert_eq!(lit(false, false).blend(), H4LightBlend::Add);
    let dark = H4LitLight {
        color: [-1.0, 0.0, -0.5],
        ..lit(false, false)
    };
    assert_eq!(dark.blend(), H4LightBlend::Subtract);
    assert!(too_dark([0.00003, -0.00003, 0.00003]));
    assert!(!too_dark([0.0, -0.001, 0.0]));
}
