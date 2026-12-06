//! The snapshot, drawn: real models of each game through the real renderer,
//! headless. First its premise, that every game blends the background in
//! linearly, so two renders give each pixel's colour and cover.

use crate::app::model_preview::harness::gl::headless_gl;
use crate::app::model_preview::harness::kit::kit_source;
use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotFrame, ShotOptions, shot_frame};
use crate::app::model_preview::renderer::ModelGlRenderer;
use crate::core::game::GameId;
use crate::core::source::TagSource;
use std::sync::Arc;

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

fn shot(model: &str, kind: &str, shaders: bool) -> Shot {
    Shot { model: model.to_owned(), shaders, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) }
}

/// How far the render on mid grey is from halfway between the renders on
/// black and on white, at worst: 0 where each pixel is `C + T · background`.
fn worst_nonlinearity(black: &[f32], grey: &[f32], white: &[f32]) -> (f32, usize) {
    let mut worst = (0.0f32, 0);
    for (at, ((black, grey), white)) in black.iter().zip(grey).zip(white).enumerate() {
        // Alpha is the targets' own bookkeeping, not the picture.
        if at % 4 == 3 {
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
        let pixel = [0.5 + 0.5 * background, 0.5 * background, 0.5 * background, 1.0];
        pixel.iter().map(|channel| channel * channel).collect()
    };
    let (worst, _) = worst_nonlinearity(&frame(0.0), &frame(0.5), &frame(1.0));
    assert!(worst > 0.05, "squared after the background: {worst}");
    let linear = |background: f32| vec![0.5 + 0.5 * background, 0.5 * background, 0.5 * background, 1.0];
    assert!(worst_nonlinearity(&linear(0.0), &linear(0.5), &linear(1.0)).0 < 1e-6);
}

/// The matte's premise, on each game's models, with Game Shaders on (bloom
/// too) and off: each pixel of the frame is `C + T · background`, so the
/// render on mid grey is halfway between those on black and on white.
#[test]
fn every_games_frame_is_linear_in_its_background() {
    let size = SHOT_SIZE.map(|edge| edge as i32);
    let mut ran = 0;
    let mut failures = Vec::new();
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        for shaders in [false, true] {
            let mut options = ShotOptions::new(*game);
            options.bloom = true;
            options.time = 1.5;
            let ShotFrame { frame, .. } = shot_frame(&source, &shot(model, kind, shaders), &options);
            let gl = Arc::new(headless_gl());
            let mut renderer = ModelGlRenderer::new(&gl).unwrap();
            // As the snapshot draws them: black first, building the bloom the
            // others add as it is.
            let [black, grey, white] = [(0.0, false), (0.5, true), (1.0, true)].map(|(background, held)| unsafe {
                crate::app::model_preview::renderer::draw_floats(&gl, &mut renderer, &frame, size, background, held)
            });
            let label = format!("{game:?} {model} shaders {shaders}");
            // Covered: some of the background hidden, white showing less than
            // black plus the whole background.
            let covered = black
                .as_chunks::<4>().0.iter()
                .zip(white.as_chunks::<4>().0.iter())
                .filter(|(b, w)| (0..3).any(|c| w[c] - b[c] < 0.99))
                .count();
            let (worst, at) = worst_nonlinearity(&black, &grey, &white);
            let (x, y) = (at % size[0] as usize, at / size[0] as usize);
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
            // Half floats: about three decimal places near 1.
            if worst >= 0.004 {
                failures.push(format!("{label}: {worst} off linear at {x},{y}"));
            }
            ran += 1;
        }
    }
    eprintln!("ran {ran}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}


/// Halo 3's Master Chief, whose bloom spreads past his outline: the snapshot
/// of him, with `bloom` on or off, and his renders on black and white.
fn halo_3_chief(bloom: bool) -> Option<(crate::app::model_preview::snapshot::SnapshotImage, Vec<f32>, Vec<f32>)> {
    let source = kit_source(GameId::Halo3)?;
    let size = SHOT_SIZE.map(|edge| edge as i32);
    let mut options = ShotOptions::new(GameId::Halo3);
    options.bloom = bloom;
    options.time = 1.5;
    let ShotFrame { frame, .. } = shot_frame(&source, &shot("objects\\characters\\masterchief\\masterchief", "biped", true), &options);
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let request = crate::app::model_preview::snapshot::SnapshotRequest::new(
        frame.clone(),
        size,
        Vec::new(),
        size.map(|edge| edge as f32),
        1.0,
    );
    let image = unsafe { crate::app::model_preview::renderer::draw_snapshot(&gl, &|_| None, &mut renderer, &request) }.expect("a snapshot");
    let [black, white] = [(0.0, false), (1.0, true)].map(|(background, held)| unsafe {
        crate::app::model_preview::renderer::draw_floats(&gl, &mut renderer, &frame, size, background, held)
    });
    Some((image, black, white))
}

/// A pixel that shows the whole background: nothing covers it.
fn all_background(black: &[f32], white: &[f32]) -> bool {
    (0..3).all(|c| white[c] - black[c] > 0.999)
}

/// The snapshot's image is the matte of its two renders, as
/// [`matte_pixel`](crate::app::model_preview::snapshot::matte_pixel) makes
/// it; where nothing covers the background and no light is added, it is
/// clear, with no colour; and the bloom past the model's outline is kept,
/// as cover, where with bloom off there is none.
#[test]
fn the_snapshot_has_no_background_and_keeps_the_glow() {
    let Some((image, black, white)) = halo_3_chief(true) else { return };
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
    let mut worst = 0u8;
    let (mut clear, mut glowing) = (0, 0);
    for y in 0..height {
        for x in 0..width {
            // The renders are bottom row first; the image top row first.
            let render = ((height - 1 - y) * width + x) * 4;
            let (b, w) = (&black[render..render + 4], &white[render..render + 4]);
            let at = (y * width + x) * 4;
            let pixel = &image.rgba[at..at + 4];
            let expected = crate::app::model_preview::snapshot::matte_pixel([b[0], b[1], b[2]], [w[0], w[1], w[2]]);
            for (channel, value) in pixel.iter().zip(expected) {
                worst = worst.max(channel.abs_diff((value * 255.0).round() as u8));
            }
            if all_background(b, w) {
                if b[..3].iter().all(|channel| *channel <= 0.5 / 255.0) {
                    assert_eq!(pixel, [0, 0, 0, 0], "background at {x},{y} must be clear");
                    clear += 1;
                } else if pixel[3] > 0 {
                    glowing += 1;
                }
            }
        }
    }
    eprintln!("worst {worst}; {clear} clear, {glowing} glowing past the outline");
    // A half float's rounding, and the shader's against the CPU's.
    assert!(worst <= 2, "the image is off the matte by {worst}");
    assert!(clear > 100_000, "most of the frame is clear: {clear}");
    assert!(glowing > 10_000, "the bloom past his outline is kept: {glowing}");

    let Some((image, black, white)) = halo_3_chief(false) else { return };
    let glowing = (0..width * height)
        .filter(|&at| {
            let (x, y) = (at % width, at / width);
            let render = ((height - 1 - y) * width + x) * 4;
            all_background(&black[render..render + 4], &white[render..render + 4]) && image.rgba[at * 4 + 3] > 0
        })
        .count();
    assert_eq!(glowing, 0, "with bloom off, nothing glows past his outline");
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
/// runs draws: every clock keeps the load it runs for
/// ([`SimClock`](crate::app::model_preview::common::clock::SimClock)), and Halo 4's
/// effect materials an id no other load reuses, so runs on loads of their
/// own would differ by those alone.
fn first_frame(source: &TagSource, game: GameId, model: &str, kind: &str) -> ShotFrame {
    let mut options = ShotOptions::new(game);
    options.time = 1.5;
    options.bloom = true;
    shot_frame(source, &shot(model, kind, true), &options)
}

/// The simulations and the frame after `first` then `next`, with `between`
/// drawn in between, in a renderer of their own. Both frames are built from
/// `first`'s load, so they share its geometry id, and so the renderer's slot
/// and simulations the in-between draw touches are the ones compared.
fn after(first: &ShotFrame, next: f32, between: Between) -> (String, Vec<f32>) {
    let size = SHOT_SIZE.map(|edge| edge as i32);
    let second = crate::app::model_preview::frame::build_frame(&first.data, &first.state, first.rect, next, first.frame.background, &[]);
    assert_eq!(second.geometry_id, first.frame.geometry_id);
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    unsafe { crate::app::model_preview::renderer::draw_floats(&gl, &mut renderer, &first.frame, size, 0.2, false) };
    match between {
        Between::Nothing => {}
        Between::Snapshot => {
            let request = crate::app::model_preview::snapshot::SnapshotRequest::new(
                first.frame.clone(),
                size,
                Vec::new(),
                size.map(|edge| edge as f32),
                1.0,
            );
            unsafe { crate::app::model_preview::renderer::draw_snapshot(&gl, &|_| None, &mut renderer, &request) }.expect("a snapshot");
        }
        Between::LaterFrame => {
            let mut later = first.frame.clone();
            later.time = next + 0.1;
            unsafe { crate::app::model_preview::renderer::draw_floats(&gl, &mut renderer, &later, size, 0.2, false) };
        }
    }
    let pixels = unsafe { crate::app::model_preview::renderer::draw_floats(&gl, &mut renderer, &second, size, 0.2, false) };
    let mut simulations = String::new();
    renderer.for_each_simulation(first.data.geometry_id, |name, state| {
        crate::app::model_preview::gates::field_lines(&mut simulations, name, &state);
    });
    (simulations, pixels)
}

/// A snapshot draws the frame on screen again without moving anything on:
/// the frame after it, and every simulation, are as they would have been
/// without it. The comparison isn't blind: drawing the frame again at a
/// later time in the snapshot's place changes the next frame or the
/// simulations, on the models whose effects and shaders move.
#[test]
fn a_snapshot_leaves_the_simulations_where_the_frame_on_screen_left_them() {
    let mut ran = 0;
    let mut moving = 0;
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        let first = first_frame(&source, *game, model, kind);
        let plain = after(&first, 1.6, Between::Nothing);
        let snapped = after(&first, 1.6, Between::Snapshot);
        let label = format!("{game:?} {model}");
        assert_eq!(snapped.0, plain.0, "{label}: the simulations moved");
        assert!(snapped.1 == plain.1, "{label}: the next frame changed");
        let moved = after(&first, 1.6, Between::LaterFrame);
        if moved.0 != plain.0 || moved.1 != plain.1 {
            moving += 1;
        }
        ran += 1;
    }
    eprintln!("ran {ran}; {moving} change when a later frame is drawn in the snapshot's place");
    if ran > 0 {
        assert!(moving > 0, "the comparison sees a draw that moved the slot on");
    }
}

/// The snapshot's render on black is the viewport's own frame drawn on black:
/// the same passes, only in half floats.
#[test]
fn the_snapshots_render_is_the_viewports_frame() {
    let size = SHOT_SIZE.map(|edge| edge as i32);
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        for shaders in [false, true] {
            let mut options = ShotOptions::new(*game);
            options.time = 1.5;
            let ShotFrame { mut frame, .. } = shot_frame(&source, &shot(model, kind, shaders), &options);
            frame.background = [0.0; 3];
            frame.show_grid = false;
            let gl = Arc::new(headless_gl());
            let mut renderer = ModelGlRenderer::new(&gl).unwrap();
            let viewport = unsafe { crate::app::model_preview::harness::shot::paint_frame(&gl, &mut renderer, &frame, size) };
            let gl = Arc::new(headless_gl());
            let mut renderer = ModelGlRenderer::new(&gl).unwrap();
            let floats = unsafe { crate::app::model_preview::renderer::draw_floats(&gl, &mut renderer, &frame, size, 0.0, false) };
            // `zip` stops at the shorter side, so an empty or short draw would compare nothing and pass.
            assert!(!viewport.is_empty(), "{game:?} {model} shaders {shaders}: the viewport drew nothing");
            assert_eq!(floats.len(), viewport.len(), "{game:?} {model} shaders {shaders}: the two draws differ in size");
            let worst = viewport
                .iter()
                .zip(&floats)
                .enumerate()
                .filter(|(at, _)| at % 4 != 3)
                .map(|(_, (byte, float))| byte.abs_diff((float.clamp(0.0, 1.0) * 255.0).round() as u8))
                .max()
                .unwrap_or(0);
            assert!(worst <= 2, "{game:?} {model} shaders {shaders}: off the viewport's frame by {worst}");
        }
    }
}

/// The viewport's egui helpers (markers, the armature, the bounding sphere)
/// are in the snapshot as they are on screen, over the frame: a shape painted
/// over an empty corner of the viewport is there in its own colour, whole.
#[test]
fn the_snapshot_has_the_helpers_shown_over_the_frame() {
    let Some(source) = kit_source(GameId::Halo3) else { return };
    let size = SHOT_SIZE.map(|edge| edge as i32);
    let mut options = ShotOptions::new(GameId::Halo3);
    options.time = 1.5;
    let ShotFrame { frame, .. } = shot_frame(&source, &shot("objects\\characters\\masterchief\\masterchief", "biped", true), &options);
    let ctx = eframe::egui::Context::default();
    let _ = crate::app::run_ui_test(&ctx, Default::default(), |_| {});
    let corner = eframe::egui::Rect::from_min_size(eframe::egui::pos2(10.0, 10.0), eframe::egui::vec2(40.0, 30.0));
    let shape = eframe::egui::Shape::rect_filled(corner, 0.0, eframe::egui::Color32::from_rgb(255, 128, 0));
    let helpers = ctx.tessellate(
        vec![eframe::egui::epaint::ClippedShape::new(eframe::egui::Rect::EVERYTHING, shape)],
        1.0,
    );
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    // egui's texture, white, as its font atlas is where shapes sample.
    let white = unsafe {
        use eframe::glow::HasContext as _;
        let texture = gl.create_texture().unwrap();
        gl.bind_texture(eframe::glow::TEXTURE_2D, Some(texture));
        gl.tex_parameter_i32(eframe::glow::TEXTURE_2D, eframe::glow::TEXTURE_MIN_FILTER, eframe::glow::NEAREST as i32);
        gl.tex_parameter_i32(eframe::glow::TEXTURE_2D, eframe::glow::TEXTURE_MAG_FILTER, eframe::glow::NEAREST as i32);
        gl.tex_image_2d(
            eframe::glow::TEXTURE_2D,
            0,
            eframe::glow::RGBA8 as i32,
            1,
            1,
            0,
            eframe::glow::RGBA,
            eframe::glow::UNSIGNED_BYTE,
            eframe::glow::PixelUnpackData::Slice(Some(&[255, 255, 255, 255])),
        );
        texture
    };
    let request = crate::app::model_preview::snapshot::SnapshotRequest::new(frame, size, helpers, size.map(|edge| edge as f32), 1.0);
    let image = unsafe { crate::app::model_preview::renderer::draw_snapshot(&gl, &|_| Some(white), &mut renderer, &request) }.expect("a snapshot");
    let at = |x: usize, y: usize| image.rgba[(y * image.width + x) * 4..(y * image.width + x) * 4 + 4].to_vec();
    assert_eq!(at(30, 25), [255, 128, 0, 255], "the helper, whole");
    assert_eq!(at(70, 25), [0, 0, 0, 0], "beside it, clear");
}

/// A tiled snapshot puts the helpers on the pixels an untiled one does:
/// drawn over the tiles once they are zoomed, never zoomed with them, so a
/// field-of-view `view_scale` moves the model alone in both.
#[test]
fn a_tiled_snapshot_puts_the_helpers_where_an_untiled_one_does() {
    let Some(source) = kit_source(GameId::Halo3) else { return };
    let size = SHOT_SIZE.map(|edge| edge as i32 * 2);
    let mut options = ShotOptions::new(GameId::Halo3);
    options.time = 1.5;
    let ShotFrame { frame, .. } = shot_frame(&source, &shot("objects\\characters\\masterchief\\masterchief", "biped", true), &options);
    let ctx = eframe::egui::Context::default();
    let _ = crate::app::run_ui_test(&ctx, Default::default(), |_| {});
    let corner = eframe::egui::Rect::from_min_size(eframe::egui::pos2(10.0, 10.0), eframe::egui::vec2(40.0, 30.0));
    let shape = eframe::egui::Shape::rect_filled(corner, 0.0, eframe::egui::Color32::from_rgb(255, 128, 0));
    let helpers = ctx.tessellate(vec![eframe::egui::epaint::ClippedShape::new(eframe::egui::Rect::EVERYTHING, shape)], 2.0);
    let request = crate::app::model_preview::snapshot::SnapshotRequest::new(
        frame,
        size,
        helpers,
        [SHOT_SIZE[0] as f32, SHOT_SIZE[1] as f32],
        2.0,
    );
    let draw = |limit: i32| {
        let gl = Arc::new(headless_gl());
        let mut renderer = ModelGlRenderer::new(&gl).unwrap();
        let white = white_texture(&gl);
        unsafe { crate::app::model_preview::renderer::draw_snapshot_in_tiles(&gl, &|_| Some(white), &mut renderer, &request, limit) }
            .expect("a snapshot")
            .finished()
    };
    let (whole, tiled) = (draw(16384), draw(256));
    let at = |image: &crate::app::model_preview::snapshot::SnapshotImage, x: usize, y: usize| {
        image.rgba[(y * image.width + x) * 4..(y * image.width + x) * 4 + 4].to_vec()
    };
    // The square spans (20, 20) to (100, 80) in pixels at 2×.
    for (x, y) in [(21, 21), (60, 50), (99, 79)] {
        assert_eq!(at(&whole, x, y), [255, 128, 0, 255], "untiled helper at ({x}, {y})");
        assert_eq!(at(&tiled, x, y), [255, 128, 0, 255], "tiled helper at ({x}, {y})");
    }
    let (beside_tiled, beside_whole) = (at(&tiled, 101, 50), at(&whole, 101, 50));
    let off = beside_tiled.iter().zip(&beside_whole).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(off <= Some(8), "beside it, as untiled: {beside_tiled:?} against {beside_whole:?}");
}

/// egui's texture, white, as its font atlas is where shapes sample.
fn white_texture(gl: &eframe::glow::Context) -> eframe::glow::NativeTexture {
    use eframe::glow::HasContext as _;
    unsafe {
        let texture = gl.create_texture().unwrap();
        gl.bind_texture(eframe::glow::TEXTURE_2D, Some(texture));
        gl.tex_parameter_i32(eframe::glow::TEXTURE_2D, eframe::glow::TEXTURE_MIN_FILTER, eframe::glow::NEAREST as i32);
        gl.tex_parameter_i32(eframe::glow::TEXTURE_2D, eframe::glow::TEXTURE_MAG_FILTER, eframe::glow::NEAREST as i32);
        gl.tex_image_2d(
            eframe::glow::TEXTURE_2D,
            0,
            eframe::glow::RGBA8 as i32,
            1,
            1,
            0,
            eframe::glow::RGBA,
            eframe::glow::UNSIGNED_BYTE,
            eframe::glow::PixelUnpackData::Slice(Some(&[255, 255, 255, 255])),
        );
        texture
    }
}

/// A snapshot of `frame` at `size`.
fn snapshot_of(
    frame: &crate::app::model_preview::frame::ModelGpuFrame,
    size: [i32; 2],
) -> crate::app::model_preview::snapshot::SnapshotImage {
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let request = crate::app::model_preview::snapshot::SnapshotRequest::new(
        frame.clone(),
        size,
        Vec::new(),
        [SHOT_SIZE[0] as f32, SHOT_SIZE[1] as f32],
        size[0] as f32 / SHOT_SIZE[0] as f32,
    );
    unsafe { crate::app::model_preview::renderer::draw_snapshot(&gl, &|_| None, &mut renderer, &request) }.expect("a snapshot")
}

/// `image` halved each way, each pixel the mean of the four it covers, in
/// premultiplied colour (as compositing sees it), back to straight.
fn halved(image: &crate::app::model_preview::snapshot::SnapshotImage) -> Vec<[f32; 4]> {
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
    let size = SHOT_SIZE.map(|edge| edge as i32);
    let mut failures = Vec::new();
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        for shaders in [false, true] {
            let mut options = ShotOptions::new(*game);
            options.time = 1.5;
            options.bloom = true;
            let ShotFrame { frame, .. } = shot_frame(&source, &shot(model, kind, shaders), &options);
            let one = snapshot_of(&frame, size);
            let two_whole = snapshot_of(&frame, size.map(|edge| edge * 2));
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
            let what = format!("{game:?} {model} shaders {shaders}");
            assert_eq!((one.width, one.height), (size[0] as usize, size[1] as usize), "{what}: 1x size");
            assert_eq!((two_whole.width, two_whole.height), (2 * one.width, 2 * one.height), "{what}: 2x size");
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
            let label = format!("{game:?} {model} shaders {shaders}");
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
    let size = SHOT_SIZE.map(|edge| edge as i32 * 2);
    let mut failures = Vec::new();
    for (game, model, kind) in MODELS {
        let Some(source) = kit_source(*game) else { continue };
        for shaders in [false, true] {
            let mut options = ShotOptions::new(*game);
            options.time = 1.5;
            options.bloom = true;
            let ShotFrame { frame, .. } = shot_frame(&source, &shot(model, kind, shaders), &options);
            let request = crate::app::model_preview::snapshot::SnapshotRequest::new(
                frame,
                size,
                Vec::new(),
                [SHOT_SIZE[0] as f32, SHOT_SIZE[1] as f32],
                2.0,
            );
            let draw = |limit: i32| {
                let gl = Arc::new(headless_gl());
                let mut renderer = ModelGlRenderer::new(&gl).unwrap();
                unsafe { crate::app::model_preview::renderer::draw_snapshot_in_tiles(&gl, &|_| None, &mut renderer, &request, limit) }
                    .expect("a snapshot")
                    .finished()
            };
            let (whole, tiled) = (draw(16384), draw(1024));
            let label = format!("{game:?} {model} shaders {shaders}");
            // `zip` truncates, and an empty pair makes the mean NaN, which
            // passes every bound below.
            let wanted = (size[0] as usize, size[1] as usize);
            assert_eq!((whole.width, whole.height), wanted, "{label}: whole size");
            assert_eq!((tiled.width, tiled.height), wanted, "{label}: tiled size");
            assert_eq!(tiled.rgba.len(), whole.rgba.len(), "{label}: tiled bytes");
            let differences: Vec<u8> = whole.rgba.iter().zip(&tiled.rgba).map(|(a, b)| a.abs_diff(*b)).collect();
            let mean = differences.iter().map(|&d| d as f64).sum::<f64>() / differences.len() as f64;
            let worst = differences.iter().copied().max().unwrap_or(0);
            // Where the differences are: on the tiles' seams, or anywhere.
            let tiles = crate::app::model_preview::renderer::snapshot_tiles(size, 1024, 64).unwrap();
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
