#[allow(unused_imports)]
use blam_sim::effects::light_volumes::light_volume_properties::VolumePropertyExt;
use crate::app::export::load_referenced_tag_from_source;
use blam_sim::effects::light_volumes::light_volume_definitions_reach::{DistanceVolumeLod, lod_amount, max_profile_count, precompiles};
use blam_sim::effects::light_volumes::*;
#[allow(unused_imports)]
use blam_sim::tag_files::extension::Extension;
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
use blam_sim::effects::effects::read_part_placement;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::FunctionValues;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::read_gen3_bitmap;
#[allow(unused_imports)]
use blam_sim::render_methods::render_method_types::resolve_embedded_method;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Gen3Bitmap;
#[allow(unused_imports)]
use blam_sim::render::render_exposure::stops_alt_exposure;
#[allow(unused_imports)]
use blam_sim::effects::particles::inline_real;
#[allow(unused_imports)]
use blam_sim::effects::strips::EPSILON;
#[allow(unused_imports)]
use blam_sim::render::render_exposure::H3_RENDER_EXPOSURE as FIXED_EXPOSURE;
#[allow(unused_imports)]
use blam_tags::render_method::AlphaBlendMode;
#[allow(unused_imports)]
use blam_sim::render_methods::render_method_types::read_gen3_definition as read_h3_definition;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::attached;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Sampler;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_tags::math::real_math::clamped_unit;
#[allow(unused_imports)]
use blam_tags::math::real_math::cross;
#[allow(unused_imports)]
use blam_tags::math::real_math::length;
#[allow(unused_imports)]
use blam_sim::math::random_math::high16_over_65535;
#[allow(unused_imports)]
use blam_sim::math::random_math::lcg_step;
#[allow(unused_imports)]
use blam_sim::render::render_quads::AntennaQuad;
#[allow(unused_imports)]
use blam_tags::bitmap::SamplerKind;
#[allow(unused_imports)]
use blam_sim::render::render_view::PlacementTurn;
use crate::app::model_preview::harness::kit::kit_source;
use blam_tags::game::GameId;
use blam_tags::TagFunction;
use std::sync::Arc;

#[test]
fn the_count_truncates_while_the_shaders_keep_the_whole_product() {
    assert_eq!(profile_layout(1.5, 5.0), (7, 7.5, 0.2));
    assert_eq!(profile_layout(0.0, 5.0).0, 0);
    assert_eq!(profile_layout(1.0, 0.0).0, 0);
    assert_eq!(profile_layout(100.0, 100.0).0, MOST_PROFILES);
}

#[test]
fn the_last_profile_can_fall_short_of_the_end() {
    let (count, profiles, _) = profile_layout(1.5, 5.0);
    assert!(percentile(count - 1, profiles) < 1.0);
    assert_eq!(percentile(0, profiles), 0.0);
    assert_eq!(percentile(0, 1.0), 0.0, "a row of one divides by nothing");
}

#[test]
fn overdraw_is_every_profile_head_on_and_what_overlaps_from_the_side() {
    assert_eq!(overdraw(10.0, 0.5, 0.0), 10.0);
    assert_eq!(overdraw(10.0, 0.5, 0.1), 5.0);
    assert_eq!(overdraw(4.0, 0.5, 0.1), 4.0);
}

#[test]
fn a_ratio_nothing_gave_comes_from_how_far_a_function_peaks() {
    use blam_tags::tag_function::{FunctionEncoding, FunctionType, H2Function};
    let ranged = |low: f32, high: f32| {
        let mut function = H2Function::new(FunctionType::Identity);
        function.set_clamp_range(low, high).unwrap();
        let function =
            TagFunction::parse_encoded(FunctionEncoding::H2, &function.to_bytes()).unwrap();
        Gen3VolumeProperty {
            function: Arc::new(function),
            ..property(Gen3VolumeInput::Percentile, Gen3VolumeInput::Percentile)
        }
    };
    assert_eq!(ranged(0.5, 0.5).peak_over_mean(), 1.0);
    assert_eq!(ranged(0.0, 1.0).peak_over_mean(), 2.0);
    assert_eq!(
        ranged(0.0, 0.0).peak_over_mean(),
        1.0,
        "a function at 0 everywhere has no peak, not a NaN one"
    );
}

fn property(input: Gen3VolumeInput, range: Gen3VolumeInput) -> Gen3VolumeProperty {
    Gen3VolumeProperty {
        input,
        range,
        adds: None,
        modifier: Gen3VolumeInput::Percentile,
        // A curve, for what allocates seeds only past a constant.
        function: Arc::new(
            TagFunction::parse(&[3; 32]).unwrap_or_else(|_| TagFunction::parse(&[0; 32]).unwrap()),
        ),
        ends: [[0.0; 3]; 2],
        scale: 1.0,
    }
}

#[test]
fn inputs_read_by_their_names() {
    let state = Gen3VolumeState {
        age: 0.3,
        effect_a: 0.7,
        effect_b: 0.2,
        seeds: [0.4, 0.6],
        ..Default::default()
    };
    assert_eq!(Gen3VolumeInput::named("effect a scale").of(&state), 0.7);
    assert_eq!(Gen3VolumeInput::named("effect b scale").of(&state), 0.2);
    assert_eq!(Gen3VolumeInput::named("light volume age").of(&state), 0.3);
    assert_eq!(
        Gen3VolumeInput::named("light volume correlation 2").of(&state),
        0.6
    );
}

#[test]
fn a_name_no_longer_in_the_game_reads_as_invalid() {
    let state = Gen3VolumeState {
        age: 0.3,
        ..Default::default()
    };
    assert_eq!(
        Gen3VolumeInput::named("light volume lifespan"),
        Gen3VolumeInput::Invalid
    );
    assert_eq!(Gen3VolumeInput::Invalid.of(&state), 0.0);
}

#[test]
fn what_runs_once_per_volume_cannot_read_a_profile_or_a_random() {
    assert_eq!(
        Gen3VolumeInput::Percentile.per_volume(),
        Gen3VolumeInput::Invalid
    );
    assert_eq!(
        Gen3VolumeInput::Random.per_volume(),
        Gen3VolumeInput::Invalid
    );
    assert_eq!(Gen3VolumeInput::Age.per_volume(), Gen3VolumeInput::Age);
    assert_eq!(
        Gen3VolumeInput::Seed(1).per_volume(),
        Gen3VolumeInput::Seed(1)
    );
}

#[test]
fn randoms_take_seeds_in_turn_after_any_a_tag_named() {
    let (mut input, mut next) = (Gen3VolumeInput::Random, 1);
    allocate_seed(&mut input, &mut next);
    assert_eq!(input, Gen3VolumeInput::Seed(1));
    let mut wrapped = Gen3VolumeInput::Random;
    allocate_seed(&mut wrapped, &mut next);
    assert_eq!(
        wrapped,
        Gen3VolumeInput::Seed(0),
        "two seeds, then round again"
    );
    let named = property(Gen3VolumeInput::Seed(0), Gen3VolumeInput::Age);
    assert_eq!(first_free_seed(&[&named]), 1);
    assert_eq!(
        first_free_seed(&[&property(Gen3VolumeInput::Age, Gen3VolumeInput::Age)]),
        0
    );
}

fn h2_function(
    kind: blam_tags::tag_function::FunctionType,
    low: f32,
    high: f32,
) -> Arc<TagFunction> {
    use blam_tags::tag_function::{FunctionEncoding, H2Function};
    let mut function = H2Function::new(kind);
    function.set_clamp_range(low, high).unwrap();
    Arc::new(TagFunction::parse_encoded(FunctionEncoding::H2, &function.to_bytes()).unwrap())
}

/// A constant, which reads nothing.
pub(in crate::app::model_preview) fn fixed(value: f32) -> Gen3VolumeProperty {
    use blam_tags::tag_function::FunctionType;
    let function = h2_function(FunctionType::Constant, value, value);
    Gen3VolumeProperty {
        function,
        ..property(Gen3VolumeInput::Invalid, Gen3VolumeInput::Invalid)
    }
}

/// Its input, from `low` to `high`.
pub(in crate::app::model_preview) fn reading(input: Gen3VolumeInput, low: f32, high: f32) -> Gen3VolumeProperty {
    use blam_tags::tag_function::FunctionType;
    Gen3VolumeProperty {
        function: h2_function(FunctionType::Identity, low, high),
        ..property(input, Gen3VolumeInput::Invalid)
    }
}

/// A row of 4 profiles a unit apart, white, alpha by `alpha`.
pub(in crate::app::model_preview) fn definition(reach: bool, alpha: Gen3VolumeProperty) -> Gen3VolumeDefinition {
    Gen3VolumeDefinition {
        length: fixed(4.0),
        offset: fixed(0.0),
        density: fixed(1.0),
        profile_length: fixed(0.5),
        thickness: fixed(0.5),
        color: fixed(1.0),
        alpha,
        intensity: fixed(2.0),
        brightness_ratio: 1.0,
        blend: AlphaBlendMode::AddSrcTimesSrcAlpha,
        bitmap: None,
        sampler: None,
        sort_layer: blam_sim::render::render_quads::GlobalSortLayer::Normal,
        own_terms: reach,
        circular: None,
        depth_fade: None,
        lod: None,
        precompiled: None,
        effect_material: None,
        fog: false,
    }
}

pub(in crate::app::model_preview) fn at(definition: Gen3VolumeDefinition) -> Gen3LightVolumeAt {
    Gen3LightVolumeAt {
        object: 0,
        node: 0,
        position: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        follow: blam_sim::render::render_view::PartFollow::Turned,
        only_under: None,
        scale_by: String::new(),
        secondary_by: String::new(),
        seeds: [0.0; SEEDS],
        times: Arc::new(EffectTimes::read_nothing()),
        event: 0,
        definition: Arc::new(definition),
    }
}

/// Whether `volume` has none of Reach's map, disc or baked rows.
pub(in crate::app::model_preview) fn has_no_reach_parts(volume: &Gen3VolumeDefinition) -> bool {
    volume.bitmap.is_none() && volume.circular.is_none() && volume.precompiled.is_none()
}

/// A row read from `length`, `offset`, `density` and `color`, with its own
/// terms, as Halo 4's volumes are.
pub(in crate::app::model_preview) fn own_row(
    length: Gen3VolumeProperty,
    offset: Gen3VolumeProperty,
    density: Gen3VolumeProperty,
    color: Gen3VolumeProperty,
) -> Gen3VolumeDefinition {
    Gen3VolumeDefinition {
        length,
        offset,
        density,
        color,
        own_terms: true,
        ..definition(true, fixed(1.0))
    }
}

/// Side on, from 10 units out.
pub(in crate::app::model_preview) fn view(distance: f32) -> ViewFrame {
    ViewFrame {
        eye: [0.0, -distance, 0.0],
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    }
}

/// Reach's state 6 is the LOD amount, 1 with `lod enabled` off; Halo
/// 3's reads 0.
#[test]
fn reachs_lod_input_reads_the_amount_and_halo_3s_none() {
    let state = Gen3VolumeState {
        lod: 0.7,
        ..Default::default()
    };
    assert_eq!(Gen3VolumeInput::Lod.of(&state), 0.7);
    let alpha_of = |reach: bool| {
        let volume = at(definition(reach, reading(Gen3VolumeInput::Lod, 0.0, 1.0)));
        volume
            .quads(None, None, &view(10.0), 0.5, 0.0, 0.0)
            .first()
            .map(|quad| quad.color[3])
    };
    assert!(
        alpha_of(true).is_some_and(|alpha| alpha > 0.0),
        "{:?}",
        alpha_of(true)
    );
    assert_eq!(alpha_of(false), Some(0.0), "Halo 3's lod is the nearest, 0");
}

/// `calc_lod_amount`: in from the in distance over its feather, out to
/// the out distance over its, and nothing with `lod always 1.0`.
#[test]
fn a_reach_volume_fades_in_and_out_by_its_lod_distances() {
    let lod = DistanceVolumeLod::postprocessed([30.0, 15.0], [100.0, 0.0], false);
    assert_eq!(lod_amount(None, 1000.0), 1.0, "no lod, always whole");
    assert_eq!(lod_amount(Some(&lod), 30.0), 0.0);
    assert_eq!(lod_amount(Some(&lod), 37.5), 0.5);
    assert_eq!(lod_amount(Some(&lod), 50.0), 1.0);
    assert_eq!(lod_amount(Some(&lod), 100.0), 0.0);
    let quirk = DistanceVolumeLod {
        always_one: true,
        ..lod
    };
    assert_eq!(
        lod_amount(Some(&quirk), 50.0),
        0.0,
        "enabled and always 1 draws nothing"
    );
    let gated = |lod: Option<DistanceVolumeLod>, reach: bool, distance: f32| {
        let volume = at(Gen3VolumeDefinition {
            lod,
            ..definition(reach, fixed(1.0))
        });
        volume
            .quads(None, None, &view(distance), 0.5, 0.0, 0.0)
            .len()
    };
    assert_eq!(
        gated(Some(lod), true, 10.0),
        0,
        "nearer than its in distance"
    );
    assert_eq!(gated(Some(lod), true, 50.0), 4);
    assert_eq!(gated(None, false, 10.0), 4, "Halo 3's has no gate");
}

/// The postprocess's defaults: an out distance of none is 20, the in
/// distance at least epsilon, and each feather inverted over at least it.
#[test]
fn reachs_postprocess_fills_in_lod_distances_and_inverses() {
    let lod = DistanceVolumeLod::postprocessed([0.0, 0.0], [0.0, 10.0], false);
    assert_eq!(lod.far, DEFAULT_LOD_OUT);
    assert_eq!(lod.near, EPSILON);
    assert_eq!(lod.inverse_in, EPSILON.recip());
    assert_eq!(lod.inverse_out, 0.1);
    assert_eq!(
        DistanceVolumeLod::postprocessed([5.0, 2.0], [15.0, 10.0], false).far,
        15.0
    );
}

/// `lights__light_volume.hlsl`: Reach's alpha is by intensity too and its
/// colour at `V_ILLUM_EXPOSURE` and the stops; a baked row's carries its
/// own. Halo 3's is as it was.
#[test]
fn a_profile_colour_takes_intensity_on_alpha_and_each_games_exposure() {
    let state = Gen3VolumeState::default();
    let reach = definition(true, fixed(0.5));
    let halo3 = definition(false, fixed(0.5));
    // What a scalar function makes of a colour, at intensity 2.
    let lit = reach.color.color(&state)[0] * 2.0;
    let [red, _, _, alpha] = reach.profile_color(&state, None, [1.0, 2.0], 0.0);
    assert_eq!(red, lit * stops_alt_exposure(0.0)[1]);
    assert_eq!(alpha, 0.5 * 2.0 / 2.0);
    let [brighter, ..] = reach.profile_color(&state, None, [1.0, 2.0], 1.0);
    assert_eq!(brighter, lit * stops_alt_exposure(1.0)[1]);
    assert_ne!(brighter, red, "the stops reach it");
    let [red, _, _, alpha] = halo3.profile_color(&state, None, [1.0, 2.0], 1.0);
    assert_eq!(red, lit * FIXED_EXPOSURE);
    assert_eq!(
        alpha,
        0.5 * 2.0 / 2.0,
        "Halo 3's float4 colour scales alpha by intensity too"
    );
    let [red, _, _, alpha] = reach.profile_color(&state, Some([3.0, 0.0, 0.0]), [1.0, 2.0], 0.0);
    assert_eq!(red, 3.0 * stops_alt_exposure(0.0)[1], "unclamped");
    assert_eq!(
        alpha, 0.5,
        "a baked row's alpha is the ratio over the overdraw"
    );
    let multiply = Gen3VolumeDefinition {
        blend: AlphaBlendMode::Multiply,
        ..definition(true, fixed(0.5))
    };
    assert_eq!(
        multiply.profile_color(&state, None, [1.0, 1.0], 1.0)[0],
        lit,
        "a multiply is not exposed"
    );
}

/// `get_uses_any_of_these_states`: a constant reads nothing, a range
/// only when ranged, a modifier only with one.
#[test]
fn what_a_property_reads_besides_its_place() {
    assert!(!fixed(1.0).reads_more_than_its_place());
    assert!(!reading(Gen3VolumeInput::Percentile, 0.0, 1.0).reads_more_than_its_place());
    assert!(reading(Gen3VolumeInput::Age, 0.0, 1.0).reads_more_than_its_place());
    let unranged = Gen3VolumeProperty {
        range: Gen3VolumeInput::Age,
        ..reading(Gen3VolumeInput::Percentile, 0.0, 1.0)
    };
    assert!(
        !unranged.reads_more_than_its_place(),
        "an unranged function never reads its range"
    );
    let modified = Gen3VolumeProperty {
        adds: Some(true),
        modifier: Gen3VolumeInput::EffectA,
        ..unranged
    };
    assert!(modified.reads_more_than_its_place());
    let unmodified = Gen3VolumeProperty {
        adds: None,
        ..modified
    };
    assert!(!unmodified.reads_more_than_its_place());
}

/// `max profile count`: the most density and length can make, held to
/// 128; and a volume bakes when what it reads is the profile's place,
/// unless told not to.
#[test]
fn a_reach_volume_reading_only_its_place_precompiles_up_to_its_max() {
    assert_eq!(max_profile_count(&fixed(2.0), &fixed(3.5)), 7);
    assert_eq!(
        max_profile_count(&reading(Gen3VolumeInput::Age, 1.0, 4.0), &fixed(3.0)),
        12,
        "a curve's high end"
    );
    assert_eq!(
        max_profile_count(&fixed(100.0), &fixed(100.0)),
        MOST_PROFILES as usize
    );
    assert_eq!(max_profile_count(&fixed(-1.0), &fixed(3.0)), 0);
    let place = reading(Gen3VolumeInput::Percentile, 0.0, 1.0);
    let constant = fixed(1.0);
    let only_place = [
        &constant, &constant, &constant, &constant, &place, &place, &place, &place,
    ];
    let none = |_: &str| false;
    assert!(precompiles(none, &only_place, 4));
    assert!(!precompiles(none, &only_place, 0), "no rows to bake");
    assert!(!precompiles(
        |flag: &str| flag == "disable precompiled profiles",
        &only_place,
        4
    ));
    let age = reading(Gen3VolumeInput::Age, 0.0, 1.0);
    let live = [
        &constant, &constant, &constant, &constant, &place, &place, &age, &place,
    ];
    assert!(!precompiles(none, &live, 4));
    assert!(precompiles(
        |flag: &str| flag == "force precompile profiles",
        &live,
        4
    ));
}

/// The baked rows sit at `i / (max − 0.5)` and hold colour by intensity
/// squared by alpha, and draw `max` of them on the live spacing.
#[test]
fn a_baked_row_is_placed_by_its_max_and_draws_that_many() {
    let mut volume = definition(true, reading(Gen3VolumeInput::Percentile, 0.0, 1.0));
    let rows = volume.bake(3);
    assert_eq!(rows.len(), 3);
    let alpha = |index: f32| index / 2.5;
    // Intensity 2, squared.
    let white = volume.color.color(&Gen3VolumeState::default())[0] * 4.0;
    for (index, (color, thickness)) in rows.iter().enumerate() {
        assert!(
            (color[0] - white * alpha(index as f32)).abs() < 1e-5,
            "{index}: {color:?}"
        );
        assert_eq!(*thickness, 0.5);
    }
    volume.precompiled = Some(rows);
    let quads = at(volume).quads(None, None, &view(10.0), 0.5, 0.0, 0.0);
    assert_eq!(quads.len(), 3, "the max, not the live 4");
    let middle =
        |quad: &AntennaQuad| quad.corners.iter().map(|corner| corner[0]).sum::<f32>() / 4.0;
    assert!(
        (middle(&quads[1]) - middle(&quads[0]) - 1.0).abs() < 1e-5,
        "a unit apart, as live"
    );
}

/// With `BLAM_TEST_HREK`: Reach's volumes draw the `circular` disc from
/// its option's defaults with no map, fade on `on`, and a `lod enabled`
/// one reads its distances.
#[test]
fn kit_reach_volumes_read_circular_depth_fade_and_lod() {
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let first = |path: &str| {
        let tag = load_referenced_tag_from_source(&source, path, "light_volume_system", *b"ltvl")
            .expect(path);
        read_definition(
            &crate::app::model_preview::load::reader::TagReader::new(&source),
            elements(tag.root(), "light_volumes")[0],
        )
        .expect(path)
    };
    let headlights = first("objects\\vehicles\\human\\civilian\\cargo_truck\\fx\\headlights");
    assert!(headlights.own_terms);
    assert_eq!(headlights.circular, Some([1.1, 2.0]));
    assert!(headlights.bitmap.is_none(), "a disc samples no map");
    assert_eq!(headlights.depth_fade, Some(0.1));
    assert!(headlights.lod.is_none());
    let roof = first("levels\\solo\\m52\\fx\\roof_glow\\roof_glow");
    assert_eq!(
        roof.lod,
        Some(DistanceVolumeLod::postprocessed(
            [30.0, 15.0],
            [100.0, 0.0],
            false
        ))
    );
}

/// With `BLAM_TEST_HREK` (RH-FX): a Reach volume reads its `fog` option as
/// Halo 3's does (`lights\light_volume.hlsl` l.287–296 fogs at the profile
/// under `IF_CATEGORY_OPTION(fog, on)`): 45_aftship's man cannon (template
/// `_0_8_1_1`) fogs. Control: the pelican's thrusters (fog `off`, template
/// `_0_8_0_…`) do not, so the reading follows the option, not the game.
#[test]
fn kit_reach_volumes_read_their_fog() {
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let first = |path: &str| {
        let tag = load_referenced_tag_from_source(&source, path, "light_volume_system", *b"ltvl")
            .expect(path);
        read_definition(
            &crate::app::model_preview::load::reader::TagReader::new(&source),
            elements(tag.root(), "light_volumes")[0],
        )
        .expect(path)
    };
    let cannon = first("levels\\multi\\45_aftship\\fx\\front_blue_cannon");
    assert!(cannon.own_terms);
    assert!(cannon.fog, "the man cannon's volume fogs");
    let thrusters = first("objects\\vehicles\\human\\pelican\\fx\\running\\thrusters");
    assert!(thrusters.own_terms);
    assert!(!thrusters.fog, "control: fog off reads off");
}

/// With `BLAM_TEST_H3EK`: Halo 3's volumes keep their map, and none of
/// Reach's disc, fade, lod or baked rows.
#[test]
fn kit_halo_3_volumes_keep_their_map() {
    let Some(source) = kit_source(GameId::Halo3) else {
        return;
    };
    let path = "objects\\characters\\masterchief\\fx\\flashlight";
    let tag =
        load_referenced_tag_from_source(&source, path, "light_volume_system", *b"ltvl").expect(path);
    let volume = read_definition(
        &crate::app::model_preview::load::reader::TagReader::new(&source),
        elements(tag.root(), "light_volumes")[0],
    )
    .expect(path);
    assert!(!volume.own_terms && volume.bitmap.is_some());
    assert!(volume.circular.is_none() && volume.depth_fade.is_none() && volume.lod.is_none());
    assert!(volume.precompiled.is_none());
}

#[test]
fn two_volumes_get_different_seeds_inside_the_unit_range() {
    let (first, second) = (volume_seeds(0), volume_seeds(1));
    assert_ne!(first, second);
    assert!(
        first
            .iter()
            .chain(&second)
            .all(|seed| (0.0..=1.0).contains(seed))
    );
}

/// `effect_update_object` (Reach 360 tag_debug 0x82EB3128, Halo 4 360
/// 0x82F148D8) stops a looping effect while its `a` function is off, so its
/// volume draws nothing while the primary scale reads 0, `force always on`
/// or not. The controls: the scale on draws, and an empty scale (always
/// on, as `object_get_function_value` answers for it) draws.
#[test]
fn a_volume_draws_nothing_while_its_scale_reads_off() {
    let scaled = |scale_by: &str| Gen3LightVolumeAt {
        scale_by: scale_by.to_owned(),
        ..at(definition(true, fixed(1.0)))
    };
    let drawn = |volume: &Gen3LightVolumeAt, value: f32| {
        let values: blam_sim::objects::object_functions::FunctionValues =
            [("teleporter_active".to_owned(), value)].into_iter().collect();
        volume.quads(Some(&values), None, &view(10.0), 0.5, 0.0, 0.0).len()
    };
    assert_eq!(drawn(&scaled("teleporter_active"), 0.0), 0, "off by its scale");
    assert_eq!(drawn(&scaled("teleporter_active"), 1.0), 4, "the control: on by its scale");
    assert_eq!(drawn(&scaled(""), 0.0), 4, "the control: no scale is always on");
    assert!(
        scaled("teleporter_active").quads(None, None, &view(10.0), 0.5, 0.0, 0.0).is_empty(),
        "no values read 0"
    );
}

/// The effect attachments of `object` flagged `force always on`, each its
/// path and primary scale.
fn forced_effects(object: &blam_tags::TagFile) -> Vec<(String, String)> {
    blam_sim::objects::object_attachments::object_attachments(object, &[u32::from_be_bytes(*b"effe")])
        .into_iter()
        .filter(|attachment| attachment.force_on)
        .map(|attachment| (attachment.path, attachment.scale_by))
        .collect()
}

/// With `BLAM_TEST_HREK`: the Forge teleporter's effect attachment is the
/// one `force always on` effect (its `teleporter_active` is a Forge import
/// the preview never sets; its forced light and looping sound are not
/// effects), and the grav lift has none (the control). The forced effect's
/// volumes are read, yet draw nothing while `teleporter_active` reads 0, as
/// the game stops the effect then; with it at 1 they lay out (the control).
#[test]
fn kit_reach_forced_effect_attachments_still_stop_with_their_scale() {
    let Some(source) = kit_source(GameId::HaloReach) else {
        return;
    };
    let load = |path: &str| load_referenced_tag_from_source(&source, path, "crate", *b"bloc").expect(path);
    let teleporter = load("objects\\levels\\forge\\ff_teleporter_sender\\ff_teleporter_sender");
    let forced = forced_effects(&teleporter);
    eprintln!("teleporter forced effects: {forced:?}");
    assert_eq!(
        forced,
        [("objects\\levels\\forge\\ff_teleporter_sender\\fx\\teleporter".to_owned(), "teleporter_active".to_owned())]
    );
    let grav_lift = forced_effects(&load("objects\\levels\\forge\\ff_grav_lift\\ff_grav_lift"));
    eprintln!("grav lift forced effects: {grav_lift:?}");
    assert!(grav_lift.is_empty());

    // The effect's locations are `fx_base` and `fx_top`.
    let markers: Vec<_> = ["fx_base", "fx_top"]
        .into_iter()
        .enumerate()
        .map(|(at, name)| blam_sim::models::render_model_markers::RenderModelPreviewMarker {
            name: name.to_owned(),
            position: [0.0, 0.0, at as f32],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 1.0,
            ..Default::default()
        })
        .collect();
    let frame = |marker: &blam_sim::models::render_model_markers::RenderModelPreviewMarker| {
        (
            MarkerFrame {
                axes: marker.axes,
                position: marker.position,
                node: 0,
                bind: None,
            },
            0,
        )
    };
    let reader = crate::app::model_preview::load::reader::TagReader::new(&source);
    let volumes = read_h3_light_volumes(&reader, &teleporter, 0, &markers, frame);
    let laid_out = |value: f32| {
        let values: blam_sim::objects::object_functions::FunctionValues =
            [("teleporter_active".to_owned(), value)].into_iter().collect();
        volumes
            .iter()
            .filter(|volume| volume.layout(Some(&values), None, &view(3.0), 0.5, 0.0).is_some())
            .count()
    };
    let (off, on) = (laid_out(0.0), laid_out(1.0));
    eprintln!("teleporter volumes: {} read, {off} laid out off, {on} on", volumes.len());
    assert!(!volumes.is_empty(), "the forced effect's volumes are read");
    assert_eq!(off, 0, "stopped while its scale reads 0, forced or not");
    assert!(on > 0, "the control: on by its scale");
}
