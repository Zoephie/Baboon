//! Pixel tests of the decorator-set previews on the wgpu object view (one per
//! game): a kit set, loaded as the panel loads it, drawn windowless through
//! the object view's own draws (`object_shot::shoot_object`) with Game
//! Shaders on, covers more than [`MIN_DRAWN`] pixels. The control is the
//! same set with every type hidden (an empty patch), which must draw
//! nothing but the background. Each test also checks the frame went to the
//! set's own draw, not the plain look.

use crate::app::model_preview::frame::{ModelGpuFrame, build_frame};
use crate::app::model_preview::harness::kit::{kit_preview, kit_root, kit_source};
use crate::app::model_preview::next::harness::device::gpu_for;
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
    let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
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
