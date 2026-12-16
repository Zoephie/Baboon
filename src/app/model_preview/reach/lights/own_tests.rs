//! Tests of `crate::app::model_preview::reach::lights` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use std::sync::Arc;
#[allow(unused_imports)]
use blam_tags::{TagFile, TagFunction};
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag_labelled;
#[allow(unused_imports)]
use blam_sim::math::function_definitions::NamedFunction;
#[allow(unused_imports)]
use blam_sim::math::function_definitions::tag_function_at;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::FunctionValues;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::object_value;
#[allow(unused_imports)]
use blam_sim::objects::light_definitions::SHADOWS_AND_GELS;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::attached;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::AttachedLightReaders;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::ObjectAttachment;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::Placement;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::read_attached_lights;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_tags::math::real_math::cross;
#[allow(unused_imports)]
use blam_tags::math::real_math::unit_unless_under_micro;

#[allow(unused_imports)]
use blam_sim::objects::object_lights_reach::*;

#[test]
fn a_sphere_has_no_cone_and_a_frustum_closes_at_half_its_angle() {
    assert_eq!(cone(false, 1.0, 0.5), [-2.0, 1.0]);
    let [cutoff, ratio] = cone(true, 1.0, 0.5);
    assert!((cutoff - 0.5f32.cos()).abs() < 1e-6);
    assert!((ratio - 1.0 / (0.25f32.cos() - 0.5f32.cos())).abs() < 1e-3);
    assert_eq!(cone(true, 1.0, 1.0)[1], 1.0, "no spread falls back to 1");
}

fn lit(method: ReachLightMethod) -> ReachLitLight {
    ReachLitLight {
        method,
        specular: false,
        frustum: true,
        origin: [0.0, 0.0, -1.0],
        position: [0.0, 0.0, 0.0],
        forward: [0.0, 0.0, 1.0],
        color: [1.0, 0.5, 0.25],
        falloff_power: 5.0,
        attenuation: [5.0, 0.25, 0.9, 2.0],
        rotation: [[0.0; 3]; 3],
        range: [4.0, 0.0],
        cheap: false,
        near_fading: 0.0,
    }
}

/// A constant white colour and a constant intensity of 1.
fn white_light_tag() -> ReachLightTag {
    let mut white = [0u8; 32];
    white[0] = 1; // Constant, unranged, scalar graph: colour stop 0.
    white[4..8].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    let mut one = [0u8; 32];
    one[0] = 1;
    one[4..8].copy_from_slice(&1.0f32.to_le_bytes());
    one[8..12].copy_from_slice(&1.0f32.to_le_bytes());
    let named = |bytes: &[u8; 32]| NamedFunction {
        input: String::new(),
        range: String::new(),
        function: Arc::new(TagFunction::parse(bytes).unwrap()),
    };
    ReachLightTag {
        method: ReachLightMethod::Inline,
        first_person_only: false,
        specular: false,
        frustum: false,
        end: 5.0,
        start: 1.0,
        near_width: 0.0,
        height_scale: 1.0,
        field_of_view: 0.0,
        hotspot: 0.0,
        falloff_speed: 5.0,
        near_fading: 0.0,
        color: named(&white),
        intensity: named(&one),
        intensity_scale: 1.0,
        destroy_after: 0.0,
    }
}

#[test]
fn a_scaled_light_without_a_change_colour_still_takes_its_scale() {
    let light = ReachLight {
        object: 0,
        node: 0,
        position: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        only_under: None,
        scale_by: "power".to_owned(),
        change_color: None,
        tag: Arc::new(white_light_tag()),
    };
    let mut values = FunctionValues::default();
    values.insert("power".to_owned(), 0.5);
    let lit = light
        .lit(Some(&values), &[[1.0; 3]; 4], None, 0.0)
        .expect("lit while its scale is on");
    assert_eq!(lit.color, [0.5; 3], "half its scale, half its light");
    let tinted = ReachLight {
        change_color: Some(0),
        ..light
    };
    let lit = tinted
        .lit(Some(&values), &[[1.0, 0.5, 0.0]; 4], None, 0.0)
        .expect("lit while its scale is on");
    assert_eq!(lit.color, [0.5, 0.25, 0.0], "tinted, then scaled");
}

/// A light whose scale reads 0 gives none, `force always on` or not: the
/// game keeps a forced one alive but scales its colour to 0 and leaves it
/// inactive (`light_update_state`, `light_update_active_status`). The
/// controls: the scale at 1, and a light that names no scale.
#[test]
fn a_light_gives_none_while_its_scale_reads_0() {
    let scaled = ReachLight {
        object: 0,
        node: 0,
        position: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        only_under: None,
        scale_by: "power".to_owned(),
        change_color: None,
        tag: Arc::new(white_light_tag()),
    };
    let at = |value: f32| -> FunctionValues { [("power".to_owned(), value)].into_iter().collect() };
    assert!(scaled.lit(Some(&at(0.0)), &[[1.0; 3]; 4], None, 0.0).is_none(), "dark at 0");
    assert!(scaled.lit(None, &[[1.0; 3]; 4], None, 0.0).is_none(), "an unanswered scale reads 0");
    let on = scaled
        .lit(Some(&at(1.0)), &[[1.0; 3]; 4], None, 0.0)
        .expect("the control: lit at 1");
    assert_eq!(on.color, [1.0; 3]);
    let unscaled = ReachLight {
        scale_by: String::new(),
        ..scaled
    };
    assert!(
        unscaled.lit(Some(&at(0.0)), &[[1.0; 3]; 4], None, 0.0).is_some(),
        "the control: no scale, always lit"
    );
}

/// With the Reach kit: the Forge teleporter's attached lights flagged
/// `force always on` (its `teleporter_active` is a Forge import the
/// preview never sets). Each gives none while that reads 0; how many
/// light at 1 is printed.
#[test]
fn kit_reach_forced_lights_are_dark_while_their_scale_reads_0() {
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let teleporter = crate::app::export::load_referenced_tag_from_source(
        &source,
        "objects\\levels\\forge\\ff_teleporter_sender\\ff_teleporter_sender",
        "crate",
        *b"bloc",
    )
    .expect("the teleporter");
    let reader = TagReader::new(&source);
    let forced: Vec<ObjectAttachment> =
        blam_sim::objects::object_attachments::object_attachments(&teleporter, &[u32::from_be_bytes(*b"ligh")])
            .into_iter()
            .filter(|attachment| attachment.force_on)
            .collect();
    let lights: Vec<ReachLight> = forced
        .iter()
        .filter_map(|attachment| {
            Some(ReachLight {
                object: 0,
                node: 0,
                position: [0.0; 3],
                forward: [1.0, 0.0, 0.0],
                up: [0.0, 0.0, 1.0],
                only_under: None,
                scale_by: attachment.scale_by.clone(),
                change_color: attachment.change_color,
                tag: Arc::new(read_light_tag(&reader, &attachment.path)?),
            })
        })
        .collect();
    let at = |value: f32| -> FunctionValues { [("teleporter_active".to_owned(), value)].into_iter().collect() };
    let lit_at = |value: f32| {
        lights
            .iter()
            .filter(|light| light.lit(Some(&at(value)), &[[1.0; 3]; 4], None, 1.0).is_some())
            .count()
    };
    let (off, on) = (lit_at(0.0), lit_at(1.0));
    eprintln!(
        "teleporter forced lights: {:?}; {} read, {off} lit at 0, {on} at 1",
        forced.iter().map(|attachment| (&attachment.path, &attachment.scale_by)).collect::<Vec<_>>(),
        lights.len()
    );
    assert!(!lights.is_empty(), "the teleporter has a forced light");
    assert!(
        forced.iter().all(|attachment| attachment.scale_by == "teleporter_active"),
        "its scale is teleporter_active"
    );
    assert_eq!(off, 0, "dark while its scale reads 0, forced or not");
}

/// The rotation's second row is the light's left, `up × forward`, and its
/// up is made square to the forward.
#[test]
fn a_lights_axes_are_its_left_and_a_square_up() {
    let (left, up) = light_axes([1.0, 0.0, 0.0], [0.3, 0.0, 1.0]);
    assert!((left[1] - 1.0).abs() < 1e-6 && left[0].abs() < 1e-6, "{left:?}");
    assert!((up[2] - 1.0).abs() < 1e-6 && up[0].abs() < 1e-6, "{up:?}");
    // Up along the forward falls back on world up.
    let (left, _) = light_axes([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    assert!((left[1] - 1.0).abs() < 1e-6, "{left:?}");
    // A light facing straight up falls back on world forward.
    let (left, _) = light_axes([0.0, 0.0, 1.0], [0.0, 0.0, 1.0]);
    assert!((left[1] + 1.0).abs() < 1e-6, "{left:?}");
}

/// A frustum light with no field of view still hands the pass finite
/// rotation rows, and a light on a node posed at twice its size faces
/// along unit axes.
#[test]
fn a_frustum_with_no_angle_and_a_scaled_node_give_finite_unit_axes() {
    let light = ReachLight {
        object: 0,
        node: 0,
        position: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        only_under: None,
        scale_by: String::new(),
        change_color: None,
        tag: Arc::new(ReachLightTag {
            frustum: true,
            field_of_view: 0.0,
            ..white_light_tag()
        }),
    };
    let doubled = [
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ];
    let lit = light
        .lit(None, &[[1.0; 3]; 4], Some(&doubled), 0.0)
        .expect("a white light gives light");
    assert!(
        lit.rotation.iter().flatten().all(|value| value.is_finite()),
        "{:?}",
        lit.rotation
    );
    assert_eq!(lit.forward, [1.0, 0.0, 0.0]);
}

#[test]
fn an_inline_light_packs_its_rows_from_the_light_not_the_apex() {
    let rows = lit(ReachLightMethod::Inline).simple_light_rows();
    assert_eq!(rows[0], [0.0, 0.0, 0.0, 0.0], "the light's own position");
    assert_eq!(rows[1], [-0.0, -0.0, -1.0, 0.0]);
    assert_eq!(rows[3], [0.9, 2.0, 5.0, 0.0]);
    assert_eq!(rows[4], [16.0, 4.0, 0.25, 0.0]);
}

#[test]
fn only_inline_lights_reach_the_static_pass_and_no_more_than_the_throttle() {
    let mut all = vec![lit(ReachLightMethod::Screenspace)];
    all.extend(std::iter::repeat_n(lit(ReachLightMethod::Inline), 9));
    assert_eq!(inline_rows(&all).len(), MOST_INLINE_LIGHTS);
    assert!(inline_rows(&[lit(ReachLightMethod::Screenspace)]).is_empty());
}
