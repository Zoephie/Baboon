// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::math::color_math::rgb_colors_interpolate;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag_in_any;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::math::function_definitions::tag_function_at;
#[allow(unused_imports)]
use blam_sim::render::render_view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use blam_sim::render::render_layers_dx9::Dx9Layer;
#[allow(unused_imports)]
use blam_sim::render::render_lights_dx9::Dx9Light;
#[allow(unused_imports)]
use blam_sim::effects::effects::for_each_attached_part;
#[allow(unused_imports)]
use blam_sim::effects::effects::part_markers;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::FunctionValues;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::object_input;
#[allow(unused_imports)]
use crate::app::model_preview::materials::decode_image;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::attached;
#[allow(unused_imports)]
use blam_sim::math::color_math::RgbInterpolation;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::FlareSprite;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::OcclusionOffset;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_sim::math::real_math::UNSET;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::lerp;
#[allow(unused_imports)]
use blam_sim::math::random_math::lcg_step;
#[allow(unused_imports)]
use blam_sim::effects::effect_parts_halo2::H2EffectLight;
#[allow(unused_imports)]
use blam_sim::effects::effect_parts_halo2::H2EffectPart;
#[allow(unused_imports)]
use crate::core::shader_translate::SamplerKind;
#[allow(unused_imports)]
use blam_sim::objects::lights_halo2::place::*;
#[allow(unused_imports)]
use blam_sim::objects::lights_halo2::flares::*;
#[allow(unused_imports)]
use blam_sim::objects::lights_halo2::light::*;

use blam_sim::effects::effects::EffectTimes;
use std::sync::Arc;
use blam_sim::effects::lens_flares::CoronaRotation;

/// What every kind of attachment reads for its `scale by`: full with no
/// name, the object's value, and with none an idle object's input.
#[test]
fn an_attachment_scale_reads_the_object_then_its_idle_input() {
    let values = FunctionValues::from([("throttle".to_owned(), 0.25)]);
    assert_eq!(attachment_value("", None), 1.0);
    assert_eq!(attachment_value("throttle", Some(&values)), 0.25);
    assert_eq!(
        attachment_value("alive", None),
        1.0,
        "nothing to ask: the idle object is alive"
    );
    assert_eq!(attachment_value("boost", None), 0.0);
}

#[test]
fn a_frustum_takes_the_combined_pass_only_with_specular_to_show() {
    let light = |specular| Dx9Light {
        position: [0.0; 3],
        color: [1.0; 3],
        specular,
        radius: 1.0,
    };
    assert!(has_specular(&light([0.0, 0.5, 0.0])));
    assert!(
        !has_specular(&light([0.01; 3])),
        "the game's limit is past one hundredth"
    );
    assert!(!has_specular(&light([0.0; 3])));
}

fn view() -> ViewFrame {
    ViewFrame {
        eye: [0.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, -1.0, 0.0],
        up: [0.0, 0.0, 1.0],
    }
}

/// `at`'s sprites with no bones, at time and onset 0, from [`view`].
fn sprites_of(
    at: &H2FlareAt,
    values: Option<&FunctionValues>,
    change_colors: &[[f32; 3]; 4],
    occlusion: [f32; 2],
) -> Vec<FlareSprite> {
    let view = view();
    let draw = AttachmentDraw {
        values,
        change_colors,
        bones: None,
        view: &view,
        time: 0.0,
        onset: 0.0,
    };
    let mut sprites = vec![FlareSprite {
        center: [9.0; 3],
        extent: [1.0; 2],
        rotation: 0.0,
        color: [1.0; 3],
        alpha: 1.0,
        image: 0,
        highlight: None,
        tint: None,
        depth_tested: false,
    }];
    // Cleared, not appended to: a slot's list carries the last frame's.
    at.sprites(draw, occlusion, &mut sprites);
    sprites
}

fn reflection(flags: ReflectionFlags) -> H2Reflection {
    H2Reflection {
        flags,
        image: 0,
        position: 0.0,
        rotation: 0.0,
        radius: [0.1, 0.3],
        brightness: [0.5, 1.0],
        modulation: 0.25,
        color: [1.0, 0.5, 0.25],
    }
}

fn flare(flags: FlareFlags, reflections: Vec<H2Reflection>) -> H2FlareAt {
    H2FlareAt {
        object: 0,
        node: 0,
        position: [2.0, 0.0, 0.0],
        forward: [-1.0, 0.0, 0.0],
        marker_scale: 3.0,
        only_under: None,
        scale_by: "power".to_owned(),
        change_color: None,
        light: None,
        effect: None,
        flare: Arc::new(H2Flare {
            flags,
            cones: [1.0, 1.0],
            fade: [0.0, 0.0],
            occlusion_radius: 0.2,
            occlusion_offset: OcclusionOffset::None,
            inner_scale: Some(0.5),
            corona_scale: [2.0, 3.0],
            rotation_function: CoronaRotation::None,
            rotation_scale: 0.0,
            reflections,
            brightness: None,
            color: None,
            rotation: None,
            synchronized: true,
            falloff: 0,
            images: Vec::new(),
            path: String::new(),
        }),
    }
}

fn values(power: f32) -> FunctionValues {
    FunctionValues::from([("power".to_owned(), power)])
}

#[test]
fn a_function_runs_a_reflection_between_its_bounds() {
    let at = flare(
        FlareFlags::default(),
        vec![reflection(ReflectionFlags::default())],
    );
    let sprites = sprites_of(&at, Some(&values(0.5)), &[[1.0; 3]; 4], [1.0, 1.0]);
    assert!((sprites[0].alpha - 0.75).abs() < 1e-5);
    assert!(
        (sprites[0].extent[0] - 0.4).abs() < 1e-5,
        "0.2, then the corona's stretch"
    );
    assert_eq!(sprites[0].highlight, Some(0.75));
}

#[test]
fn scale_by_marker_takes_the_upper_bounds_and_the_markers_scale() {
    let at = flare(
        FlareFlags {
            scale_by_marker: true,
            ..Default::default()
        },
        vec![reflection(ReflectionFlags::default())],
    );
    let sprites = sprites_of(&at, Some(&values(0.0)), &[[1.0; 3]; 4], [1.0, 1.0]);
    assert!((sprites[0].alpha - 1.0).abs() < 1e-5);
    assert!((sprites[0].extent[1] - 2.7).abs() < 1e-5);
}

#[test]
fn only_some_reflections_ignore_inner_occlusion() {
    let kept = ReflectionFlags {
        not_affected_by_inner_occlusion: true,
        ..Default::default()
    };
    let mut at = flare(
        FlareFlags::default(),
        vec![reflection(ReflectionFlags::default()), reflection(kept)],
    );
    at.scale_by.clear();
    let sprites = sprites_of(&at, None, &[[1.0; 3]; 4], [0.0, 0.5]);
    assert_eq!(
        sprites.len(),
        0,
        "with the chained test all hidden nothing draws"
    );
    let sprites = sprites_of(&at, None, &[[1.0; 3]; 4], [0.25, 0.5]);
    assert!((sprites[0].alpha - 0.25).abs() < 1e-5);
    assert!(
        (sprites[1].alpha - 0.5).abs() < 1e-5,
        "the outer test alone"
    );
}

#[test]
fn a_change_color_tints_unless_a_reflection_ignores_it() {
    let mut at = flare(
        FlareFlags::default(),
        vec![
            reflection(ReflectionFlags::default()),
            reflection(ReflectionFlags {
                ignore_light_color: true,
                ..Default::default()
            }),
        ],
    );
    at.scale_by.clear();
    at.change_color = Some(1);
    let colors = [[1.0; 3], [0.5, 0.5, 0.5], [1.0; 3], [1.0; 3]];
    let sprites = sprites_of(&at, None, &colors, [1.0, 1.0]);
    assert_eq!(sprites[0].color, [0.5, 0.25, 0.125]);
    assert_eq!(sprites[1].color, [1.0, 0.5, 0.25]);
}

fn light() -> H2Light {
    H2Light {
        interpolation: RgbInterpolation::default(),
        size: [1.0, 1.0],
        specular: [[0.0; 3]; 2],
        diffuse: [[0.0, 0.0, 0.0], [1.0, 0.5, 0.25]],
        brightness: [1.0, 1.0],
        color_animation: None,
        brightness_animation: None,
        diffuse_layer: Dx9Layer::LightDiffuse,
        radius: 2.0,
        specular_radius: 3.0,
        effect_duration: 0.0,
        effect_falloff: 0,
    }
}

#[test]
fn a_name_nothing_answers_to_is_zero_and_no_name_is_one() {
    let mut at = flare(
        FlareFlags::default(),
        vec![reflection(ReflectionFlags::default())],
    );
    at.scale_by = "no_such_function".to_owned();
    assert_eq!(at.value(None, 0.0, 0.0), Some(0.0));
    assert_eq!(at.value(Some(&values(0.5)), 0.0, 0.0), Some(0.0));
    at.scale_by.clear();
    assert_eq!(at.value(None, 0.0, 0.0), Some(1.0));
}

#[test]
fn a_light_tints_its_flare_by_its_own_color_and_no_change_color() {
    let mut at = flare(
        FlareFlags::default(),
        vec![reflection(ReflectionFlags::default())],
    );
    at.light = Some(light());
    at.change_color = Some(0);
    let colors = [[0.0; 3]; 4];
    let sprites = sprites_of(&at, Some(&values(0.5)), &colors, [1.0, 1.0]);
    assert_eq!(sprites[0].color, [0.5, 0.125, 0.03125]);
}

#[test]
fn a_light_with_no_color_or_size_is_out() {
    let mut at = flare(
        FlareFlags::default(),
        vec![reflection(ReflectionFlags::default())],
    );
    at.light = Some(light());
    let none = [[1.0; 3]; 4];
    assert!(
        sprites_of(&at, Some(&values(0.0)), &none, [1.0, 1.0])
        .is_empty()
    );
    at.light = Some(H2Light {
        size: [0.0, 0.0],
        ..light()
    });
    assert!(
        sprites_of(&at, Some(&values(1.0)), &none, [1.0, 1.0])
        .is_empty()
    );
}

#[test]
fn a_light_ignores_its_markers_scale() {
    let mut at = flare(
        FlareFlags {
            scale_by_marker: true,
            ..Default::default()
        },
        vec![reflection(ReflectionFlags::default())],
    );
    at.light = Some(light());
    let none = [[1.0; 3]; 4];
    let sprites = sprites_of(&at, Some(&values(0.5)), &none, [1.0, 1.0]);
    assert!(
        (sprites[0].extent[1] - 0.9).abs() < 1e-5,
        "0.3 by the corona's 3"
    );
}

fn point(light: H2Light) -> H2PointLight {
    H2PointLight {
        object: 0,
        node: 0,
        position: [1.0, 2.0, 3.0],
        scale_by: "power".to_owned(),
        light,
        effect: None,
        only_under: None,
        path: String::new(),
    }
}

#[test]
fn an_effects_light_dims_over_its_duration_and_is_gone_after_it() {
    let times = Arc::new(EffectTimes::read_nothing());
    let effect = H2EffectLight::new(times, 0, false);
    let lasting = H2Light {
        effect_duration: 0.5,
        ..light()
    };
    assert_eq!(effect.value(&lasting, 1.0, 0.0, 0.0), Some(1.0));
    let half = effect.value(&lasting, 1.0, 0.25, 0.0).unwrap();
    assert!((half - 0.5).abs() < 0.01, "linear falloff halfway: {half}");
    assert_eq!(effect.value(&lasting, 1.0, 0.6, 0.0), None);
    assert_eq!(
        effect.value(&lasting, 1.0, 0.5, 0.5),
        Some(1.0),
        "runs from its onset"
    );
    assert_eq!(
        effect.value(&lasting, 0.0, 0.1, 0.0),
        None,
        "nothing while its function is off"
    );
    assert_eq!(
        effect.value(&light(), 1.0, 50.0, 0.0),
        Some(1.0),
        "no duration lasts"
    );
    let scaled = H2EffectLight::new(Arc::new(EffectTimes::read_nothing()), 0, true);
    assert_eq!(scaled.value(&light(), 0.25, 1.0, 0.0), Some(0.25));
}

#[test]
fn a_light_doubles_its_brightness_and_reaches_its_larger_radius() {
    let lit = point(light())
        .lit(Some(&values(1.0)), None, 0.0, 0.0)
        .unwrap();
    assert_eq!(lit.position, [1.0, 2.0, 3.0]);
    assert_eq!(lit.color, [2.0, 1.0, 0.5]);
    assert_eq!(lit.radius, 3.0);
}

#[test]
fn a_bright_light_stops_at_four() {
    let bright = H2Light {
        brightness: [3.0, 3.0],
        ..light()
    };
    let lit = point(bright)
        .lit(Some(&values(1.0)), None, 0.0, 0.0)
        .unwrap();
    assert_eq!(lit.color, [4.0, 2.0, 1.0]);
}

#[test]
fn a_light_with_no_function_value_is_out_and_no_name_is_on() {
    assert!(
        point(light()).lit(None, None, 0.0, 0.0).is_some(),
        "`power` rests at 1"
    );
    let mut out = point(light());
    out.scale_by = "no_such_function".to_owned();
    assert!(out.lit(None, None, 0.0, 0.0).is_none());
    out.scale_by.clear();
    assert!(out.lit(None, None, 0.0, 0.0).is_some());
}

#[test]
fn a_bright_light_is_scaled_down_and_drawn_again() {
    let light = |color| Dx9Light {
        position: [0.0; 3],
        color,
        specular: [0.0; 3],
        radius: 1.0,
    };
    let (dim, draws) = overbrighten(&light([0.5, 1.0, 0.25]));
    assert_eq!((dim.color, draws), ([0.5, 1.0, 0.25], 1));
    let (dim, draws) = overbrighten(&light([2.0, 1.0, 0.5]));
    assert_eq!((dim.color, draws), ([1.0, 0.5, 0.25], 2));
    let (dim, draws) = overbrighten(&light([4.0, 2.0, 1.0]));
    assert_eq!((dim.color, draws), ([1.0, 0.5, 0.25], 4));
    let brighter_specular = Dx9Light {
        specular: [3.0; 3],
        ..light([1.0; 3])
    };
    assert_eq!(
        overbrighten(&brighter_specular).1,
        4,
        "the brighter of the two decides"
    );
}

#[test]
fn a_flare_with_no_test_has_no_patches() {
    let tested = flare(
        FlareFlags::default(),
        vec![reflection(ReflectionFlags::default())],
    );
    let (outer, inner) = tested.occlusion_patches(None, &view()).unwrap();
    assert_eq!((outer.extent[0], inner.unwrap().extent[0]), (0.2, 0.1));
    assert!(
        flare(
            FlareFlags {
                no_occlusion_test: true,
                ..Default::default()
            },
            Vec::new()
        )
        .occlusion_patches(None, &view())
        .is_none()
    );
}

fn gel_frustum() -> H2Frustum {
    H2Frustum {
        near_width: 0.6,
        stretch: 0.8,
        half_view: 65f32.to_radians() * 0.5,
        falloff: 3.0,
        cutoff: 6.0,
        gel: None,
    }
}

/// What `lightaccum_frustum_no_specular_gel` gives a point: gel u, v,
/// falloff and near plane colors, before they clamp.
fn gel_at(rows: &H2GelRows, point: [f32; 3]) -> [f32; 4] {
    let to_light: [f32; 3] = std::array::from_fn(|axis| rows.apex[axis] - point[axis]);
    let row = |index: usize| dot(to_light, std::array::from_fn(|axis| rows.rows[index][axis]));
    let w = row(2);
    [
        (row(0) + rows.rows[0][3]) / w,
        (row(1) + rows.rows[1][3]) / w,
        row(2) + rows.rows[2][3],
        row(3) + rows.rows[3][3],
    ]
}

#[test]
fn a_frustum_projects_its_gel_from_a_point_behind_the_near_plane() {
    let frustum = gel_frustum();
    let (forward, up) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let rows = frustum.rows([2.0, 0.0, 0.0], forward, up, 1.0).unwrap();
    let behind = 0.3 / frustum.half_view.tan();
    assert!((rows.apex[0] - (2.0 - behind)).abs() < 1e-5);
    let ahead = |distance: f32| [2.0 - behind + distance, 0.0, 0.0];
    // The axis lands in the middle of the gel, at every distance.
    for distance in [1.0, 4.0] {
        let [u, v, ..] = gel_at(&rows, ahead(distance));
        assert!((u - 0.5).abs() < 1e-5 && (v - 0.5).abs() < 1e-5);
    }
    // The frustum's edges land on the gel's. `sub_8E84F0` crosses forward
    // into up, so u climbs toward +Y on a +X, +Z light.
    let tan_x = frustum.half_view.tan();
    let left = [2.0 - behind + 4.0, 4.0 * tan_x, 0.0];
    let right = [2.0 - behind + 4.0, -4.0 * tan_x, 0.0];
    assert!((gel_at(&rows, left)[0] - 1.0).abs() < 1e-4);
    assert!(gel_at(&rows, right)[0].abs() < 1e-4);
    let top = [2.0 - behind + 4.0, 0.0, 4.0 * tan_x * frustum.stretch];
    assert!((gel_at(&rows, top)[1] - 1.0).abs() < 1e-4);
    // Dark from the far end, full up to the falloff distance.
    assert!(gel_at(&rows, ahead(behind + 3.0))[2].abs() < 1e-4);
    assert!((gel_at(&rows, ahead(behind + 6.0))[2] - 1.0).abs() < 1e-4);
    // The near edge takes a surface past it and leaves one behind it.
    assert!(gel_at(&rows, ahead(behind + 0.1))[3] > 0.5);
    assert!(gel_at(&rows, ahead(behind - 0.1))[3] < 0.5);
}

/// Falloff and cutoff at one distance (both left at 0, say) leave nothing to
/// divide by: the light is out, rather than infinite rows reaching the pass.
#[test]
fn a_frustum_with_no_falloff_span_lights_nothing() {
    let mut frustum = gel_frustum();
    frustum.cutoff = frustum.falloff;
    let (forward, up) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    assert!(frustum.rows([0.0; 3], forward, up, 1.0).is_none());
    assert!(gel_frustum().rows([0.0; 3], forward, up, 0.0).is_none());
}

#[test]
fn a_distant_flare_halfway_through_its_cone_draws_at_half_brightness() {
    let sprite_alpha = |forward: [f32; 3]| {
        let mut at = flare(
            FlareFlags::default(),
            vec![reflection(ReflectionFlags::default())],
        );
        at.position = [10.0, 0.0, 0.0];
        at.forward = forward;
        let mut tag = (*at.flare).clone();
        // Fully on at cos 0.9, off at cos 0.5.
        tag.cones = [0.9, 0.5];
        at.flare = Arc::new(tag);
        sprites_of(&at, Some(&values(1.0)), &[[1.0; 3]; 4], [1.0, 1.0])
        .first()
        .map_or(0.0, |sprite| sprite.alpha)
    };
    let full = sprite_alpha([-1.0, 0.0, 0.0]);
    // Turned so the eye sits at cos 0.7 off its axis: halfway through the cone.
    let half = sprite_alpha([-0.7, 0.51f32.sqrt(), 0.0]);
    assert!(full > 0.0);
    assert!((half / full - 0.5).abs() < 1e-3, "{half} of {full}");
}

/// WP15-03: a corona turns by the `rotation function` option it names, not
/// a number: `translation` turns a flare off to the side, `none` never does.
#[test]
fn a_corona_turns_by_its_named_rotation_function() {
    let view = ViewFrame {
        eye: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, -1.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    let to_light = [5.0, -2.0, 0.0];
    let forward = [-1.0, 0.0, 0.0];
    let turn = |function| blam_sim::objects::lights_halo2::flares::corona_rotation(function, 1.0, to_light, forward, &view);
    assert_eq!(turn(CoronaRotation::None), 0.0);
    assert_ne!(turn(CoronaRotation::Translation), 0.0);
}

/// H2-FX-AUDIT: an effect's light in a level (`H2LevelEffectLight`) is lit
/// at the level's clock, placed by its object: on with its event, out after
/// its `duration`, and then adds nothing to its receivers; an attachment's
/// light stays lit (the control).
#[test]
fn halo2_effect_lights_follow_the_level_clock() {
    use crate::app::model_preview::next::games::halo2::dynamic_lights::H2LevelEffectLight;
    let effect = H2EffectLight::new(Arc::new(EffectTimes::read_nothing()), 0, false);
    let lasting = H2Light {
        effect_duration: 0.5,
        ..light()
    };
    let mut made = point(lasting.clone());
    made.effect = Some(effect);
    assert!(made.effect_made() && !point(light()).effect_made());
    let moved = blam_sim::math::bounds::scale_translation(1.0, [10.0, 0.0, 0.0]);
    let level = |point: H2PointLight| H2LevelEffectLight {
        point,
        values: Some(Arc::new(values(1.0))),
        rows: None,
        transform: moved,
    };
    let lit = level(made.clone()).draw_light(0.0).expect("on with its event");
    assert_eq!(lit.position, [11.0, 2.0, 3.0]);
    assert!(lit.diffuse.iter().any(|&c| c > 0.0));
    assert_eq!(level(made.clone()).draw_light(0.6), None, "out after its duration");
    assert_eq!(level(made).draw_light_or_out(0.6).diffuse, [0.0; 3]);
    assert!(level(point(lasting)).draw_light(0.6).is_some(), "an attachment's light stays");
}
