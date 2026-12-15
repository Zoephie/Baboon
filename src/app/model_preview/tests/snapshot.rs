//! The snapshot, drawn: real models of each game through the object view's
//! draws on wgpu (`next::harness::object_shot`), headless, matted by
//! `next::host::snapshot` as the viewport's snapshot hook does. First its
//! premise, that every game blends the background in linearly, so two
//! renders give each pixel's colour and cover.
//!
//! The renders are the view's LDR target, eight bits a channel, stored
//! bottom row first as the wgpu snapshot mattes them (GL's tests read half
//! floats); the snapshot's image is top row first.

use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::harness::kit::kit_source;
use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotFrame, ShotOptions, shot_frame};
use crate::app::model_preview::next::gpu::Gpu;
use crate::app::model_preview::next::harness::device;
use crate::app::model_preview::next::effects::held_bloom::{HeldBloom, WHOLE as WHOLE_WINDOW};
use crate::app::model_preview::next::harness::object_shot::ObjectRig;
use crate::app::model_preview::snapshot::{SnapshotImage, SnapshotRequest};
use crate::core::game::GameId;
use crate::core::source::TagSource;

/// An object of each game whose kit is set, and its kind.
const MODELS: &[(GameId, &str, &str)] = &[
    (GameId::HaloCe, "vehicles\\scorpion\\scorpion", "vehicle"),
    (GameId::HaloCe, "characters\\cyborg\\cyborg", "biped"),
    (GameId::Halo2, "objects\\characters\\masterchief\\masterchief", "biped"),
    (GameId::Halo3, "objects\\characters\\masterchief\\masterchief", "biped"),
    (GameId::HaloReach, "objects\\characters\\spartans\\spartans", "biped"),
    (GameId::HaloReach, "objects\\vehicles\\human\\warthog\\warthog", "vehicle"),
    (GameId::Halo4, "objects\\characters\\storm_masterchief\\storm_masterchief", "biped"),
    // A hologram: its own surface, bloom and combine.
    (GameId::Halo4, "objects\\characters\\storm_cortana\\storm_cortana", "biped"),
];

/// The largest side a snapshot draws whole in these tests.
const WHOLE: i32 = 16384;

fn shot(model: &str, kind: &str, shaders: bool) -> Shot {
    Shot { model: model.to_owned(), shaders, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) }
}

fn gpu(test: &str) -> Option<&'static Gpu> {
    device::gpu_for(test)
}

/// `frame`'s draws from `source`, built as the view builds them.
fn rig(gpu: &Gpu, source: &TagSource, frame: &ModelGpuFrame) -> ObjectRig {
    ObjectRig::build(gpu, Some(source), frame).unwrap_or_else(|why| panic!("the draws did not build: {why}"))
}

/// The frame on each of `backgrounds`, adding the bloom built once from it
/// on black, as the snapshot draws its pictures (`effects::held_bloom`,
/// GL's `draw_floats` with `held_bloom`): as floats from 0 to 1.
fn on_backgrounds_held(gpu: &Gpu, rig: &mut ObjectRig, frame: &ModelGpuFrame, backgrounds: &[f32]) -> Vec<Vec<f32>> {
    let held = HeldBloom::new();
    held.capture(|| on_background(gpu, rig, frame, 0.0));
    backgrounds.iter().map(|&background| held.hold(WHOLE_WINDOW, || on_background(gpu, rig, frame, background))).collect()
}

/// `frame` drawn on a grey `background`, as the snapshot draws its
/// pictures (no grid, no hover), as floats from 0 to 1.
fn on_background(gpu: &Gpu, rig: &mut ObjectRig, frame: &ModelGpuFrame, background: f32) -> Vec<f32> {
    let mut frame = frame.clone();
    frame.background = [background; 3];
    frame.show_grid = false;
    frame.highlight.clear();
    rig.shoot(gpu, &frame, SHOT_SIZE).ldr.iter().map(|&byte| f32::from(byte) / 255.0).collect()
}

/// How far the render on mid grey is from halfway between the renders on
/// black and on white, at worst: 0 where each pixel is `C + T · background`.
/// A pixel the eight-bit target clamps on white is left out: the matte reads
/// the same clamped pictures.
fn worst_nonlinearity(black: &[f32], grey: &[f32], white: &[f32]) -> (f32, usize) {
    let mut worst = (0.0f32, 0);
    for (at, ((black, grey), white)) in black.iter().zip(grey).zip(white).enumerate() {
        // Alpha is the targets' own bookkeeping, not the picture.
        if at % 4 == 3 || *white >= 1.0 {
            continue;
        }
        let off = (grey - (black + white) / 2.0).abs();
        if off > worst.0 {
            worst = (off, at / 4);
        }
    }
    worst
}

/// A pass that read the background other than linearly would fail the
/// premise check: here, a frame squared after its background went in.
#[test]
fn the_premise_check_catches_a_frame_not_linear_in_its_background() {
    let frame = |background: f32| -> Vec<f32> {
        // One pixel: half a red surface over the background, then squared.
        let pixel = [0.25 + 0.5 * background, 0.5 * background, 0.5 * background, 1.0];
        pixel.iter().map(|channel| channel * channel).collect()
    };
    let (worst, _) = worst_nonlinearity(&frame(0.0), &frame(0.5), &frame(1.0));
    assert!(worst > 0.05, "squared after the background: {worst}");
    let linear = |background: f32| vec![0.25 + 0.5 * background, 0.5 * background, 0.5 * background, 1.0];
    assert!(worst_nonlinearity(&linear(0.0), &linear(0.5), &linear(1.0)).0 < 1e-6);
}

/// The matte's premise, on each game's models, with Game Shaders on (bloom
/// too) and off: each pixel of the frame is `C + T · background`, so the
/// render on mid grey is halfway between those on black and on white, to
/// the eight-bit target's rounding.
#[test]
fn every_games_frame_is_linear_in_its_background() {
    let Some(gpu) = gpu("every_games_frame_is_linear_in_its_background") else { return };
    let mut ran = 0;
    let mut failures = Vec::new();
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        for shaders in [false, true] {
            let mut options = ShotOptions::new(*game);
            options.bloom = true;
            options.time = 1.5;
            let ShotFrame { frame, .. } = shot_frame(&source, &shot(model, kind, shaders), &options);
            let mut rig = rig(gpu, &source, &frame);
            // As the snapshot draws them: black first, building the bloom the
            // others add as it is.
            let mut pictures = on_backgrounds_held(gpu, &mut rig, &frame, &[0.0, 0.5, 1.0]).into_iter();
            let (black, grey, white) = (pictures.next().unwrap(), pictures.next().unwrap(), pictures.next().unwrap());
            let label = format!("{game:?} {model} shaders {shaders}");
            // Covered: some of the background hidden, white showing less than
            // black plus the whole background.
            let covered = black
                .as_chunks::<4>().0.iter()
                .zip(white.as_chunks::<4>().0.iter())
                .filter(|(b, w)| (0..3).any(|c| w[c] - b[c] < 0.99))
                .count();
            let (worst, at) = worst_nonlinearity(&black, &grey, &white);
            let (x, y) = (at % SHOT_SIZE[0] as usize, at / SHOT_SIZE[0] as usize);
            let px = |floats: &[f32]| floats[at * 4..at * 4 + 4].to_vec();
            eprintln!(
                "{label}: {covered} pixels cover; worst {worst} at {x},{y}: black {:?} grey {:?} white {:?}",
                px(&black),
                px(&grey),
                px(&white)
            );
            if covered < 1000 {
                failures.push(format!("{label}: the model drew only {covered} pixels"));
            }
            // Eight bits: the grey's half step, and a step of rounding each side.
            if worst > 2.5 / 255.0 {
                failures.push(format!("{label}: {worst} off linear at {x},{y}"));
            }
            ran += 1;
        }
    }
    eprintln!("ran {ran}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A snapshot of `frame` at `size` pixels, the helpers `helpers` over it at
/// `scale` of the viewport (`SHOT_SIZE` points), in tiles of `limit`.
fn snapshot(gpu: &Gpu, rig: &mut ObjectRig, frame: &ModelGpuFrame, size: [i32; 2], helpers: Vec<eframe::egui::ClippedPrimitive>, font: Option<&eframe::egui::ColorImage>, limit: i32) -> SnapshotImage {
    let scale = size[0] as f32 / SHOT_SIZE[0] as f32;
    let request = SnapshotRequest::new(frame.clone(), size, helpers, SHOT_SIZE.map(|edge| edge as f32), scale);
    rig.snapshot(gpu, &request, font, limit).expect("a snapshot").finished()
}

/// Halo 3's Master Chief, whose bloom spreads past his outline: the snapshot
/// of him, with `bloom` on or off, and his renders on black and white.
fn halo_3_chief(gpu: &Gpu, bloom: bool) -> Option<(SnapshotImage, Vec<f32>, Vec<f32>)> {
    let source = kit_source(GameId::Halo3)?;
    let size = SHOT_SIZE.map(|edge| edge as i32);
    let mut options = ShotOptions::new(GameId::Halo3);
    options.bloom = bloom;
    options.time = 1.5;
    let ShotFrame { frame, .. } = shot_frame(&source, &shot("objects\\characters\\masterchief\\masterchief", "biped", true), &options);
    let mut rig = rig(gpu, &source, &frame);
    let image = snapshot(gpu, &mut rig, &frame, size, Vec::new(), None, WHOLE);
    let mut pictures = on_backgrounds_held(gpu, &mut rig, &frame, &[0.0, 1.0]).into_iter();
    let (black, white) = (pictures.next().unwrap(), pictures.next().unwrap());
    Some((image, black, white))
}

/// The pixel of a render (bottom row first) under pixel `at` of an image
/// (top row first) `width` × `height`.
fn stored(at: usize, width: usize, height: usize) -> usize {
    (height - 1 - at / width) * width + at % width
}

/// A pixel that shows the whole background: nothing covers it.
fn all_background(black: &[f32], white: &[f32]) -> bool {
    (0..3).all(|c| white[c] - black[c] > 0.999)
}

/// The snapshot's image is the matte of its two renders, as
/// [`matte_pixel`](crate::app::model_preview::snapshot::matte_pixel) makes
/// it; where nothing covers the background and no light is added, it is
/// clear, with no colour; and the bloom past the model's outline (where
/// with bloom off the renders show the whole background) is kept, as cover,
/// where with bloom off (the control) there is none.
///
/// The image is compared premultiplied, as compositing reads it: the
/// renders are eight bits, so where the bloom adds a step or two the cover
/// is a step or two and the straight colour (`c / alpha`) is a ratio of
/// single steps, anywhere from 0 to 255; GL's half floats hid this.
#[test]
fn the_snapshot_has_no_background_and_keeps_the_glow() {
    let Some(gpu) = gpu("the_snapshot_has_no_background_and_keeps_the_glow") else { return };
    let Some((image, black, white)) = halo_3_chief(gpu, true) else { return };
    let Some((plain, plain_black, plain_white)) = halo_3_chief(gpu, false) else { return };
    let [width, height] = SHOT_SIZE.map(|edge| edge as usize);
    // `BABOON_SNAPSHOT_SHOTS`: keep the image, to look at.
    if let Some(folder) = std::env::var_os("BABOON_SNAPSHOT_SHOTS") {
        let folder = std::path::PathBuf::from(folder);
        let _ = std::fs::create_dir_all(&folder);
        image::RgbaImage::from_raw(width as u32, height as u32, image.rgba.clone())
            .expect("a whole image")
            .save(folder.join("halo3_chief_bloom.png"))
            .expect("save the snapshot");
    }
    assert_eq!((image.width, image.height), (width, height));
    let premultiplied = |pixel: [f32; 4]| [pixel[0] * pixel[3], pixel[1] * pixel[3], pixel[2] * pixel[3], pixel[3]].map(|value| (value * 255.0).round() as u8);
    let (mut worst, mut worst_at) = (0u8, 0);
    let (mut clear, mut glowing, mut plain_glowing) = (0, 0, 0);
    for at in 0..width * height {
        // The renders are bottom row first; the image top row first.
        let render = stored(at, width, height);
        let (b, w) = (&black[render * 4..render * 4 + 4], &white[render * 4..render * 4 + 4]);
        let pixel = &image.rgba[at * 4..at * 4 + 4];
        let expected = premultiplied(crate::app::model_preview::snapshot::matte_pixel([b[0], b[1], b[2]], [w[0], w[1], w[2]]));
        let shown = premultiplied(std::array::from_fn(|channel| f32::from(pixel[channel]) / 255.0));
        let off = shown.iter().zip(expected).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0);
        if off > worst {
            (worst, worst_at) = (off, at);
        }
        if all_background(b, w) && b[..3].iter().all(|channel| *channel <= 0.5 / 255.0) {
            assert_eq!(pixel, [0, 0, 0, 0], "background at {},{} must be clear", at % width, at / width);
            clear += 1;
        }
        // Past the outline: the renders with bloom off show the background whole.
        if all_background(&plain_black[render * 4..render * 4 + 4], &plain_white[render * 4..render * 4 + 4]) {
            glowing += usize::from(pixel[3] > 0);
            plain_glowing += usize::from(plain.rgba[at * 4 + 3] > 0);
        }
    }
    let render = stored(worst_at, width, height);
    eprintln!(
        "worst {worst} at {},{}: image {:?}, black {:?}, white {:?}; {clear} clear, {glowing} glowing past the outline, {plain_glowing} with bloom off",
        worst_at % width,
        worst_at / width,
        &image.rgba[worst_at * 4..worst_at * 4 + 4],
        &black[render * 4..render * 4 + 4],
        &white[render * 4..render * 4 + 4]
    );
    // A step of rounding, the shader's against the CPU's.
    assert!(worst <= 2, "the image is off the matte by {worst}");
    assert!(clear > 100_000, "most of the frame is clear: {clear}");
    assert!(glowing > 10_000, "the bloom past his outline is kept: {glowing}");
    assert_eq!(plain_glowing, 0, "with bloom off, nothing glows past his outline");
}

/// The held bloom draws the frame that built it: at the size it was built
/// at, through the whole window, each game's frame with Game Shaders and
/// bloom on is its own (a step of rounding); through a window of the left
/// half (the control) some model's is not. Where they differ is printed.
#[test]
fn a_held_bloom_draws_the_frame_that_built_it() {
    let Some(gpu) = gpu("a_held_bloom_draws_the_frame_that_built_it") else { return };
    let mut failures = Vec::new();
    let (mut ran, mut controls_off) = (0, 0);
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        let mut options = ShotOptions::new(*game);
        options.time = 1.5;
        options.bloom = true;
        let ShotFrame { frame, .. } = shot_frame(&source, &shot(model, kind, true), &options);
        let mut rig = rig(gpu, &source, &frame);
        let own = on_background(gpu, &mut rig, &frame, 0.0);
        let held = HeldBloom::new();
        held.capture(|| on_background(gpu, &mut rig, &frame, 0.0));
        let whole = held.hold(WHOLE_WINDOW, || on_background(gpu, &mut rig, &frame, 0.0));
        let half = held.hold([0.0, 0.0, 0.5, 1.0], || on_background(gpu, &mut rig, &frame, 0.0));
        // The frame's own again, after the others: what the draws carry from
        // one frame to the next (a flare's occlusion, a simulation), which
        // is no part of the hold, shows as these two differing.
        let again = on_background(gpu, &mut rig, &frame, 0.0);
        let steps = |a: &[f32], b: &[f32]| -> Vec<u8> { a.iter().zip(b).map(|(a, b)| ((a - b).abs() * 255.0).round() as u8).collect() };
        let past_one = |off: &[u8]| off.as_chunks::<4>().0.iter().filter(|pixel| pixel[..3].iter().any(|&step| step > 1)).count();
        let carried = past_one(&steps(&own, &again));
        let held_against_again = past_one(&steps(&again, &whole));
        eprintln!("{game:?} {model}: its own drawn again off the first at {carried} pixels; the held off that one at {held_against_again}");
        let (off, control) = (steps(&own, &whole), steps(&own, &half));
        let worst = off.iter().enumerate().filter(|(at, _)| at % 4 != 3).max_by_key(|(_, step)| **step).map_or((0, 0), |(at, step)| (at / 4, *step));
        let count = off.as_chunks::<4>().0.iter().filter(|pixel| pixel[..3].iter().any(|&step| step > 1)).count();
        let control_count = control.as_chunks::<4>().0.iter().filter(|pixel| pixel[..3].iter().any(|&step| step > 1)).count();
        let label = format!("{game:?} {model}");
        let (x, y) = (worst.0 % SHOT_SIZE[0] as usize, worst.0 / SHOT_SIZE[0] as usize);
        eprintln!("{label}: held off its own at {count} pixels, worst {} at {x},{y} (stored rows); the half window off at {control_count}", worst.1);
        if worst.1 > 1 {
            failures.push(format!("{label}: the held bloom is off its own by {} at {count} pixels", worst.1));
        }
        controls_off += usize::from(control_count > 0);
        ran += 1;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    if ran > 0 {
        assert!(controls_off > 0, "the half window changed no model's picture: the check cannot see the held bloom");
    }
}

/// What [`after`] draws between the frame at 1.5 s and the next one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Between {
    Nothing,
    /// A snapshot of the first frame.
    Snapshot,
    /// The first frame drawn again past the next one's time, as a stand-in
    /// for a snapshot that moved the simulations on.
    LaterFrame,
}

/// The frame at 1.5 s of one load of `model`, which each of [`after`]'s
/// runs draws: every clock keeps the load it runs for, so runs on loads of
/// their own would differ by that alone.
fn first_frame(source: &TagSource, game: GameId, model: &str, kind: &str) -> ShotFrame {
    let mut options = ShotOptions::new(game);
    options.time = 1.5;
    options.bloom = true;
    shot_frame(source, &shot(model, kind, true), &options)
}

/// The frame after `first` then `next`, with `between` drawn in between, on
/// draws of their own (their simulations fresh). Both frames are built from
/// `first`'s load, so they share its geometry id and the draws' simulations
/// carry from one to the next as the view's do.
fn after(gpu: &Gpu, source: &TagSource, first: &ShotFrame, next: f32, between: Between) -> Vec<u8> {
    let second = crate::app::model_preview::frame::build_frame(&first.data, &first.state, first.rect, next, first.frame.background, &[]);
    assert_eq!(second.geometry_id, first.frame.geometry_id);
    let mut rig = rig(gpu, source, &first.frame);
    rig.shoot(gpu, &first.frame, SHOT_SIZE);
    match between {
        Between::Nothing => {}
        Between::Snapshot => {
            snapshot(gpu, &mut rig, &first.frame, SHOT_SIZE.map(|edge| edge as i32), Vec::new(), None, WHOLE);
        }
        Between::LaterFrame => {
            let mut later = first.frame.clone();
            later.time = next + 0.1;
            rig.shoot(gpu, &later, SHOT_SIZE);
        }
    }
    rig.shoot(gpu, &second, SHOT_SIZE).ldr
}

/// A snapshot draws the frame on screen again without moving anything on:
/// the frame after it is as it would have been without it. The comparison
/// isn't blind: drawing the frame again at a later time in the snapshot's
/// place changes the next frame, on the models whose effects and shaders
/// move.
#[test]
fn a_snapshot_leaves_the_simulations_where_the_frame_on_screen_left_them() {
    let Some(gpu) = gpu("a_snapshot_leaves_the_simulations_where_the_frame_on_screen_left_them") else { return };
    let mut ran = 0;
    let mut moving = 0;
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        let first = first_frame(&source, *game, model, kind);
        let plain = after(gpu, &source, &first, 1.6, Between::Nothing);
        let snapped = after(gpu, &source, &first, 1.6, Between::Snapshot);
        let label = format!("{game:?} {model}");
        assert!(snapped == plain, "{label}: the next frame changed");
        let moved = after(gpu, &source, &first, 1.6, Between::LaterFrame);
        if moved != plain {
            moving += 1;
        }
        ran += 1;
    }
    eprintln!("ran {ran}; {moving} change when a later frame is drawn in the snapshot's place");
    if ran > 0 {
        assert!(moving > 0, "the comparison sees a draw that moved the simulations on");
    }
}

/// The snapshot's picture is the viewport's own frame: where the snapshot
/// is opaque, it is the frame drawn on black, to a step of rounding. The
/// control: the frame turned a little is not, at many of those pixels.
#[test]
fn the_snapshots_render_is_the_viewports_frame() {
    let Some(gpu) = gpu("the_snapshots_render_is_the_viewports_frame") else { return };
    let size = SHOT_SIZE.map(|edge| edge as i32);
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        for shaders in [false, true] {
            let mut options = ShotOptions::new(*game);
            options.time = 1.5;
            let ShotFrame { frame, .. } = shot_frame(&source, &shot(model, kind, shaders), &options);
            let mut rig = rig(gpu, &source, &frame);
            let image = snapshot(gpu, &mut rig, &frame, size, Vec::new(), None, WHOLE);
            let viewport = on_background(gpu, &mut rig, &frame, 0.0);
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            let control = on_background(gpu, &mut rig, &turned, 0.0);
            let label = format!("{game:?} {model} shaders {shaders}");
            assert_eq!(image.rgba.len(), viewport.len(), "{label}: the two pictures differ in size");
            let (mut opaque, mut worst, mut control_off, mut off_count, mut worst_at) = (0, 0u8, 0, 0, 0);
            for at in 0..image.width * image.height {
                if image.rgba[at * 4 + 3] != 255 {
                    continue;
                }
                opaque += 1;
                let render = stored(at, image.width, image.height);
                let byte = |floats: &[f32], channel: usize| (floats[render * 4 + channel] * 255.0).round() as u8;
                let off = |floats: &[f32]| (0..3).map(|channel| image.rgba[at * 4 + channel].abs_diff(byte(floats, channel))).max().unwrap_or(0);
                let step = off(&viewport);
                off_count += usize::from(step > 2);
                if step > worst {
                    (worst, worst_at) = (step, at);
                }
                if off(&control) > 8 {
                    control_off += 1;
                }
            }
            eprintln!(
                "{label}: {opaque} opaque; worst {worst} at {},{} ({off_count} pixels past 2); the turned control off at {control_off}",
                worst_at % image.width,
                worst_at / image.width
            );
            // An empty snapshot would compare nothing and pass.
            assert!(opaque > 1000, "{label}: only {opaque} opaque pixels");
            assert!(worst <= 2, "{label}: off the viewport's frame by {worst}");
            assert!(control_off * 10 > opaque, "{label}: the turned control matched: the check cannot tell a wrong picture");
        }
    }
}

/// An orange square over an empty corner of the viewport, tessellated at
/// `pixels_per_point`, and egui's font atlas, which shapes sample.
fn corner_helper(pixels_per_point: f32) -> (Vec<eframe::egui::ClippedPrimitive>, eframe::egui::ColorImage) {
    let ctx = eframe::egui::Context::default();
    let _ = crate::app::run_ui_test(&ctx, Default::default(), |_| {});
    let corner = eframe::egui::Rect::from_min_size(eframe::egui::pos2(10.0, 10.0), eframe::egui::vec2(40.0, 30.0));
    let shape = eframe::egui::Shape::rect_filled(corner, 0.0, eframe::egui::Color32::from_rgb(255, 128, 0));
    let helpers = ctx.tessellate(vec![eframe::egui::epaint::ClippedShape::new(eframe::egui::Rect::EVERYTHING, shape)], pixels_per_point);
    (helpers, crate::app::model_preview::next::host::snapshot::font_atlas(&ctx))
}

fn pixel(image: &SnapshotImage, x: usize, y: usize) -> Vec<u8> {
    image.rgba[(y * image.width + x) * 4..(y * image.width + x) * 4 + 4].to_vec()
}

/// The viewport's egui helpers (markers, the armature, the bounding sphere)
/// are in the snapshot as they are on screen, over the frame: a shape painted
/// over an empty corner of the viewport is there in its own colour, whole;
/// beside it (the control) the snapshot is clear.
#[test]
fn the_snapshot_has_the_helpers_shown_over_the_frame() {
    let Some(gpu) = gpu("the_snapshot_has_the_helpers_shown_over_the_frame") else { return };
    let Some(source) = kit_source(GameId::Halo3) else { return };
    let size = SHOT_SIZE.map(|edge| edge as i32);
    let mut options = ShotOptions::new(GameId::Halo3);
    options.time = 1.5;
    let ShotFrame { frame, .. } = shot_frame(&source, &shot("objects\\characters\\masterchief\\masterchief", "biped", true), &options);
    let (helpers, font) = corner_helper(1.0);
    let mut rig = rig(gpu, &source, &frame);
    let image = snapshot(gpu, &mut rig, &frame, size, helpers, Some(&font), WHOLE);
    assert_eq!(pixel(&image, 30, 25), [255, 128, 0, 255], "the helper, whole");
    assert_eq!(pixel(&image, 70, 25), [0, 0, 0, 0], "beside it, clear");
}

/// A tiled snapshot puts the helpers on the pixels an untiled one does:
/// drawn over the tiles once they are zoomed, never zoomed with them.
#[test]
fn a_tiled_snapshot_puts_the_helpers_where_an_untiled_one_does() {
    let Some(gpu) = gpu("a_tiled_snapshot_puts_the_helpers_where_an_untiled_one_does") else { return };
    let Some(source) = kit_source(GameId::Halo3) else { return };
    let size = SHOT_SIZE.map(|edge| edge as i32 * 2);
    let mut options = ShotOptions::new(GameId::Halo3);
    options.time = 1.5;
    let ShotFrame { frame, .. } = shot_frame(&source, &shot("objects\\characters\\masterchief\\masterchief", "biped", true), &options);
    let (helpers, font) = corner_helper(2.0);
    let mut rig = rig(gpu, &source, &frame);
    let whole = snapshot(gpu, &mut rig, &frame, size, helpers.clone(), Some(&font), WHOLE);
    let tiled = snapshot(gpu, &mut rig, &frame, size, helpers, Some(&font), 256);
    // The square spans (20, 20) to (100, 80) in pixels at 2×.
    for (x, y) in [(21, 21), (60, 50), (99, 79)] {
        assert_eq!(pixel(&whole, x, y), [255, 128, 0, 255], "untiled helper at ({x}, {y})");
        assert_eq!(pixel(&tiled, x, y), [255, 128, 0, 255], "tiled helper at ({x}, {y})");
    }
    let (beside_tiled, beside_whole) = (pixel(&tiled, 101, 50), pixel(&whole, 101, 50));
    let off = beside_tiled.iter().zip(&beside_whole).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(off <= Some(8), "beside it, as untiled: {beside_tiled:?} against {beside_whole:?}");
}

/// `image` halved each way, each pixel the mean of the four it covers, in
/// premultiplied colour (as compositing sees it), back to straight.
fn halved(image: &SnapshotImage) -> Vec<[f32; 4]> {
    let (width, height) = (image.width / 2, image.height / 2);
    let mut out = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0.0f32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let at = ((2 * y + dy) * image.width + 2 * x + dx) * 4;
                let alpha = image.rgba[at + 3] as f32 / 255.0;
                for channel in 0..3 {
                    sum[channel] += image.rgba[at + channel] as f32 / 255.0 * alpha;
                }
                sum[3] += alpha;
            }
            out.push(sum.map(|value| value / 4.0));
        }
    }
    out
}

/// A snapshot at 2× is the same picture as at 1×, with more pixels: halved,
/// it matches the 1× one, its bloom as wide relative to the picture. Pixel
/// for pixel at edges they differ (each samples its own pixels), so what is
/// compared is the mean, and how much glows past the outline.
#[test]
fn a_snapshot_at_twice_the_size_is_the_same_picture() {
    let Some(gpu) = gpu("a_snapshot_at_twice_the_size_is_the_same_picture") else { return };
    let size = SHOT_SIZE.map(|edge| edge as i32);
    let mut failures = Vec::new();
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        for shaders in [false, true] {
            let mut options = ShotOptions::new(*game);
            options.time = 1.5;
            options.bloom = true;
            let ShotFrame { frame, .. } = shot_frame(&source, &shot(model, kind, shaders), &options);
            let mut rig = rig(gpu, &source, &frame);
            let one = snapshot(gpu, &mut rig, &frame, size, Vec::new(), None, WHOLE);
            let two_whole = snapshot(gpu, &mut rig, &frame, size.map(|edge| edge * 2), Vec::new(), None, WHOLE);
            if let Some(folder) = std::env::var_os("BABOON_SNAPSHOT_SHOTS") {
                let folder = std::path::PathBuf::from(folder);
                let _ = std::fs::create_dir_all(&folder);
                let name = format!("{game:?}_{}_{shaders}", model.rsplit('\\').next().unwrap_or(model));
                for (image, suffix) in [(&one, "1x"), (&two_whole, "2x")] {
                    let _ = ::image::RgbaImage::from_raw(image.width as u32, image.height as u32, image.rgba.clone())
                        .map(|png| png.save(folder.join(format!("{name}_{suffix}.png"))));
                }
            }
            // An empty or wrongly sized image would make the mean NaN and the
            // glow sums zero, which passes.
            let label = format!("{game:?} {model} shaders {shaders}");
            assert_eq!((one.width, one.height), (size[0] as usize, size[1] as usize), "{label}: 1x size");
            assert_eq!((two_whole.width, two_whole.height), (2 * one.width, 2 * one.height), "{label}: 2x size");
            let two = halved(&two_whole);
            let premultiplied = |at: usize| {
                let alpha = one.rgba[at * 4 + 3] as f32 / 255.0;
                [0, 1, 2].map(|channel| one.rgba[at * 4 + channel] as f32 / 255.0 * alpha).into_iter().chain([alpha]).collect::<Vec<_>>()
            };
            let mut difference = 0.0f64;
            // The glow's reach: the cover of faint pixels, summed, which
            // neither rounds a barely-there pixel in nor out.
            let (mut glow_one, mut glow_two) = (0f64, 0f64);
            for (at, two) in two.iter().enumerate() {
                let one = premultiplied(at);
                difference += one.iter().zip(two).map(|(a, b)| (a - b).abs() as f64).sum::<f64>();
                if one[3] < 0.2 {
                    glow_one += one[3] as f64;
                }
                if two[3] < 0.2 {
                    glow_two += two[3] as f64;
                }
            }
            let mean = difference / (two.len() * 4) as f64;
            eprintln!("{label}: mean difference {mean:.5}; faint cover {glow_one:.0} at 1×, {glow_two:.0} at 2× halved");
            if mean > 0.01 {
                failures.push(format!("{label}: mean difference {mean:.5}"));
            }
            let (low, high) = (glow_one.min(glow_two), glow_one.max(glow_two));
            if high > 20.0 && low < high * 0.8 {
                failures.push(format!("{label}: faint cover {glow_one:.0} at 1× but {glow_two:.0} at 2×"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A snapshot too large for the GPU to draw at once is drawn in tiles, each a
/// window of the picture, adding the bloom built once from the whole of it:
/// put together, they are the snapshot drawn whole, with no seam where they
/// meet. Here the tiles are made small, to be many.
#[test]
fn a_snapshot_drawn_in_tiles_is_the_snapshot_drawn_whole() {
    let Some(gpu) = gpu("a_snapshot_drawn_in_tiles_is_the_snapshot_drawn_whole") else { return };
    let size = SHOT_SIZE.map(|edge| edge as i32 * 2);
    let mut failures = Vec::new();
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        for shaders in [false, true] {
            let mut options = ShotOptions::new(*game);
            options.time = 1.5;
            options.bloom = true;
            let ShotFrame { frame, .. } = shot_frame(&source, &shot(model, kind, shaders), &options);
            let mut rig = rig(gpu, &source, &frame);
            let whole = snapshot(gpu, &mut rig, &frame, size, Vec::new(), None, WHOLE);
            let tiled = snapshot(gpu, &mut rig, &frame, size, Vec::new(), None, 1024);
            // `BABOON_SNAPSHOT_SHOTS`: keep both, and where they differ, to look at.
            if let Some(folder) = std::env::var_os("BABOON_SNAPSHOT_SHOTS") {
                let folder = std::path::PathBuf::from(folder);
                let _ = std::fs::create_dir_all(&folder);
                let name = format!("tiles_{game:?}_{}_{shaders}", model.rsplit('\\').next().unwrap_or(model));
                let difference: Vec<u8> = whole.rgba.chunks(4).zip(tiled.rgba.chunks(4)).flat_map(|(a, b)| {
                    let step = (0..4).map(|channel| a[channel].abs_diff(b[channel])).max().unwrap_or(0);
                    [step.saturating_mul(8), step.saturating_mul(8), step.saturating_mul(8), 255]
                }).collect();
                for (rgba, suffix) in [(&whole.rgba, "whole"), (&tiled.rgba, "tiled"), (&difference, "difference")] {
                    let _ = ::image::RgbaImage::from_raw(whole.width as u32, whole.height as u32, rgba.clone()).map(|png| png.save(folder.join(format!("{name}_{suffix}.png"))));
                }
            }
            let label = format!("{game:?} {model} shaders {shaders}");
            // `zip` truncates, and an empty pair makes the mean NaN, which
            // passes every bound below.
            let wanted = (size[0] as usize, size[1] as usize);
            assert_eq!((whole.width, whole.height), wanted, "{label}: whole size");
            assert_eq!((tiled.width, tiled.height), wanted, "{label}: tiled size");
            assert_eq!(tiled.rgba.len(), whole.rgba.len(), "{label}: tiled bytes");
            // Premultiplied, as compositing reads them: where the bloom adds a
            // step or two the cover is a step or two, and the straight colour a
            // ratio of single steps (see the glow test above).
            let premultiplied = |rgba: &[u8]| -> Vec<u8> {
                rgba.chunks(4).flat_map(|pixel| {
                    let alpha = u16::from(pixel[3]);
                    [0, 1, 2].map(|channel| ((u16::from(pixel[channel]) * alpha + 127) / 255) as u8).into_iter().chain([pixel[3]])
                }).collect()
            };
            let differences: Vec<u8> = premultiplied(&whole.rgba).iter().zip(&premultiplied(&tiled.rgba)).map(|(a, b)| a.abs_diff(*b)).collect();
            // The mean over the pixels within 8: a bloom or a tile's own
            // effect is broad and faint, which this sees; an edge's coverage
            // flipped is a pixel far off, which `big` below counts and bounds
            // on its own (eight-bit pictures flip more of them than GL's
            // half floats did, each up to 255).
            let small: Vec<u8> = differences.as_chunks::<4>().0.iter().filter(|pixel| pixel.iter().all(|&d| d <= 8)).flatten().copied().collect();
            let mean = small.iter().map(|&d| d as f64).sum::<f64>() / small.len().max(1) as f64;
            let worst = differences.iter().copied().max().unwrap_or(0);
            // Where the differences are: on the tiles' seams, or anywhere.
            // The margin is the snapshot's own at 2× (32 points, an eighth of
            // the limit at most).
            let tiles = crate::app::model_preview::next::host::snapshot::snapshot_tiles(size, 1024, 64).unwrap();
            let on_seam = |x: i32, y: i32| {
                tiles.iter().any(|tile| {
                    let [kx, ky, kw, kh] = tile.kept;
                    let near = |a: i32, b: i32| (a - b).abs() <= 2;
                    (near(x, kx) && kx > 0)
                        || (near(y, ky) && ky > 0)
                        || (near(x, kx + kw) && kx + kw < size[0])
                        || (near(y, ky + kh) && ky + kh < size[1])
                })
            };
            let (mut big, mut big_on_seams) = (0, 0);
            for (at, chunk) in differences.as_chunks::<4>().0.iter().enumerate() {
                if chunk.iter().any(|&d| d > 8) {
                    big += 1;
                    let (x, y) = ((at % size[0] as usize) as i32, size[1] - 1 - (at / size[0] as usize) as i32);
                    if on_seam(x, y) {
                        big_on_seams += 1;
                    }
                }
            }
            eprintln!("{label}: mean {mean:.4}, worst {worst}; {big} pixels off by more than 8, {big_on_seams} on seams");
            // A triangle's edge can fall a hair differently through a tile's
            // window, flipping a pixel's coverage here and there; a seam, or a
            // tile's own bloom, would be thousands of pixels, and on the seams.
            let pixels = (size[0] * size[1]) as usize;
            if mean > 0.002 || big * 10_000 > pixels || big_on_seams > 2 {
                failures.push(format!(
                    "{label}: tiles differ from whole by mean {mean:.4}, worst {worst}; {big} pixels, {big_on_seams} on seams"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
