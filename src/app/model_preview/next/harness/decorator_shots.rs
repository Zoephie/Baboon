//! Pixel tests of the decorator-set previews on the wgpu object view (one per
//! game): a kit set, loaded as the panel loads it, drawn windowless through
//! the object view's own draws (`object_shot::shoot_object`) with Game
//! Shaders on, covers more than [`MIN_DRAWN`] pixels. The control is the
//! same set with every type hidden (an empty patch), which must draw
//! nothing but the background. Each test also checks the frame went to the
//! set's own draw, not the plain look.

use blam_render::render::render::ModelGpuFrame;
use crate::app::model_preview::frame::build_frame;
use crate::app::model_preview::harness::kit::{kit_preview, kit_root, kit_source};
use blam_render::harness::device::gpu_for;
use crate::app::model_preview::next::harness::object_shot::{ObjectRig, shoot_object};
use crate::app::model_preview::state::ModelPreviewState;
use crate::core::game::GameId;

/// The shots' size.
const SIZE: [u32; 2] = [256, 256];

/// The fewest pixels a set must cover (of 65536).
const MIN_DRAWN: usize = 300;

/// How far a channel may stray from the control before a pixel counts.
const TOLERANCE: u8 = 8;

/// Pixels (RGBA, top row first) whose colour differs from `control`'s at
/// the same place by more than [`TOLERANCE`] in any channel.
fn differing(shot: &[u8], control: &[u8]) -> usize {
    shot.chunks(4).zip(control.chunks(4)).filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > TOLERANCE)).count()
}

/// Distinct colours of `pixels`.
fn colours(pixels: &[u8]) -> usize {
    pixels.chunks(4).map(|p| [p[0], p[1], p[2]]).collect::<std::collections::HashSet<_>>().len()
}

/// The kit's first tag of `extension` under `root`, as a tag path.
fn first_tag(root: &std::path::Path, extension: &str) -> Option<String> {
    let found = walkdir::WalkDir::new(root).into_iter().filter_map(Result::ok).find(|e| e.path().extension().is_some_and(|x| x == extension))?;
    Some(found.path().strip_prefix(root).ok()?.with_extension("").to_string_lossy().replace('/', "\\"))
}

/// `path` of `game`'s kit drawn with Game Shaders on, against the control
/// (every type hidden), through `expected` (the set's draw's name).
fn shoot_set(test: &str, game: GameId, path: Option<&str>, extension: &str, group: [u8; 4], expected: &str) {
    let (Some(root), Some(source)) = (kit_root(game), kit_source(game)) else { return };
    let Some(gpu) = gpu_for(test) else { return };
    let Some(path) = path.map(str::to_owned).or_else(|| first_tag(&root, extension)) else {
        eprintln!("{test}: no {extension} in the kit");
        return;
    };
    let mut data = kit_preview(&root, game, &path, extension, group);
    data.set_textures(Vec::new(), true);
    // The ground grid hidden: what is measured is the set's own pixels. A
    // set laid about the origin has the grid's world axes in view (Halo 4's
    // juniper: background, minor lines, red X, green Y), one far from it only
    // the minor lines; the grid draws the same either way, under the set's
    // composite or in the plain look its empty control falls to.
    let mut state = ModelPreviewState { game_shaders: true, show_grid: false, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(SIZE[0] as f32, SIZE[1] as f32));
    let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
    let mut rig = ObjectRig::build(gpu, Some(&source), &frame).unwrap_or_else(|why| panic!("{path}: {why}"));
    assert_eq!(rig.draws[0].name(), expected, "{path}: {:?}", rig.notes);
    let shot = rig.shoot(gpu, &frame, SIZE);
    let notes = &rig.notes;
    let empty = ModelGpuFrame { visible_batches: Vec::new(), ..frame.clone() };
    let (control, _) = shoot_object(gpu, Some(&source), &empty, SIZE).unwrap_or_else(|why| panic!("{path}: the control: {why}"));
    let drawn = differing(&shot.ldr, &control.ldr);
    eprintln!("{test} {path}: {drawn} pixels drawn, {} errors, notes {notes:?}", shot.stats.errors.len());
    assert!(shot.stats.errors.is_empty() && shot.stats.pipelines_failed == 0, "{path}: {:?}", shot.stats.errors);
    assert!(colours(&control.ldr) <= 2, "the control (every type hidden) draws only the background: {} colours", colours(&control.ldr));
    assert!(drawn > MIN_DRAWN, "{path}: {drawn} pixels drawn, at most {MIN_DRAWN}");
}

#[test]
fn halo3_decorator_set_draws_pixels() {
    shoot_set("halo3_decorator_set_draws_pixels", GameId::Halo3, Some("levels\\shared\\decorators\\outskirts_tall_grass\\isolation_deadgrass"), "decorator_set", *b"dctr", "Halo 3 decorators");
}

#[test]
fn odst_decorator_set_draws_pixels() {
    shoot_set("odst_decorator_set_draws_pixels", GameId::Halo3Odst, None, "decorator_set", *b"dctr", "Halo 3 decorators");
}

#[test]
fn reach_decorator_set_draws_pixels() {
    shoot_set("reach_decorator_set_draws_pixels", GameId::HaloReach, Some("levels\\shared\\decorators\\grass_arid\\grass_arid"), "decorator_set", *b"dctr", "Reach decorators");
}

#[test]
fn halo4_decorator_set_draws_pixels() {
    shoot_set(
        "halo4_decorator_set_draws_pixels",
        GameId::Halo4,
        Some("levels\\multi\\ca_gore_valley\\decorators\\ca_longbow_juniper_bush\\ca_longbow_juniper_bush"),
        "decorator_set",
        *b"dctr",
        "Halo 4 decorators",
    );
}

#[test]
fn halo2_decorator_set_draws_pixels() {
    shoot_set("halo2_decorator_set_draws_pixels", GameId::Halo2, None, "decorator_set", *b"DECR", "Halo 2 decorators");
}

#[test]
fn ce_detail_object_collection_draws_pixels() {
    shoot_set("ce_detail_object_collection_draws_pixels", GameId::HaloCe, None, "detail_object_collection", *b"dobc", "Halo CE detail objects");
}

/// The measure itself: a shot against itself differs nowhere; one pixel
/// changed past the tolerance counts once, within it not at all.
#[test]
fn differing_counts_changed_pixels() {
    let control = vec![10u8; 16];
    assert_eq!(differing(&control, &control), 0);
    let mut shot = control.clone();
    shot[4] = 10 + TOLERANCE + 1;
    shot[8] = 10 + TOLERANCE;
    assert_eq!(differing(&shot, &control), 1);
    assert_eq!(colours(&control), 1);
}

/// The GL preview's decorator behaviour checks (`harness/shot/gl_render.rs`),
/// on the object view's draws: the same sets, angles, times and thresholds.
/// Each picture is loaded as the panel loads it (`shot_frame`) and drawn by
/// `shoot_object`; what counts as drawn is measured against the same frame
/// with nothing shown (the background alone), not a guessed clear colour.
mod behaviour {
    use super::*;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use blam_render::rasterizer::Gpu;
    use crate::app::model_preview::next::harness::object_shot::save_png;
    use crate::core::source::TagSource;

    /// `shot` as `options` say, drawn through the object view: RGBA, bottom
    /// row first. With `empty`, the same frame with nothing shown.
    fn picture(gpu: &Gpu, source: &TagSource, shot: &Shot, options: &ShotOptions, empty: bool) -> Vec<u8> {
        let mut loaded = shot_frame(source, shot, options);
        if empty {
            loaded.frame.visible_batches.clear();
        }
        let (drawn, notes) = shoot_object(gpu, Some(source), &loaded.frame, SHOT_SIZE).unwrap_or_else(|why| panic!("{}: the draws did not build: {why}", shot.model));
        assert!(drawn.stats.errors.is_empty() && drawn.stats.pipelines_failed == 0, "{}: {:?} (notes {notes:?})", shot.model, drawn.stats.errors);
        drawn.ldr
    }

    /// Pixels of `pixels` not `background`'s, give or take a step of
    /// rounding (GL's `drawn_pixels`).
    fn drawn_over(pixels: &[u8], background: &[u8]) -> usize {
        pixels.chunks(4).zip(background.chunks(4)).filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 1)).count()
    }

    /// Pixels two pictures differ at, colour only (GL's `changed_pixels`).
    fn changed(a: &[u8], b: &[u8]) -> usize {
        a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a[..3] != b[..3]).count()
    }

    fn set_shot(model: &str, shaders: bool, yaw: f32, pitch: f32, kind: &str) -> Shot {
        Shot { model: model.to_owned(), shaders, lights: false, yaw, pitch, kind: Some(kind.to_owned()) }
    }

    /// `game`'s decorator sets `swaying` and `still` with Game Shaders at 0
    /// and 2.5 s from `pitch`: both draw each time, the swaying set moves
    /// more than `min_moved` pixels, the still set none (the control).
    fn assert_sways_only_in_wind(test: &str, game: GameId, [swaying, still]: [&str; 2], pitch: f32, min_moved: usize) {
        let Some(source) = kit_source(game) else { return };
        let Some(gpu) = gpu_for(test) else { return };
        let at = |time: f32| ShotOptions { time, ..ShotOptions::new(game) };
        let (swaying, still) = (set_shot(swaying, true, 0.6, pitch, "decorator_set"), set_shot(still, true, 0.6, pitch, "decorator_set"));
        let background = picture(gpu, &source, &swaying, &at(0.0), true);
        let [swaying_before, swaying_after, still_before, still_after] =
            [(&swaying, 0.0), (&swaying, 2.5), (&still, 0.0), (&still, 2.5)].map(|(shot, time)| picture(gpu, &source, shot, &at(time), false));
        let drawn = |pixels: &[u8]| drawn_over(pixels, &background);
        eprintln!(
            "{test}: drawn {} / {} / {} / {}; moved {} and {}",
            drawn(&swaying_before),
            drawn(&swaying_after),
            drawn(&still_before),
            drawn(&still_after),
            changed(&swaying_before, &swaying_after),
            changed(&still_before, &still_after)
        );
        assert!(drawn(&swaying_before) > 10_000 && drawn(&still_before) > 10_000, "both sets drew");
        // Still drawn once moved: a set that vanished would count as moved too.
        assert!(drawn(&swaying_after) > 10_000 && drawn(&still_after) > 10_000, "both sets drew later");
        assert!(changed(&swaying_before, &swaying_after) > min_moved, "the wind moved the swaying set");
        assert_eq!(changed(&still_before, &still_after), 0, "nothing moved the still set");
    }

    /// `game`'s screen-facing decorators at `path` (of `kind`): with Game
    /// Shaders they cover as much of the picture from two headings a
    /// quarter-turn apart; baked (the control), they all but vanish edge-on
    /// from one of them.
    fn assert_faces_eye(test: &str, game: GameId, path: &str, kind: &str) {
        let Some(source) = kit_source(game) else { return };
        let Some(gpu) = gpu_for(test) else { return };
        let options = ShotOptions::new(game);
        let background = picture(gpu, &source, &set_shot(path, true, 0.0, 0.05, kind), &options, true);
        let covered = |shaders: bool, yaw: f32| drawn_over(&picture(gpu, &source, &set_shot(path, shaders, yaw, 0.05, kind), &options, false), &background) as f32;
        let ratio = |a: f32, b: f32| a.min(b) / a.max(b).max(1.0);
        let quarter = std::f32::consts::FRAC_PI_2;
        let (turning_along, turning_across) = (covered(true, 0.0), covered(true, quarter));
        let (along, across) = (covered(false, 0.0), covered(false, quarter));
        eprintln!("{test}: Game Shaders {turning_along} / {turning_across}; baked {along} / {across}");
        // One heading must draw: two empty pictures give a ratio of 0 as well.
        assert!(along.max(across) > 10_000.0, "baked, the set drew from one heading");
        let turning = ratio(turning_along, turning_across);
        assert!(turning > 0.6, "with Game Shaders they face the eye from both: {turning}");
        let baked = ratio(along, across);
        assert!(baked < 0.4, "baked one way, they go edge-on from one: {baked}");
    }

    /// With `BLAM_TEST_H3EK`: the Isolation dead grass (`wind + dynamic
    /// lights`) sways; the Bunkerworld crapweed (`still + dynamic lights`)
    /// does not.
    #[test]
    fn wgpu_halo_3_decorator_set_sways_only_in_the_wind() {
        assert_sways_only_in_wind(
            "wgpu_halo_3_decorator_set_sways_only_in_the_wind",
            GameId::Halo3,
            ["levels\\shared\\decorators\\outskirts_tall_grass\\isolation_deadgrass", "levels\\dlc\\bunkerworld\\decorators\\crapweed"],
            0.12,
            10_000,
        );
    }

    /// With `BLAM_TEST_HREK`: the M70 gorse (`billboard + wind`) sways; the
    /// M20 rocks (`solid mesh`) hold still.
    #[test]
    fn wgpu_reach_decorator_set_sways_only_in_the_wind() {
        assert_sways_only_in_wind(
            "wgpu_reach_decorator_set_sways_only_in_the_wind",
            GameId::HaloReach,
            ["levels\\shared\\decorators\\gorse_bush\\gorse_bush_m70", "levels\\shared\\decorators\\rock_small_m20\\rock_small_m20"],
            0.2,
            5_000,
        );
    }

    /// With `BLAM_TEST_H4EK`: `bush_a` (`billboard + wind`) sways; the crash
    /// site's rocks (`solid mesh`) hold still.
    #[test]
    fn wgpu_halo_4_decorator_set_sways_only_in_the_wind() {
        assert_sways_only_in_wind(
            "wgpu_halo_4_decorator_set_sways_only_in_the_wind",
            GameId::Halo4,
            ["environments\\shared\\decorators\\bush_a\\bush_a", "environments\\shared\\decorators\\crash\\crash_rock_med\\crash_rock_med"],
            0.2,
            5_000,
        );
    }

    /// `game`'s set at `path` with the Distance card's fade and shown level
    /// as given, at `scale` times the fit, still: what the level tests draw.
    fn at_distance(game: GameId, scale: f32, fade: bool, level: usize) -> ShotOptions {
        ShotOptions {
            scale: Some(scale),
            decorator_layout: crate::app::model_preview::decorators::Layout { fade, level, sway: false, ..Default::default() },
            ..ShotOptions::new(game)
        }
    }

    /// Each cull block of the Reach set `path` in `frame`, as the object
    /// view's draws measure it (`ReachDecoratorMaterial::draw_now` through
    /// the preview's lens): its distance from the eye, `x`, and
    /// `render_decorators`' choice. Also the set's levels.
    #[allow(clippy::type_complexity)]
    fn reach_block_choices(source: &TagSource, path: &str, frame: &ModelGpuFrame) -> (Vec<blam_sim::decorators::decorator_bake_reach::DecoratorLod>, Vec<(f32, f32, Option<(usize, f32, bool)>)>) {
        use crate::app::model_preview::load::TagReader;
        use blam_sim::render::render_view::View;
        use crate::app::model_preview::next::games::halo3::object_decorators::direct_view;
        use blam_render::decorators::decorators::gen3_set;
        use blam_render::decorators::decorators::shown_types;
        use blam_render::decorators::decorators_reach::DECORATOR_THROTTLE;
        use blam_render::decorators::decorators_reach::reach_lod_choice;
        use blam_render::decorators::decorators_reach::reach_lod_distance;
        use blam_render::decorators::decorators_reach::REACH_WHOLE_END;
        use blam_render::decorators::decorators_reach::preview_definition;
        use blam_render::decorators::decorators_reach::set_blocks;
        let tag = TagReader::new(source).load(path, "decorator_set", *b"dctr").expect("the set");
        let view = direct_view(&View::of_orbit(&frame.camera, SHOT_SIZE));
        let fov = (crate::app::model_preview::common::camera::PERSPECTIVE_FOV_Y * 0.5).tan();
        let set = gen3_set(frame).expect("a gen3 set");
        let definition = preview_definition(blam_sim::decorators::decorator_bake_reach::set_definition_from_tag(&tag), set, REACH_WHOLE_END);
        let resolved = [definition.render_model.is_some(), definition.lod_models[0].is_some(), definition.lod_models[1].is_some(), definition.lod_models[2].is_some()];
        let levels: Vec<_> = definition.postprocessed_levels(resolved).iter().map(|level| level.lod).collect();
        let blocks = set_blocks(set, &shown_types(set, frame), definition);
        let choices = blocks
            .bsps
            .iter()
            .flat_map(|bsp| bsp.clusters.iter().flatten())
            .map(|block| {
                let [x, y, z] = block.center;
                let p = view.position;
                let distance = ((x - p[0]).powi(2) + (y - p[1]).powi(2) + (z - p[2]).powi(2)).sqrt();
                let lod = reach_lod_distance(distance, block.radius, fov, DECORATOR_THROTTLE);
                (distance, lod, reach_lod_choice(&levels, lod))
            })
            .collect();
        (levels, choices)
    }

    /// With `BLAM_TEST_HREK`: Reach's arid grass up close draws its nearest
    /// level whole either way (the control: the fade changes nothing);
    /// stood back into its first cross-fade the fade changes the picture;
    /// the third level shown, with the fade off, swaps the model drawn.
    ///
    /// "Stood back" is not GL's half of the fit of the default 4-unit patch.
    /// The wgpu rule divides every distance by MCC's throttle, the tag's 1 ×
    /// 3 at the default video setting (`reach::decorators::DECORATOR_THROTTLE`,
    /// `mcc_decorator_throttle`, MCC `sub_18003AEF8`), where GL's took the
    /// tag's 1. Through the preview's lens (tan 30°) a block's `x` is
    /// `(d − r)·1.7187·0.577/3 ≈ 0.33(d − r)`, so the Base level's
    /// cross-fade (`x` 6 to 10) is 18 to 30 units past a block's sphere. At
    /// half the fit the 4-unit patch stands 11–13 units off (`x` 2.7–3.6:
    /// whole, the fade changes nothing, which is what MCC draws there); at a
    /// quarter it is inside the band (`reach_lod_probe`: all four blocks at
    /// fade 0.62–0.84) but 4 units at 24 cover about 110 of 760 rows, and
    /// thin grass at stipple level 2–3 against level 1 changed 49 pixels.
    /// So the far shot is a patch the band can fill: 40 units a side at
    /// the default's density (25 000), at twice its own fit. Its blocks then
    /// stand from about 10 to 45 units off, those 18–30 past their spheres
    /// (a block's radius is about 2.4) cross-fading; at least
    /// [`CROSS_FADING_BLOCKS`] of them must, by the draws' own rule, before
    /// the picture is asked to differ by GL's 500 pixels.
    /// The fewest of the far patch's blocks that must cross-fade.
    const CROSS_FADING_BLOCKS: usize = 10;

    #[test]
    fn wgpu_reach_decorators_cross_fade_between_levels() {
        let test = "wgpu_reach_decorators_cross_fade_between_levels";
        let game = GameId::HaloReach;
        let Some(source) = kit_source(game) else { return };
        let Some(gpu) = gpu_for(test) else { return };
        let shot = set_shot("levels\\shared\\decorators\\grass_arid\\grass_arid", true, 0.6, 0.3, "decorator_set");
        let pixels = |scale: f32, fade: bool, level: usize| picture(gpu, &source, &shot, &at_distance(game, scale, fade, level), false);
        let near_background = picture(gpu, &source, &shot, &at_distance(game, 8.0, false, 0), true);
        let far = |fade: bool| ShotOptions {
            scale: Some(2.0),
            decorator_layout: crate::app::model_preview::decorators::Layout { size: 40.0, count: 25_000, fade, sway: false, ..Default::default() },
            ..ShotOptions::new(game)
        };
        let far_background = picture(gpu, &source, &shot, &far(false), true);
        let near = [pixels(8.0, false, 0), pixels(8.0, true, 0)];
        let drawn = drawn_over(&near[0], &near_background);
        assert!(drawn > 10_000, "the grass drew: {drawn}");
        assert_eq!(changed(&near[0], &near[1]), 0, "up close the fade changes nothing");
        let framed = shot_frame(&source, &shot, &far(true));
        let (levels, choices) = reach_block_choices(&source, &shot.model, &framed.frame);
        let fading = choices.iter().filter(|(_, _, choice)| choice.is_some_and(|(_, fade, next)| next && fade < 1.0)).count();
        let xs: Vec<f32> = choices.iter().map(|(_, x, _)| *x).collect();
        eprintln!(
            "{test}: levels {levels:?}; {} blocks, x {:.1} to {:.1}, {fading} cross-fading",
            choices.len(),
            xs.iter().copied().fold(f32::INFINITY, f32::min),
            xs.iter().copied().fold(f32::NEG_INFINITY, f32::max)
        );
        assert!(fading >= CROSS_FADING_BLOCKS, "the far framing puts {fading} blocks in a cross-fade, under {CROSS_FADING_BLOCKS}");
        let far = [picture(gpu, &source, &shot, &far(false), false), picture(gpu, &source, &shot, &far(true), false)];
        // Both pictures drew: a fade that blanked the grass would differ too.
        for (picture, image) in [("off", &far[0]), ("on", &far[1])] {
            assert!(drawn_over(image, &far_background) > 0, "stood back, the fade {picture} drew nothing");
        }
        let faded = changed(&far[0], &far[1]);
        let level_3 = pixels(8.0, false, 2);
        let level_3_drawn = drawn_over(&level_3, &near_background);
        let swapped = changed(&near[0], &level_3);
        eprintln!("{test}: near {drawn}, far fade changed {faded}, level 3 drew {level_3_drawn}, swapped {swapped}");
        assert!(faded > 500, "stood back, the levels cross-fade");
        assert!(level_3_drawn > 1_000, "the third level drew: {level_3_drawn}");
        assert!(swapped > 1_000, "the shown level swaps the model");
    }

    /// With `BLAM_TEST_H4EK`: Halo 4's juniper up close draws its nearest
    /// level whole either way (the control: the fade changes nothing);
    /// stood back with the fade on, another level draws.
    #[test]
    fn wgpu_halo_4_decorators_swap_levels_with_distance() {
        let test = "wgpu_halo_4_decorators_swap_levels_with_distance";
        let game = GameId::Halo4;
        let Some(source) = kit_source(game) else { return };
        let Some(gpu) = gpu_for(test) else { return };
        let shot = set_shot("levels\\multi\\ca_gore_valley\\decorators\\ca_longbow_juniper_bush\\ca_longbow_juniper_bush", true, 0.6, 0.3, "decorator_set");
        let pixels = |scale: f32, fade: bool| picture(gpu, &source, &shot, &at_distance(game, scale, fade, 0), false);
        let near_background = picture(gpu, &source, &shot, &at_distance(game, 8.0, false, 0), true);
        let far_background = picture(gpu, &source, &shot, &at_distance(game, 0.5, false, 0), true);
        let near = [pixels(8.0, false), pixels(8.0, true)];
        assert!(drawn_over(&near[0], &near_background) > 10_000, "the juniper drew");
        assert_eq!(changed(&near[0], &near[1]), 0, "up close the fade changes nothing");
        let far = [pixels(0.5, false), pixels(0.5, true)];
        // Both pictures drew: a level swap to nothing would differ too.
        for (picture, image) in [("off", &far[0]), ("on", &far[1])] {
            assert!(drawn_over(image, &far_background) > 0, "stood back, the fade {picture} drew nothing");
        }
        let swapped = changed(&far[0], &far[1]);
        eprintln!("{test}: stood back, the fade changed {swapped}");
        assert!(swapped > 200, "stood back, another level draws");
    }

    /// With `BLAM_TEST_H4EK`: a Halo 4 set's composite grades through the
    /// preview's lookup (the default camera fx's, loaded with the set), so
    /// the juniper draws in colour over the background. The control: the
    /// same frame without the lookup reads the white stand-in and comes out
    /// one colour, as every Halo 4 set did before the set's composite took
    /// the lookup (GL-P1).
    #[test]
    fn wgpu_halo_4_decorator_set_takes_the_previews_grading() {
        let test = "wgpu_halo_4_decorator_set_takes_the_previews_grading";
        let game = GameId::Halo4;
        let Some(source) = kit_source(game) else { return };
        let Some(gpu) = gpu_for(test) else { return };
        let shot = set_shot("levels\\multi\\ca_gore_valley\\decorators\\ca_longbow_juniper_bush\\ca_longbow_juniper_bush", true, 0.6, 0.3, "decorator_set");
        let loaded = shot_frame(&source, &shot, &ShotOptions::new(game));
        assert!(loaded.frame.preview.h4.color_grading.is_some(), "the kit's default camera fx names a lookup");
        let draw = |frame: &ModelGpuFrame| shoot_object(gpu, Some(&source), frame, SHOT_SIZE).unwrap_or_else(|why| panic!("{why}")).0.ldr;
        let graded = draw(&loaded.frame);
        let mut bare = loaded.frame;
        std::sync::Arc::make_mut(&mut bare.preview).h4.color_grading = None;
        let ungraded = draw(&bare);
        eprintln!("{test}: {} colours graded, {} without the lookup", colours(&graded), colours(&ungraded));
        assert!(colours(&graded) > 100, "graded, the juniper draws in colour: {} colours", colours(&graded));
        assert!(colours(&ungraded) <= 2, "the control: without the lookup, one colour");
    }

    /// With `BLAM_TEST_H2EK`: Halo 2's grass field turns to the eye through
    /// its own vertex shader with Game Shaders; baked, it goes edge-on.
    #[test]
    fn wgpu_halo_2_decorators_turn_to_the_eye_with_game_shaders() {
        assert_faces_eye(
            "wgpu_halo_2_decorators_turn_to_the_eye_with_game_shaders",
            GameId::Halo2,
            "scenarios\\decorators\\grass\\grass_field\\grass_field",
            "decorator_set",
        );
    }

    /// With `BLAM_TEST_HCEEK`: Halo CE's viewer-facing detail objects turn
    /// about the vertical to the eye with Game Shaders; baked, edge-on.
    #[test]
    fn wgpu_halo_ce_detail_objects_turn_to_the_eye_with_game_shaders() {
        assert_faces_eye(
            "wgpu_halo_ce_detail_objects_turn_to_the_eye_with_game_shaders",
            GameId::HaloCe,
            "effects\\detail_objects\\grass_field\\grass_field",
            "detail_object_collection",
        );
    }

    /// Diagnosis (GL-P1): `BABOON_DECORATOR_PROBE=<folder>` shoots a set
    /// several ways and says what each drew: the draws, their notes and
    /// stats, the HDR's largest half and its non-finite halves, and the
    /// LDR's colours; each picture saved as a PNG there.
    #[test]
    #[ignore = "diagnosis: set BABOON_DECORATOR_PROBE"]
    fn decorator_probe() {
        let Some(folder) = std::env::var_os("BABOON_DECORATOR_PROBE").map(std::path::PathBuf::from) else { return };
        let Some(gpu) = gpu_for("decorator_probe") else { return };
        let report = |name: &str, source: &TagSource, frame: &ModelGpuFrame, size: [u32; 2]| {
            let mut rig = ObjectRig::build(gpu, Some(source), frame).unwrap_or_else(|why| panic!("{name}: {why}"));
            let names: Vec<&str> = rig.draws.iter().map(|draw| draw.name()).collect();
            let shot = rig.shoot(gpu, frame, size);
            let largest = shot.hdr.iter().filter(|half| (**half & 0x7c00) != 0x7c00).map(|half| half & 0x7fff).max().unwrap_or(0);
            let unfinite = shot.hdr.iter().filter(|half| (**half & 0x7c00) == 0x7c00).count();
            let stats = &shot.stats;
            eprintln!(
                "PROBE {name}: draws {names:?} notes {:?}; stages {} draws {} triangles {} waiting {} errors {:?}; hdr largest {largest:#06x} unfinite {unfinite}; ldr colours {} first {:?} centre {:?}",
                rig.notes,
                stats.stages,
                stats.draws,
                stats.triangles,
                stats.draws_waiting,
                stats.errors,
                colours(&shot.ldr),
                &shot.ldr[..4],
                &shot.ldr[(size[1] as usize / 2 * size[0] as usize + size[0] as usize / 2) * 4..][..4],
            );
            save_png(&folder.join(format!("{name}.png")), &shot.ldr, size);
        };
        for (game, path, label) in [
            (GameId::Halo4, "levels\\multi\\ca_gore_valley\\decorators\\ca_longbow_juniper_bush\\ca_longbow_juniper_bush", "h4"),
            (GameId::HaloReach, "levels\\shared\\decorators\\grass_arid\\grass_arid", "reach"),
        ] {
            let (Some(root), Some(source)) = (kit_root(game), kit_source(game)) else { continue };
            for scale in [8.0f32, 1.0, 0.5] {
                for fade in [false, true] {
                    let options = at_distance(game, scale, fade, 0);
                    let loaded = shot_frame(&source, &set_shot(path, true, 0.6, 0.3, "decorator_set"), &options);
                    report(&format!("{label}_shot_frame_scale{scale}_fade{fade}"), &source, &loaded.frame, SHOT_SIZE);
                    if scale == 8.0 && !fade {
                        report(&format!("{label}_shot_frame_256"), &source, &loaded.frame, SIZE);
                        let mut data = loaded.data.clone();
                        data.set_textures(Vec::new(), true);
                        let bare = build_frame(&data, &loaded.state, loaded.rect, options.time, loaded.frame.background, &[]);
                        report(&format!("{label}_no_textures"), &source, &bare, SHOT_SIZE);
                        let mut data = kit_preview(&root, game, path, "decorator_set", *b"dctr");
                        data.set_textures(Vec::new(), true);
                        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
                        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
                        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(SIZE[0] as f32, SIZE[1] as f32));
                        let kit_frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
                        report(&format!("{label}_as_shoot_set"), &source, &kit_frame, SIZE);
                    }
                }
            }
        }
    }

    /// Diagnosis (GL-P1), CPU only: Reach's grass at each distance and fade,
    /// what `render_decorators`' rule picks per block from the view the
    /// draws see (`ReachDecoratorMaterial::draw_now`'s inputs).
    #[test]
    #[ignore = "diagnosis: set BABOON_DECORATOR_PROBE"]
    fn reach_lod_probe() {
        if std::env::var_os("BABOON_DECORATOR_PROBE").is_none() {
            return;
        }
        let game = GameId::HaloReach;
        let Some(source) = kit_source(game) else { return };
        let path = "levels\\shared\\decorators\\grass_arid\\grass_arid";
        for scale in [8.0f32, 1.0, 0.5, 0.25] {
            for fade in [false, true] {
                let loaded = shot_frame(&source, &set_shot(path, true, 0.6, 0.3, "decorator_set"), &at_distance(game, scale, fade, 0));
                let (levels, choices) = reach_block_choices(&source, path, &loaded.frame);
                eprintln!("LOD scale {scale} fade {fade}: levels {levels:?}");
                for (distance, x, choice) in choices {
                    eprintln!("LOD   block: distance {distance} x {x} choice {choice:?}");
                }
            }
        }
    }

    /// The measures themselves: a picture over itself draws nothing and
    /// changes nothing; a step of one is rounding, a step of two is drawn,
    /// and any colour step is a change (alpha is not).
    #[test]
    fn the_measures_count_what_they_say() {
        let background = vec![10u8; 16];
        assert_eq!((drawn_over(&background, &background), changed(&background, &background)), (0, 0));
        let mut picture = background.clone();
        picture[0] = 11;
        picture[4] = 12;
        picture[11] = 99;
        assert_eq!(drawn_over(&picture, &background), 1);
        assert_eq!(changed(&picture, &background), 2);
    }
}
