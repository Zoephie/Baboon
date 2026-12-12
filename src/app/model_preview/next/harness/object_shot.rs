//! A kit object drawn windowless through the object view's own draws
//! (`host::object_draws::build_object_draws`, `object_view::draw_with_frame`):
//! the wgpu counterpart of the GL harness's `paint_frame` and `draw_snapshot`,
//! for the tests that drew a `ModelGpuFrame` on the GL renderer (the
//! snapshot, the Material Editor's highlight, the View menu's toggles, the
//! `H2_SHOT` tool).
//!
//! An [`ObjectRig`] holds one frame's draws and their caches, so frames after
//! the first carry the draws' simulations on as the view does. Each draw
//! waits for its pipelines (built on workers) and draws again until a frame
//! drew with none pending, as `shot::shoot` does.

use std::sync::Arc;

use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
use crate::app::model_preview::next::host::object_draws::build_object_draws;
use crate::app::model_preview::next::host::object_view::{ObjectDraw, draw_with_frame};
use crate::app::model_preview::next::host::snapshot::{SnapshotDraw, SnapshotDrawn, draw_snapshot};
use crate::app::model_preview::next::stages::FrameStats;
use crate::app::model_preview::snapshot::{SnapshotImage, SnapshotRequest};
use crate::core::source::TagSource;

use super::shot::{Shot, shoot_into};

/// Times a frame is drawn again while its pipelines are still being built.
const PIPELINE_ROUNDS: usize = 8;

/// One object's draws, built as the view builds them, and their caches.
pub(in crate::app::model_preview) struct ObjectRig {
    pub(in crate::app::model_preview) draws: Vec<Arc<dyn ObjectDraw>>,
    pub(in crate::app::model_preview) notes: Vec<String>,
    pub(in crate::app::model_preview) caches: ResourceCaches,
}

impl ObjectRig {
    /// `frame`'s draws from the kit `source` (as the panel gives it), their
    /// shaders registered.
    pub(in crate::app::model_preview) fn build(gpu: &Gpu, source: Option<&TagSource>, frame: &ModelGpuFrame) -> Result<Self, String> {
        let (draws, notes) = build_object_draws(source, frame, &[])?;
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        for draw in &draws {
            draw.register(&mut caches.shaders);
        }
        Ok(Self { draws, notes, caches })
    }

    /// `frame` drawn into `targets`, again until a frame drew with no
    /// pipeline pending; the last frame's stats.
    pub(in crate::app::model_preview) fn draw_into(&mut self, gpu: &Gpu, frame: &ModelGpuFrame, targets: &SceneTargets) -> FrameStats {
        self.settled(gpu, |rig, encoder| draw_with_frame(gpu, &rig.draws, frame, &mut rig.caches, encoder, targets))
    }

    /// `frame` drawn at `size` pixels and read back: the LDR target as
    /// stored, bottom row first (the view's blit turns it upright).
    pub(in crate::app::model_preview) fn shoot(&mut self, gpu: &Gpu, frame: &ModelGpuFrame, size: [u32; 2]) -> Shot {
        let targets = SceneTargets::new(gpu, size);
        let mut shot = None;
        for _ in 0..PIPELINE_ROUNDS {
            let drawn = shoot_into(gpu, &targets, |encoder| draw_with_frame(gpu, &self.draws, frame, &mut self.caches, encoder, &targets));
            let settled = drawn.stats.draws_waiting == 0 && self.caches.pipelines.pending() == 0;
            shot = Some(drawn);
            if settled {
                break;
            }
            self.caches.pipelines.wait_idle();
        }
        shot.expect("at least one round")
    }

    /// `request` drawn as the viewport's snapshot hook draws it
    /// (`viewport::paint_on_wgpu`), in tiles no larger than `limit`, after
    /// a frame of it has settled the pipelines.
    pub(in crate::app::model_preview) fn snapshot(&mut self, gpu: &Gpu, request: &SnapshotRequest, font: Option<&eframe::egui::ColorImage>, limit: i32) -> Result<SnapshotImage, String> {
        let size = request.size.map(|edge| edge.max(1) as u32);
        let warm = SceneTargets::new(gpu, size);
        self.draw_into(gpu, &request.frame, &warm);
        let (draws, caches) = (&self.draws, &mut self.caches);
        // Each of the snapshot's draws (the bloom's at the viewport's size,
        // each tile's) drawn again until none waited on a pipeline: a size
        // the view has not drawn at builds its size's shaders first.
        let mut draw = |gpu: &Gpu, draw: &SnapshotDraw<'_>, encoder: &mut wgpu::CommandEncoder| {
            let mut stats = draw_with_frame(gpu, draws, draw.frame, caches, encoder, draw.targets);
            for _ in 0..PIPELINE_ROUNDS {
                if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                    break;
                }
                caches.pipelines.wait_idle();
                stats = draw_with_frame(gpu, draws, draw.frame, caches, encoder, draw.targets);
            }
            Ok(SnapshotDrawn { stats, view_scale_left: 1.0 })
        };
        let mut notes = Vec::new();
        let image = draw_snapshot(gpu, request, font, &mut draw, limit, &mut notes);
        for note in notes {
            eprintln!("NOTE snapshot: {note}");
        }
        image
    }

    fn settled(&mut self, gpu: &Gpu, mut record: impl FnMut(&mut Self, &mut wgpu::CommandEncoder) -> FrameStats) -> FrameStats {
        let mut last = FrameStats::default();
        for _ in 0..PIPELINE_ROUNDS {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("object rig") });
            last = record(self, &mut encoder);
            gpu.queue.submit([encoder.finish()]);
            gpu.wait_idle();
            if last.draws_waiting == 0 && self.caches.pipelines.pending() == 0 {
                break;
            }
            self.caches.pipelines.wait_idle();
        }
        last
    }
}

/// `frame` built and drawn once at `size` from the kit `source`: the shot
/// and the draws' notes.
pub(in crate::app::model_preview) fn shoot_object(gpu: &Gpu, source: Option<&TagSource>, frame: &ModelGpuFrame, size: [u32; 2]) -> Result<(Shot, Vec<String>), String> {
    let mut rig = ObjectRig::build(gpu, source, frame)?;
    let shot = rig.shoot(gpu, frame, size);
    Ok((shot, rig.notes))
}

/// Each of `shots` loaded from the kit `source` as the panel loads it
/// (`harness::shot::shot_frame`) and drawn at `SHOT_SIZE` through the object
/// view's draws: the wgpu counterpart of the GL harness's `shoot`. Each
/// picture is the view's LDR target as stored, bottom row first (the
/// renderer's vertex stages flip clip y, as GL stored its pictures).
pub(in crate::app::model_preview) fn shoot_shots(
    gpu: &Gpu,
    source: &TagSource,
    shots: &[(crate::app::model_preview::harness::shot::Shot, crate::app::model_preview::harness::shot::ShotOptions)],
) -> Vec<Vec<u8>> {
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, shot_frame};
    shots
        .iter()
        .map(|(shot, options)| {
            let loaded = shot_frame(source, shot, options);
            let (drawn, notes) = shoot_object(gpu, Some(source), &loaded.frame, SHOT_SIZE).unwrap_or_else(|why| panic!("{}: the draws did not build: {why}", shot.model));
            for note in notes {
                eprintln!("NOTE {}: {note}", shot.model);
            }
            drawn.ldr
        })
        .collect()
}

/// `pixels` (as the renderer stores them, bottom row first, `size` pixels)
/// saved upright as a PNG at `path`.
pub(in crate::app::model_preview) fn save_png(path: &std::path::Path, pixels: &[u8], size: [u32; 2]) {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).unwrap_or_else(|error| panic!("{}: {error}", folder.display()));
    }
    image::RgbaImage::from_raw(size[0], size[1], rows_flipped(pixels, size[0]))
        .expect("a whole picture")
        .save(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `frame` played or fired up to its time as `options` say, a sixtieth at a
/// time on `rig` (the GL harness's `paint_shot`, on the object view's
/// draws): `H2_SHOT_PLAY=<text>@<seconds>` plays each Halo CE event effect
/// whose name holds the text that long before the shot,
/// `H2_SHOT_FIRE=<trigger>@<seconds>` fires the held weapon's trigger.
/// Neither set, nothing is stepped. VISR's ping (`H2_SHOT_VISION`) counts
/// from a frame drawn at 0 s first.
pub(in crate::app::model_preview) fn step_to_shot(
    gpu: &Gpu,
    rig: &mut ObjectRig,
    options: &crate::app::model_preview::harness::shot::ShotOptions,
    loaded: &mut crate::app::model_preview::harness::shot::ShotFrame,
) {
    use crate::app::model_preview::ce::frame::object_states;
    let targets = SceneTargets::new(gpu, [64, 64]);
    let crate::app::model_preview::harness::shot::ShotFrame { data, state, frame, .. } = loaded;
    if options.vision {
        let mut first = frame.clone();
        first.time = 0.0;
        rig.draw_into(gpu, &first, &targets);
    }
    let play = options.play.as_ref().map(|play| (play, false));
    let Some((play, fire)) = play.or_else(|| options.fire.as_ref().map(|fire| (fire, true))) else {
        return;
    };
    let (text, before) = play.split_once('@').expect("a play or fire is <what>@<seconds>");
    let end = frame.time;
    frame.time = end - before.parse::<f32>().expect("a play's or fire's seconds");
    rig.draw_into(gpu, frame, &targets);
    if fire {
        let weapon = data.preview.ce.firing.last().expect("a weapon to fire");
        let fired = state.ce.shots.entry((data.geometry_id, weapon.object)).or_default();
        let effect = fired.fire(weapon, text.parse().expect("a trigger index"), state.ce.event_scales[0], frame.time);
        // With the effects dropped (`H2_SHOT_DROP=ce.effects`) the shot
        // still raises the weapon's inputs, and plays nothing.
        if let Some(effect) = effect.filter(|at| *at < data.preview.ce.effects.len()) {
            frame.ce.plays.counts[effect] += 1;
        }
    }
    for (index, effect) in data.preview.ce.effects.iter().enumerate() {
        if let Some(event) = effect.event.as_ref().filter(|event| !fire && event.name.contains(text)) {
            eprintln!("NOTE playing {}", event.name);
            frame.ce.plays.counts[index] += 1;
        }
    }
    let mut at = frame.time;
    while at < end {
        at = (at + 1.0 / 60.0).min(end);
        frame.time = at;
        frame.ce.objects = object_states(data, &state.ce.function_inputs, &state.ce.shots, at);
        frame.ce.points = frame.ce_point_lights();
        rig.draw_into(gpu, frame, &targets);
    }
}

/// `pixels` (`width` pixels a row) with their rows in the other order: a
/// stored picture, bottom row first, upright for an image file.
pub(in crate::app::model_preview) fn rows_flipped(pixels: &[u8], width: u32) -> Vec<u8> {
    pixels.chunks_exact(width as usize * 4).rev().flatten().copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame, shot_game};

    /// The `H2_SHOT` tool on wgpu: each
    /// `H2_SHOT="<model path>|<out file>|<shaders 0/1>|<lights 0/1>|<yaw>|<pitch>"`
    /// (several separated by `;`) loaded as the panel loads it, with every
    /// `H2_SHOT_*` variable [`ShotOptions::from_env`] reads (the GL tool's
    /// module doc, `harness/shot/gl_render.rs`, lists them), drawn through
    /// the object view's draws at `SHOT_SIZE`. An `<out file>` ending
    /// `.png` gets a PNG; any other gets the raw RGBA bytes, bottom row
    /// first, as the GL tool wrote them. The kit is the shot game's
    /// (`BLAM_TEST_H2EK`, or `BLAM_TEST_HCEEK` with `H2_SHOT_CE`, and so on).
    #[test]
    #[ignore = "manual: set H2_SHOT (see the doc)"]
    fn h2_shot() {
        let Ok(shots) = std::env::var("H2_SHOT") else {
            return;
        };
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(shot_game()) else {
            return;
        };
        let Some(gpu) = super::super::device::gpu_for("h2_shot") else {
            return;
        };
        eprintln!("adapter {}", gpu.adapter_key());
        let options = ShotOptions::from_env();
        for spec in shots.split(';') {
            let fields: Vec<&str> = spec.split('|').collect();
            let shot = Shot {
                model: fields[0].to_owned(),
                shaders: fields[2] == "1",
                lights: fields[3] == "1",
                yaw: fields[4].parse().unwrap(),
                pitch: fields[5].parse().unwrap(),
                kind: None,
            };
            let pixels = shoot_with_options(gpu, &source, &shot, &options);
            let out = std::path::Path::new(fields[1]);
            if out.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("png")) {
                save_png(out, &pixels, SHOT_SIZE);
            } else {
                // As stored, bottom row first: what the GL tool wrote.
                std::fs::write(out, &pixels).unwrap();
            }
        }
    }

    /// `shot` as `options` say, played or fired to its time: what the tool
    /// draws.
    fn shoot_with_options(gpu: &Gpu, source: &TagSource, shot: &Shot, options: &ShotOptions) -> Vec<u8> {
        let mut loaded = shot_frame(source, shot, options);
        let mut rig = ObjectRig::build(gpu, Some(source), &loaded.frame).unwrap_or_else(|why| panic!("{}: {why}", shot.model));
        for note in &rig.notes {
            eprintln!("NOTE {}: {note}", shot.model);
        }
        step_to_shot(gpu, &mut rig, options, &mut loaded);
        rig.shoot(gpu, &loaded.frame, SHOT_SIZE).ldr
    }

    /// A stored picture is turned upright for a PNG by reversing its rows,
    /// the bytes within a row kept. The control: a picture of one row is
    /// unchanged.
    #[test]
    fn rows_flip_for_an_upright_image() {
        let top_first = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        assert_eq!(rows_flipped(&top_first, 2), [9, 10, 11, 12, 13, 14, 15, 16, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(rows_flipped(&top_first, 4), top_first, "one row: the control");
    }

    /// With `BLAM_TEST_HCEEK`: the tool's `H2_SHOT_PLAY` steps a played
    /// event to the shot, drawn by the object view: the cyborg's held
    /// rifle's `fire bullet` played a frame before the shot draws its
    /// muzzle flash, where the same shot stepped the same way playing an
    /// event no effect names (the control) does not.
    #[test]
    fn the_shot_tool_plays_an_event_to_the_shot() {
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::HaloCe) else {
            eprintln!("the_shot_tool_plays_an_event_to_the_shot: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = super::super::device::gpu_for("the_shot_tool_plays_an_event_to_the_shot") else {
            return;
        };
        let shot = Shot { model: "characters\\cyborg\\cyborg".to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("biped".to_owned()) };
        let options = |play: &str| ShotOptions {
            weapon: Some("weapons\\assault rifle\\assault rifle".to_owned()),
            time: 2.0,
            play: Some(play.to_owned()),
            ..ShotOptions::new(GameId::HaloCe)
        };
        let unplayed = shoot_with_options(gpu, &source, &shot, &options("no such event@0.02"));
        let played = shoot_with_options(gpu, &source, &shot, &options("fire bullet@0.02"));
        let changed = unplayed.as_chunks::<4>().0.iter().zip(played.as_chunks::<4>().0.iter()).filter(|(a, b)| a[..3] != b[..3]).count();
        eprintln!("played: {changed} pixels changed");
        assert!(changed > 20, "the play shows: {changed} pixels changed");
    }
}
