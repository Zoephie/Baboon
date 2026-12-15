//! Tests of `crate::app::model_preview::gen3::effects::screen` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use std::sync::Arc;
#[allow(unused_imports)]
use blam_sim::math::real_math::Rows;
#[allow(unused_imports)]
use blam_sim::math::real_math::rows4_scaling;
#[allow(unused_imports)]
use blam_sim::math::real_math::rows_product;
#[allow(unused_imports)]
use blam_tags::{TagFile, TagFunction, TagStruct};
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag_labelled;
#[allow(unused_imports)]
use blam_sim::math::function_definitions::tag_function_at;
#[allow(unused_imports)]
use blam_sim::render::render_view::PartFollow;
#[allow(unused_imports)]
use blam_sim::render::render_view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::effects::effects::EffectOnsets;
#[allow(unused_imports)]
use blam_sim::effects::effects::EffectTimes;
#[allow(unused_imports)]
use blam_sim::effects::effects::for_each_attached_part;
#[allow(unused_imports)]
use blam_sim::effects::effects::part_frame;
#[allow(unused_imports)]
use blam_sim::effects::effects::read_part_placement;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::FunctionValues;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;

use crate::app::export::load_referenced_tag_from_source;
#[allow(unused_imports)]
use blam_sim::effects::screen_effect::*;
use crate::app::model_preview::gen3::effects::screen_materials::add_screen_shader_materials;
use crate::app::model_preview::data::{RenderModelPreview};
use blam_sim::models::models::RenderModelMaterial;
use crate::app::model_preview::harness::kit::kit_source;
use crate::core::game::GameId;

#[test]
fn only_odst_loses_what_is_older_than_object_falloff_and_only_on_an_object() {
    assert!(!shows_on_object(true, true, false));
    assert!(
        shows_on_object(true, true, true),
        "on no object it is never read"
    );
    assert!(
        shows_on_object(true, false, false),
        "a newer tag has its function"
    );
    assert!(
        shows_on_object(false, true, false),
        "Halo 3 has no such function"
    );
}

#[test]
fn motion_suck_adds_up_along_the_way_to_each_effect() {
    let mut settings = Gen3ScreenSettings::default();
    assert_eq!(settings.suck(), None, "nothing moved");
    let sucks = Gen3ScreenSettings {
        suck: 0.5,
        ..Default::default()
    };
    settings.accumulate(&sucks, 0.5, [0.0, 0.0, 4.0]);
    settings.accumulate(&sucks, 1.0, [3.0, 0.0, 0.0]);
    assert_eq!(settings.suck(), Some([0.5, 0.0, 0.25]));
    settings.accumulate(&Gen3ScreenSettings::default(), 1.0, [3.0, 0.0, 0.0]);
    assert_eq!(settings.suck(), Some([0.5, 0.0, 0.25]), "no suck adds none");
}

fn apply(matrix: &Matrix, color: [f32; 3]) -> [f32; 3] {
    let color = [color[0], color[1], color[2], 1.0];
    std::array::from_fn(|column| (0..4).map(|row| color[row] * matrix[row][column]).sum())
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|axis| (a[axis] - b[axis]).abs() < 1e-3)
}

fn timed(delay: f32, lifetime: f32) -> Gen3ScreenDefinition {
    Gen3ScreenDefinition {
        settings: Gen3ScreenSettings::default(),
        radius: 1.0,
        delay,
        strict_delay: false,
        lifetime,
        outside_radius: false,
        no_camera_falloffs: false,
        distance_falloff: None,
        time_falloff: None,
        angle_falloff: None,
        object_falloff: None,
        predates_object_falloff: false,
        shader: None,
    }
}

/// dlc_invasion's cave tint: a 1 s event looping on itself under `do not
/// re-use parts when looping` makes a screen effect of 1.1 s lifetime
/// (Reach: strict on its delay) every pass. At 2 s the pass's new one is
/// at age 0, not yet showing, and the one made at 1 s, age 1, still is.
/// Control: an effect that reuses its parts made it once, on the first
/// pass, and at 2 s it is over (age 2).
#[test]
fn each_pass_remakes_a_screen_effect_that_outlives_the_pass() {
    let at = |remade: bool| Gen3ScreenEffectAt {
        object: 0,
        node: 0,
        position: [0.0; 3],
        follow: PartFollow::Turned,
        scale_by: String::new(),
        times: Arc::new(EffectTimes::of_events(&[([0.0; 2], [1.0; 2])], true)),
        event: 0,
        remade,
        definitions: Arc::new(vec![Gen3ScreenDefinition { strict_delay: true, ..timed(0.0, 1.1) }]),
    };
    let ages = at(true).instance_ages(2.0);
    assert!(ages.len() == 2 && ages[0].abs() < 1e-3 && (ages[1] - 1.0).abs() < 1e-3, "{ages:?}");
    let (_, active) = at(true).timing_at(2.0);
    assert!(active[0].2, "the pass before's is still showing");
    let once = at(false).instance_ages(2.0);
    assert!(once.len() == 1 && (once[0] - 2.0).abs() < 1e-3, "control: made once: {once:?}");
    assert!(!at(false).timing_at(2.0).1[0].2, "control: made once, over at 2 s");
}

#[test]
fn a_blur_spreads_by_axis_and_covers_by_the_stronger() {
    assert_eq!(Gen3ScreenSettings::default().blur(), None);
    let (spread, cover) = Gen3ScreenSettings {
        blur: [2.0, 0.0],
        ..Default::default()
    }
    .blur()
    .unwrap();
    assert_eq!(spread, [1.5, BLUR_FLOOR]);
    assert_eq!(cover, 1.0);
    let (_, cover) = Gen3ScreenSettings {
        blur: [0.0, 0.17],
        ..Default::default()
    }
    .blur()
    .unwrap();
    assert!((cover - 0.2).abs() < 1e-5);
}

#[test]
fn the_view_widens_by_stops_up_to_its_limit() {
    let half = 30f32.to_radians();
    assert_eq!(Gen3ScreenSettings::default().view_scale(half), 1.0);
    let one_stop = Gen3ScreenSettings {
        fov: [0.0, 1.0],
        ..Default::default()
    }
    .view_scale(half);
    assert!((one_stop - 2.0).abs() < 1e-4, "{one_stop}");
    let narrower = Gen3ScreenSettings {
        fov: [1.0, 0.0],
        ..Default::default()
    }
    .view_scale(half);
    assert!((narrower - 0.5).abs() < 1e-4, "{narrower}");
    let most = Gen3ScreenSettings {
        fov: [0.0, 9.0],
        ..Default::default()
    }
    .view_scale(half);
    assert!(
        (most - 75f32.to_radians().tan() / half.tan()).abs() < 1e-3,
        "{most}"
    );
}

#[test]
fn screen_shaders_sort_by_layer_then_order_and_stop_at_the_limit() {
    let shader = |name: &str, layer, order| Gen3ScreenShader {
        path: name.into(),
        material: None,
        alpha: 1.0,
        layer,
        order,
    };
    let mut shaders = Vec::new();
    insert_shader(&mut shaders, shader("post", ScreenLayer::PostUi, 0));
    insert_shader(&mut shaders, shader("b", ScreenLayer::PreUi, 5));
    insert_shader(&mut shaders, shader("a", ScreenLayer::PreUi, 2));
    insert_shader(&mut shaders, shader("c", ScreenLayer::PreUi, 5));
    let names: Vec<_> = shaders.iter().map(|shader| &*shader.path).collect();
    assert_eq!(
        names,
        ["a", "c", "b", "post"],
        "the later of equals goes first"
    );
    (0..9).for_each(|at| insert_shader(&mut shaders, shader("more", ScreenLayer::PostUi, at)));
    assert_eq!(shaders.len(), MOST_SCREEN_SHADERS);
}

#[test]
fn a_delayed_effect_runs_for_its_lifetime_after_its_delay() {
    let definition = timed(2.0, 1.0);
    assert!(!definition.active(1.0));
    assert!(!definition.active(2.0));
    assert!(definition.active(2.5));
    assert!(definition.active(3.0));
    assert!(!definition.active(3.5));
    assert!(timed(0.0, 1.0).active(0.0));
    assert!(
        timed(5.0, 0.0).active(0.0),
        "with no lifetime it ignores its delay"
    );
}

#[test]
fn camera_falloffs_can_be_turned_off() {
    let mut definition = timed(0.0, 0.0);
    assert_eq!(definition.falloff(2.0, 0.0, 0.0, None), 0.0);
    definition.no_camera_falloffs = true;
    assert_eq!(definition.falloff(2.0, 0.0, 0.0, None), 1.0);
}

/// Whether any of `names`, as a layout stores them, reads as any of the
/// labels asked for.
fn stored(names: &'static [&'static str]) -> impl Fn(&[&str]) -> bool {
    move |labels| {
        names
            .iter()
            .any(|name| labels.contains(&blam_tags::option_display_name(name).as_ref()))
    }
}

#[test]
fn a_third_person_sees_what_names_no_person_or_names_them() {
    let with = |names: &'static [&'static str]| shows_in_third_person(stored(names));
    assert!(with(&[]));
    assert!(with(&["allow effect outside radius"]));
    assert!(with(&["third person only"]));
    assert!(with(&["third person{third person only}"]));
    assert!(with(&[
        "first person{first person only}",
        "third person{third person only}"
    ]));
    assert!(!with(&["first person only"]));
    assert!(!with(&["first person{first person only}"]));
    assert!(!with(&["unattached"]));
}

/// Reach's viewer is nobody's unit, so a person named shows only with
/// `unattached`: the Spartans' body damage (0x78) does not; Halo 3's and
/// ODST's rule keeps it.
#[test]
fn a_reach_effect_naming_a_person_shows_to_no_unit_only_unattached() {
    let names = stored;
    let body_damage: &[&str] = &[
        "first person{first person only}",
        "third person{third person only}",
        "disable camera falloffs{cinematic}",
        "only affects attached object",
    ];
    assert!(!shows_to_no_unit(names(body_damage)));
    assert!(
        shows_in_third_person(names(body_damage)),
        "ODST's rule shows it"
    );
    assert!(shows_to_no_unit(names(&[])));
    assert!(shows_to_no_unit(names(&[
        "unattached",
        "third person{third person only}"
    ])));
    assert!(shows_to_no_unit(names(&["unattached"])));
    assert!(
        !shows_in_third_person(names(&["unattached"])),
        "where ODST's does not"
    );
}

/// Reach's `is_visible` waits past a delay of 0 too.
#[test]
fn a_reach_effect_is_strict_on_its_delay() {
    let reach = Gen3ScreenDefinition {
        strict_delay: true,
        ..timed(0.0, 1.0)
    };
    assert!(!reach.active(0.0));
    assert!(reach.active(0.01));
    assert!(timed(0.0, 1.0).active(0.0), "ODST's starts at once");
    assert!(
        Gen3ScreenDefinition {
            strict_delay: true,
            ..timed(5.0, 0.0)
        }
        .active(0.0),
        "no lifetime ignores it"
    );
}

/// `c_player_view::render`'s stops: the strongest boost less the
/// strongest deboost; the noises take the strongest too.
#[test]
fn reachs_stops_are_boost_less_deboost_and_noise_takes_the_strongest() {
    let mut settings = Gen3ScreenSettings::default();
    assert_eq!(settings.stops(), 0.0);
    let boost = Gen3ScreenSettings {
        exposure_boost: 2.0,
        bright_noise: 0.4,
        ..Default::default()
    };
    let deboost = Gen3ScreenSettings {
        exposure_deboost: 3.0,
        dark_noise: 0.8,
        bright_noise: 0.1,
        ..Default::default()
    };
    settings.accumulate(&boost, 1.0, [0.0; 3]);
    settings.accumulate(&deboost, 0.5, [0.0; 3]);
    assert_eq!(settings.stops(), 2.0 - 1.5);
    assert_eq!(settings.noise(), [0.4, 0.4]);
    assert_eq!(
        settings.exposure(),
        4.0,
        "Halo 3's composite reads the boost alone"
    );
}

/// With `BLAM_TEST_HREK`: a `render layer` reads by its option's name,
/// and only a pre-transparents shader stays out of the frame's end.
#[test]
fn kit_reach_screen_shaders_read_their_layer() {
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    for (path, layer) in [
        (
            "fx\\screen_fx\\camera_fx\\dead_static_overlay",
            ScreenLayer::PostUi,
        ),
        (
            "objects\\characters\\spartans\\fx\\night_vision\\night_vision",
            ScreenLayer::PreTransparents,
        ),
    ] {
        let tag = load_referenced_tag_from_source(&source, path, "shader_screen", *b"rmss")
            .expect(path);
        assert_eq!(ScreenLayer::read(tag.root()), layer, "{path}");
        let shader = Gen3ScreenShader {
            path: (*path).into(),
            material: None,
            alpha: 1.0,
            layer,
            order: 0,
        };
        assert_eq!(
            shader.at_frame_end(),
            layer != ScreenLayer::PreTransparents,
            "{path}"
        );
    }
}

/// With `BLAM_TEST_HREK`: the Spartans' body damage effect is not seen
/// by the preview's camera, and the composite's noise map reads.
#[test]
fn kit_reach_hides_body_damage_and_reads_its_noise_map() {
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let path =
        "objects\\characters\\spartans\\fx\\damage_feedback\\body_damage_screen_distortion";
    let tag = load_referenced_tag_from_source(&source, path, "area_screen_effect", *b"sefc")
        .expect(path);
    assert!(!elements(tag.root(), "screen effects").is_empty());
    assert!(
        read_definitions(
            &crate::app::model_preview::load::TagReader::new(&source),
            tag.root()
        )
        .is_empty()
    );
    let (image, ..) = crate::app::model_preview::reach::screen_noise::read_reach_screen_noise(
        &crate::app::model_preview::load::TagReader::new(&source),
    )
    .expect("monochrome_random");
    assert!(image.whole());
}

/// 040's lightning (`voi_lightning`: no lifetime; its time falloff a
/// ranged periodic of the noise rows 9 and 10, amplitudes −15..3 and
/// −10..4.5, clamped and mapped to 0..0.75) reads its raw age, as
/// `evaluate_falloff` passes it without a lifetime (halo3.dll
/// 0x1801C64E8, Ares `screen_effect.cpp:329`). The game's periodic takes
/// that input unclamped (`sub_18024FA50` type 3: `input × frequency +
/// phase`), as `TagFunction`'s does: mostly 0, with flashes as the noise
/// peaks. Sampled every 10 ms over a minute, the falloff is the periodic
/// at the raw age and both flashes and goes dark. The control: the input
/// clamped to 1, as before, holds one value at every age.
#[test]
fn kit_halo3_lightning_without_a_lifetime_reads_its_raw_age() {
    let Some(source) = kit_source(GameId::Halo3) else {
        return;
    };
    let path = "levels\\solo\\040_voi\\voi_lightning";
    let tag = load_referenced_tag_from_source(&source, path, "area_screen_effect", *b"sefc").expect(path);
    let definitions = read_definitions(&crate::app::model_preview::load::TagReader::new(&source), tag.root());
    let definition = definitions.first().expect("one definition");
    assert!(definition.lifetime <= REAL_EPSILON, "no lifetime");
    let time = definition.time_falloff.as_ref().expect("a time falloff");
    // The camera's share at the effect's centre, looking at it.
    let at_zero = |function: &Option<TagFunction>| function.as_ref().map_or(1.0, |f| f.evaluate(0.0, FALLOFF_RANGE));
    let base = at_zero(&definition.distance_falloff) * at_zero(&definition.angle_falloff);
    assert!(base > 0.0, "the centre sees it: {base}");
    let ages: Vec<f32> = (0..6000).map(|k| 0.01 * k as f32).collect();
    let falloffs: Vec<f32> = ages.iter().map(|&age| definition.falloff(0.0, 0.0, age, None)).collect();
    for (&age, &falloff) in ages.iter().zip(&falloffs) {
        let raw = time.evaluate(age, FALLOFF_RANGE);
        assert!((falloff - raw * base).abs() < 1e-5, "the raw age at {age}: {falloff} vs {}", raw * base);
    }
    let lit = falloffs.iter().filter(|&&f| f > 1e-3).count();
    let most = falloffs.iter().copied().fold(0.0, f32::max);
    println!("lightning: lit {lit} of {} samples, at most {most}, camera share {base}", falloffs.len());
    assert!(lit > 0, "the lightning flashes within a minute");
    assert!(lit < falloffs.len(), "and goes dark between flashes");
    let clamped = time.evaluate(1.0, FALLOFF_RANGE) * base;
    assert!(falloffs.iter().any(|&f| (f - clamped).abs() > 1e-3), "the control: a clamped input holds {clamped} at every age");
}

#[test]
fn nothing_on_leaves_the_picture_alone() {
    let settings = Gen3ScreenSettings::default();
    assert_eq!(settings.color_matrix(), identity());
    assert_eq!(settings.gamma(), 1.0);
    assert_eq!(settings.exposure(), 1.0);
}

#[test]
fn full_desaturation_leaves_only_luminance() {
    let settings = Gen3ScreenSettings {
        desaturate: 1.0,
        ..Default::default()
    };
    let grey = apply(&settings.color_matrix(), [1.0, 0.0, 0.0]);
    assert!(close(grey, [LUMINANCE[0]; 3]), "{grey:?}");
}

#[test]
fn a_turn_of_hue_keeps_grey_and_moves_red() {
    let settings = Gen3ScreenSettings {
        hue_right: 120.0,
        ..Default::default()
    };
    let matrix = settings.color_matrix();
    assert!(close(apply(&matrix, [0.5; 3]), [0.5; 3]));
    assert!(!close(apply(&matrix, [1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]));
}

#[test]
fn a_full_turn_of_hue_comes_back() {
    assert!(close(
        apply(&hue_matrix(0.0), [0.2, 0.5, 0.9]),
        [0.2, 0.5, 0.9]
    ));
}

#[test]
fn the_strongest_wins_and_a_filter_fades_out_with_its_falloff() {
    let mut settings = Gen3ScreenSettings::default();
    let strong = Gen3ScreenSettings {
        desaturate: 0.8,
        color_filter: [0.0, 1.0, 1.0],
        ..Default::default()
    };
    settings.accumulate(&strong, 0.5, [0.0; 3]);
    settings.accumulate(
        &Gen3ScreenSettings {
            desaturate: 0.2,
            ..Default::default()
        },
        1.0,
        [0.0; 3],
    );
    assert_eq!(settings.desaturate, 0.4);
    assert_eq!(settings.color_filter[0], 0.5);
    assert_eq!(settings.color_filter[1], 1.0);
}

#[test]
fn gamma_stays_within_its_limits() {
    assert_eq!(
        Gen3ScreenSettings {
            gamma_reduce: 5.0,
            ..Default::default()
        }
        .gamma(),
        0.01
    );
    assert_eq!(
        Gen3ScreenSettings {
            gamma_enhance: 20.0,
            ..Default::default()
        }
        .gamma(),
        10.0
    );
}

/// WP16a-36: the frame end used to find each screen shader's material by
/// scanning the preview's materials for its path every frame. The index
/// is recorded once, as the material is added, and is the one that scan
/// found: a material already there is reused, a new one is appended, and
/// effects sharing definitions keep sharing them.
#[test]
fn a_screen_shader_carries_the_material_it_draws_with() {
    let rmss = u32::from_be_bytes(*b"rmss");
    let screen = |path: &str| Gen3ScreenDefinition {
        shader: Some(Gen3ScreenShaderRef {
            path: path.into(),
            layer: ScreenLayer::PreUi,
            order: 0,
            material: None,
        }),
        ..timed(0.0, 10.0)
    };
    let definitions = Arc::new(vec![screen("fx\\old"), timed(0.0, 10.0), screen("fx\\new")]);
    let effect = Gen3ScreenEffectAt {
        object: 0,
        node: 0,
        position: [0.0; 3],
        follow: PartFollow::Turned,
        scale_by: String::new(),
        times: Arc::new(EffectTimes::of_events(&[([0.0; 2], [10.0; 2])], true)),
        event: 0,
        remade: false,
        definitions: Arc::clone(&definitions),
    };
    let mut preview = RenderModelPreview::default();
    preview.materials.push(RenderModelMaterial {
        shader_path: "shaders\\body".to_owned(),
        ..Default::default()
    });
    preview.materials.push(RenderModelMaterial {
        shader_path: "fx\\old".to_owned(),
        shader_group: rmss,
        ..Default::default()
    });
    preview.gen3.screen_effects = vec![effect.clone(), effect];
    add_screen_shader_materials(&mut preview);
    assert_eq!(preview.materials.len(), 3, "fx\\new is added, fx\\old reused");
    assert_eq!(preview.materials[2].shader_path, "fx\\new");
    let [first, second] = &preview.gen3.screen_effects[..] else {
        panic!("two effects");
    };
    assert!(
        Arc::ptr_eq(&first.definitions, &second.definitions),
        "effects that shared their definitions no longer do"
    );
    let found: Vec<_> = first
        .definitions
        .iter()
        .map(|definition| definition.shader.as_ref().map(|shader| shader.material))
        .collect();
    assert_eq!(found, [Some(Some(1)), None, Some(Some(2))]);
    // A second call, as each attached object's read makes, adds nothing.
    add_screen_shader_materials(&mut preview);
    assert_eq!(preview.materials.len(), 3);
    // And each frame's shader carries it.
    let view = ViewFrame {
        eye: [0.0, -0.5, 0.0],
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    let (_, shaders) = gen3_screen_settings(
        &preview.gen3.screen_effects[..1],
        |_| None,
        &mut EffectOnsets::default(),
        None,
        &view,
        1.0,
    );
    let mut materials: Vec<_> = shaders.iter().map(|shader| (&*shader.path, shader.material)).collect();
    materials.sort_by(|a, b| a.0.cmp(b.0));
    assert_eq!(materials, [("fx\\new", Some(2)), ("fx\\old", Some(1))]);
}

#[test]
fn past_its_radius_an_effect_is_gone_unless_it_says_otherwise() {
    let definition = Gen3ScreenDefinition {
        radius: 10.0,
        ..timed(0.0, 0.0)
    };
    assert_eq!(definition.falloff(5.0, 0.0, 0.0, None), 1.0);
    assert_eq!(definition.falloff(11.0, 0.0, 0.0, None), 0.0);
    assert_eq!(
        Gen3ScreenDefinition {
            outside_radius: true,
            ..definition
        }
        .falloff(11.0, 0.0, 0.0, None),
        1.0
    );
}
