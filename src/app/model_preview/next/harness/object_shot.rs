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
//!
//! # The `H2_SHOT` tool
//!
//! `H2_SHOT="<model path>|<out file>|<shaders 0/1>|<lights 0/1>|<yaw>|<pitch>"`,
//! several separated by `;`, run with `cargo test --release h2_shot --
//! --ignored`: each shot drawn through the object view's draws at
//! `SHOT_SIZE`. An `<out file>` ending `.png` gets an upright PNG; any other
//! gets the raw RGBA bytes, bottom row first, with no header or size, as the
//! GL tool wrote them. The kit is the shot game's (`BLAM_TEST_H2EK` for
//! Halo 2, `BLAM_TEST_HCEEK` with `H2_SHOT_CE`, and so on, as
//! `harness::kit::kit_root` reads them). `ShotOptions::from_env` reads the
//! rest (moved here from the GL tool's doc, `harness/shot/gl_render.rs`,
//! which goes with GL).
//!
//! With `H2_SHOT_CE` set, the kit is Halo CE's and the models gbxmodels, or
//! bipeds with `H2_SHOT_BIPED`, or vehicles with `H2_SHOT_OBJECT=vehicle`,
//! whose function inputs `H2_SHOT_INPUTS` can set, posed at `H2_SHOT_CLIP`
//! (at `H2_SHOT_FRAME`), holding `H2_SHOT_WEAPON` and `H2_SHOT_SECONDARY`,
//! with named Halo 2 function inputs from `H2_SHOT_FUNCTIONS=name=value,..`,
//! leaving out the features `H2_SHOT_DROP` names by their paths
//! (`h2.flares`, `particles`, `gen3.prt`, `reach.shield` …), and exports
//! forced by `H2_SHOT_FORCE`. `H2_SHOT_MARKERS=<text>` draws the markers
//! whose names hold the text (empty for all). `H2_SHOT_PLAY=<text>@<seconds>`
//! plays each Halo CE event effect whose name holds the text, that long
//! before the shot, and `H2_SHOT_FIRE=<trigger>@<seconds>` fires the held
//! weapon's trigger ([`step_to_shot`]); a shot takes one of the two.
//!
//! The rest, each a flag (set to anything) unless it shows a value:
//!
//! | Variable | Effect |
//! |---|---|
//! | `H2_SHOT_H3`, `_ODST`, `_REACH`, `_H4`, `_H2AMP` | The shot's game, as `H2_SHOT_CE` is (Halo 2 with none) |
//! | `H2_SHOT_FIXED_LIGHT` | A light fixed to the model rather than to the camera |
//! | `H2_SHOT_VARIANT=<name>` | The model variant shown |
//! | `H2_SHOT_FOCUS=<x>,<y>,<z>` | The point to orbit, in the model's space |
//! | `H2_SHOT_SCALE=<times>` | Times the fit |
//! | `H2_SHOT_HIDE=<suffix>,..` | Materials whose shaders end in these are left out |
//! | `H2_SHOT_TIME=<seconds>` | How far the scene has run |
//! | `H2_SHOT_MODE=<mode>` | `solid`, `wire`, `solid_wire` or `textured_wire` |
//! | `H2_SHOT_LIGHT` | The light theme's background |
//! | `H2_SHOT_GRID` | The ground grid drawn |
//! | `H2_SHOT_IMPOSTER` | The imposter drawn beside the model |
//! | `H2_SHOT_CAMO` | Active camouflage on |
//! | `H2_SHOT_BLOOM` | Bloom on |
//! | `H2_SHOT_SHADOW` | Self shadow on |
//! | `H2_SHOT_NO_PRT` | Precomputed radiance transfer off |
//! | `H2_SHOT_VISION` | VISR on, its ping counted from a frame drawn at 0 s first |
//! | `H2_SHOT_NO_GAME` | The preview keeps no game, as one from a source that names none |
//! | `H4_TEXTURES` | Reports each pass's samplers, and whether one is bound |

use std::sync::Arc;

use blam_render::render::render::ModelGpuFrame;
use blam_render::cache::Budget;
use blam_render::cache::ResourceCaches;
use blam_render::rasterizer::Gpu;
use blam_render::rasterizer::SceneTargets;
use blam_render::render::views::render_object_view_draws::build_object_draws;
use blam_render::render::views::render_object_view::ObjectDraw;
use blam_render::render::views::render_object_view::draw_with_frame;
use crate::app::model_preview::next::host::snapshot::{SnapshotDraw, SnapshotDrawn, draw_snapshot};
use blam_render::render::FrameStats;
use crate::app::model_preview::snapshot::{SnapshotImage, SnapshotRequest};
use crate::core::source::TagSource;

use blam_render::harness::shot::Shot;
use blam_render::harness::shot::shoot_into;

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
        let (draws, notes) = build_object_draws(&crate::app::model_preview::load::render_host::render_host(), source, frame, &[])?;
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
/// whose name holds the text that long before the shot (in any other game,
/// presses the Effects card's Play for each event function holding it:
/// [`play_event_functions`]),
/// `H2_SHOT_FIRE=<trigger>@<seconds>` fires the held weapon's trigger.
/// Neither set, nothing is stepped. VISR's ping (`H2_SHOT_VISION`) counts
/// from a frame drawn at 0 s first.
pub(in crate::app::model_preview) fn step_to_shot(
    gpu: &Gpu,
    rig: &mut ObjectRig,
    options: &crate::app::model_preview::harness::shot::ShotOptions,
    loaded: &mut crate::app::model_preview::harness::shot::ShotFrame,
) {
    use blam_sim::objects::objects_halo1::object_states;
    let targets = SceneTargets::new(gpu, [64, 64]);
    let crate::app::model_preview::harness::shot::ShotFrame { frame, .. } = loaded;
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
    if !fire && options.game != crate::core::game::GameId::HaloCe {
        play_event_functions(gpu, rig, options, loaded, text, end);
        return;
    }
    let crate::app::model_preview::harness::shot::ShotFrame { data, state, frame, .. } = loaded;
    if fire {
        let weapon = data.model.ce.firing.last().expect("a weapon to fire");
        let fired = state.ce.shots.entry((data.geometry_id, weapon.object)).or_default();
        let effect = fired.fire(weapon, text.parse().expect("a trigger index"), state.ce.event_scales[0], frame.time);
        // With the effects dropped (`H2_SHOT_DROP=ce.effects`) the shot
        // still raises the weapon's inputs, and plays nothing.
        if let Some(effect) = effect.filter(|at| *at < data.model.ce.effects.len()) {
            frame.ce.plays.counts[effect] += 1;
        }
    }
    for (index, effect) in data.model.ce.effects.iter().enumerate() {
        if let Some(event) = effect.event.as_ref().filter(|event| !fire && event.name.contains(text)) {
            eprintln!("NOTE playing {}", event.name);
            frame.ce.plays.counts[index] += 1;
        }
    }
    let mut at = frame.time;
    while at < end {
        at = (at + 1.0 / 60.0).min(end);
        frame.time = at;
        frame.ce.objects = object_states(&data.object, data.geometry_id, &state.ce.function_inputs, &state.ce.shots, at);
        frame.ce.points = frame.ce_point_lights();
        rig.draw_into(gpu, frame, &targets);
    }
}

/// The panel's Effects card pressed for each event function of `loaded`'s
/// object whose name holds `text` (`functions::draw_event_effects`: the
/// function off for a frame, then on), stepped a sixtieth at a time to
/// `end`, each frame built again from the panel's state as the viewport
/// builds it (`build_frame`), drawn on `rig`'s draws as the view keeps them.
/// Every game but Halo CE (whose plays are its own).
fn play_event_functions(
    gpu: &Gpu,
    rig: &mut ObjectRig,
    options: &crate::app::model_preview::harness::shot::ShotOptions,
    loaded: &mut crate::app::model_preview::harness::shot::ShotFrame,
    text: &str,
    end: f32,
) {
    let targets = SceneTargets::new(gpu, [64, 64]);
    let crate::app::model_preview::harness::shot::ShotFrame { data, state, frame, rect } = loaded;
    let inputs = crate::app::model_preview::frame::shader_input_names(data, 0);
    let events: Vec<String> = data
        .object_functions
        .as_ref()
        .map(|functions| crate::app::model_preview::functions::function_names(functions, &inputs).0.into_iter().map(str::to_owned).collect())
        .unwrap_or_default();
    let played: Vec<&String> = events.iter().filter(|name| name.contains(text)).collect();
    for name in &played {
        eprintln!("NOTE playing {name}");
        state.function_inputs.insert(data.geometry_id, name.as_str(), -1.0);
        // The panel's record of a shield effect's play (`functions::shield`).
        if let Some(play) = data.shield.as_ref().and_then(|rules| rules.play_of(name, frame.time)) {
            state.shield_plays.insert(data.geometry_id, play);
        }
    }
    if played.is_empty() {
        eprintln!("NOTE no event function holds {text:?}: {events:?}");
    }
    let names: Vec<&str> = played.iter().map(|name| name.as_str()).collect();
    let (visible, background) = (frame.visible_batches.clone(), frame.background);
    let mut at = frame.time;
    let mut first = true;
    while at < end {
        at = (at + 1.0 / 60.0).min(end);
        if !first {
            crate::app::model_preview::functions::settle_event_effects(&names, data.geometry_id, &mut state.function_inputs);
        }
        first = false;
        let mut next = crate::app::model_preview::frame::build_frame(data, state, *rect, at, background, &options.forced);
        next.visible_batches.clone_from(&visible);
        *frame = next;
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
        let Some(gpu) = blam_render::harness::device::gpu_for("h2_shot") else {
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
    /// rifle's `fire bullet` played 0.05 s before the shot draws its muzzle
    /// flash, where the same shot stepped the same way playing an event no
    /// effect names (the control) does not. A play's effect makes its parts
    /// at the next of Halo CE's 30 Hz ticks (`effects_update` in
    /// `game_tick`): 0.05 s, the play landing on the first stepped frame, a
    /// sixtieth in, leaves a whole tick after it; the GL shot's 0.02 s could
    /// end before any tick ran.
    #[test]
    fn the_shot_tool_plays_an_event_to_the_shot() {
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::HaloCe) else {
            eprintln!("the_shot_tool_plays_an_event_to_the_shot: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = blam_render::harness::device::gpu_for("the_shot_tool_plays_an_event_to_the_shot") else {
            return;
        };
        let shot = Shot { model: "characters\\cyborg\\cyborg".to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("biped".to_owned()) };
        let options = |play: &str| ShotOptions {
            weapon: Some("weapons\\assault rifle\\assault rifle".to_owned()),
            time: 2.0,
            play: Some(play.to_owned()),
            ..ShotOptions::new(GameId::HaloCe)
        };
        let unplayed = shoot_with_options(gpu, &source, &shot, &options("no such event@0.05"));
        let played = shoot_with_options(gpu, &source, &shot, &options("fire bullet@0.05"));
        let changed = unplayed.as_chunks::<4>().0.iter().zip(played.as_chunks::<4>().0.iter()).filter(|(a, b)| a[..3] != b[..3]).count();
        eprintln!("played: {changed} pixels changed");
        // `BABOON_APP_SHOTS` keeps the two pictures, to look at.
        if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
            let dir = std::path::Path::new(&dir).join("shot_tool_play");
            crate::app::model_preview::harness::shot::save_shot_png(&dir.join("unplayed.png"), &unplayed);
            crate::app::model_preview::harness::shot::save_shot_png(&dir.join("played.png"), &played);
        }
        assert!(changed > 20, "the play shows: {changed} pixels changed");
    }

    /// SHADOWGEN's before/after pictures (`BABOON_SHADOWGEN_SHOTS=<dir>`, a
    /// list of `<game>:<model>@<yaw>` in `BABOON_SHADOWGEN_MODELS`, Halo 3 /
    /// ODST): each object with its self shadow, cast through the materials'
    /// own alpha-tested `shadow_generate` (after) and through the depth-only
    /// caster (before, `SELF_SHADOW_OWN_OFF`). Prints the pixels that differ.
    /// Run alone: the switch is process-wide.
    #[test]
    fn shadowgen_object_view_shots() {
        use blam_render::render_methods::render_method_submit::SELF_SHADOW_OWN_OFF;
        use crate::core::game::GameId;
        use std::sync::atomic::Ordering;
        let (Some(dir), Ok(models)) = (std::env::var_os("BABOON_SHADOWGEN_SHOTS"), std::env::var("BABOON_SHADOWGEN_MODELS")) else {
            eprintln!("skip: BABOON_SHADOWGEN_SHOTS / BABOON_SHADOWGEN_MODELS not set");
            return;
        };
        let Some(gpu) = blam_render::harness::device::gpu_for("shadowgen_object_view_shots") else { return };
        for spec in models.split(',') {
            let (game, rest) = spec.split_once(':').expect("<game>:<model>@<yaw>");
            let (model, yaw) = rest.split_once('@').unwrap_or((rest, "0.6"));
            let game = GameId::ALL.iter().copied().find(|g| format!("{g:?}") == game).expect("a game id");
            let Some(source) = crate::app::model_preview::harness::kit::kit_source(game) else { continue };
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: yaw.parse().expect("a yaw"), pitch: 0.35, kind: None };
            let options = ShotOptions { shadow: true, ..ShotOptions::new(game) };
            SELF_SHADOW_OWN_OFF.store(true, Ordering::Relaxed);
            let before = shoot_with_options(gpu, &source, &shot, &options);
            SELF_SHADOW_OWN_OFF.store(false, Ordering::Relaxed);
            let after = shoot_with_options(gpu, &source, &shot, &options);
            let name = model.rsplit('\\').next().unwrap_or(model);
            let out = std::path::Path::new(&dir).join(format!("{game:?}_{name}"));
            crate::app::model_preview::harness::shot::save_shot_png(&out.join("before.png"), &before);
            crate::app::model_preview::harness::shot::save_shot_png(&out.join("after.png"), &after);
            println!("shadowgen {game:?} {model}: {} pixels differ", changed(&before, &after));
        }
    }

    /// Pixels (RGB) that differ between two shots.
    fn changed(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(a, b)| a[..3] != b[..3]).count()
    }

    /// Every feature but the particles left out, so what a play changes is
    /// what its particles draw (no light, flare or screen effect).
    fn particles_only() -> Vec<String> {
        use blam_sim::models::model_features::paths;
        paths::ALL.iter().filter(|path| **path != paths::PARTICLES).map(|path| (*path).to_owned()).collect()
    }

    /// OBJ-FX (the user's "effects in general broke"): the Effects card's
    /// Play reaches the particles on the wgpu object view in every game that
    /// plays through event functions. Each object's shield effects played
    /// 0.15 s before the shot (`play_event_functions`: the function off a
    /// frame, then on) draw particles where the same shot stepped the same
    /// way pressing nothing (the control) draws none; everything but the
    /// particles is left out. Before the fix the Halo 2, Halo 3/ODST and
    /// Reach sets kept the function values they were built with (the object
    /// at rest) and never saw the press; Halo 4's own-material systems got
    /// no slot for a system not running when the scene was built.
    #[test]
    fn an_effects_card_play_draws_its_particles_in_each_game() {
        use crate::core::game::GameId;
        let cases = [
            (GameId::Halo3, "objects\\characters\\masterchief\\masterchief", None, "shield_collapse"),
            (GameId::Halo4, "objects\\characters\\storm_masterchief\\storm_masterchief", Some("chief"), "shield_collapse"),
            (GameId::HaloReach, "objects\\characters\\spartans\\spartans", None, "shield"),
            (GameId::Halo2, "objects\\characters\\masterchief\\masterchief", None, "shield"),
        ];
        let Some(gpu) = blam_render::harness::device::gpu_for("an_effects_card_play_draws_its_particles_in_each_game") else {
            return;
        };
        let mut tried = 0;
        for (game, model, variant, text) in cases {
            let Some(source) = crate::app::model_preview::harness::kit::kit_source(game) else {
                eprintln!("{game:?}: kit skipped");
                continue;
            };
            tried += 1;
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.2, kind: Some("biped".to_owned()) };
            let options = |play: &str| ShotOptions {
                time: 2.0,
                biped: true,
                variant: variant.map(str::to_owned),
                dropped: particles_only(),
                play: Some(play.to_owned()),
                ..ShotOptions::new(game)
            };
            let unplayed = shoot_with_options(gpu, &source, &shot, &options("no such event@0.15"));
            let played = shoot_with_options(gpu, &source, &shot, &options(&format!("{text}@0.15")));
            let differ = changed(&unplayed, &played);
            eprintln!("{game:?} {model}: playing {text} changed {differ} pixels");
            if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
                let dir = std::path::Path::new(&dir).join("effects_card_play").join(format!("{game:?}"));
                crate::app::model_preview::harness::shot::save_shot_png(&dir.join("unplayed.png"), &unplayed);
                crate::app::model_preview::harness::shot::save_shot_png(&dir.join("played.png"), &played);
            }
            assert!(differ > 50, "{game:?} {model}: the play shows its particles: {differ} pixels changed");
        }
        eprintln!("{tried} games tried");
    }

    /// OBJ-FX ("chief is playing a whole bunch of effects"): Halo 4's
    /// Spartan armor effect (`armor_fx.effect`, the `alive`-scaled
    /// attachment: the legendary and eternal flames, the heart, pestilence
    /// and the storm, parallel events, each on an `armor_fx_0n` marker of the
    /// `armor_fx` region's permutation of that name) draws only while its
    /// permutation shows, as the GL preview's `draw_system` skipped a system
    /// `FeatureShown` hides. The `chief` variant names `armor_fx` → `empty`,
    /// which the render model lacks, so the region is off (`selection_of`):
    /// every armor system is hidden, the shot with only particles at rest
    /// matches the one with none. Controls: the systems on no permutation
    /// stay shown, and with `armor_fx` set to `armor_fx_00` that marker's
    /// systems show.
    #[test]
    fn halo4_armor_effects_draw_only_on_their_shown_permutation() {
        use blam_sim::objects::object_attachments::Attached;
        use blam_sim::models::model_features::paths::PARTICLES;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo4) else {
            eprintln!("halo4_armor_effects_draw_only_on_their_shown_permutation: kit skipped");
            return;
        };
        let shot = Shot { model: "objects\\characters\\storm_masterchief\\storm_masterchief".to_owned(), shaders: true, lights: true, yaw: 0.3, pitch: 0.1, kind: Some("biped".to_owned()) };
        let options = |particles: bool| {
            let mut dropped = particles_only();
            if !particles {
                dropped.push(PARTICLES.to_owned());
            }
            ShotOptions { time: 2.0, biped: true, variant: Some("chief".to_owned()), dropped, ..ShotOptions::new(GameId::Halo4) }
        };
        let mut loaded = shot_frame(&source, &shot, &options(true));
        let armor = |frame: &ModelGpuFrame| -> Vec<(String, bool)> {
            let shown = frame.shown.list(PARTICLES);
            frame.preview.particles.iter().enumerate().filter_map(|(index, system)| {
                let (region, permutation) = system.only_under()?;
                (region == "armor_fx").then(|| (permutation.clone(), shown.get(index).copied().unwrap_or(true)))
            }).collect()
        };
        let under_chief = armor(&loaded.frame);
        assert!(!under_chief.is_empty(), "the armor effect's systems load on their markers");
        assert!(under_chief.iter().all(|(_, shown)| !shown), "the chief variant shows no armor effect: {under_chief:?}");
        let unplaced: Vec<bool> = loaded.frame.preview.particles.iter().enumerate().filter(|(_, system)| system.only_under().is_none()).map(|(index, _)| loaded.frame.shown.is(PARTICLES, index)).collect();
        assert!(unplaced.iter().all(|shown| *shown), "control: a system on no permutation shows");
        // The control: the panel picks `armor_fx_00`.
        loaded.state.region_selections.insert("armor_fx".to_owned(), blam_sim::models::render_model_markers::ModelRegionSelection { enabled: true, permutation: "armor_fx_00".to_owned() });
        let picked = crate::app::model_preview::frame::build_frame(&loaded.data, &loaded.state, loaded.rect, 2.0, loaded.frame.background, &[]);
        let flame = armor(&picked);
        assert!(flame.iter().any(|(permutation, shown)| permutation == "armor_fx_00" && *shown), "control: armor_fx_00's systems show: {flame:?}");
        assert!(flame.iter().all(|(permutation, shown)| *shown == (permutation == "armor_fx_00")), "only that permutation's: {flame:?}");
        // The picture at rest: nothing of the armor effect draws.
        let Some(gpu) = blam_render::harness::device::gpu_for("halo4_armor_effects_draw_only_on_their_shown_permutation") else {
            return;
        };
        let with = shoot_with_options(gpu, &source, &shot, &options(true));
        let without = shoot_with_options(gpu, &source, &shot, &options(false));
        if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
            let dir = std::path::Path::new(&dir).join("halo4_armor_effects");
            crate::app::model_preview::harness::shot::save_shot_png(&dir.join("chief_at_rest.png"), &with);
        }
        let differ = changed(&with, &without);
        eprintln!("the particles at rest change {differ} pixels");
        assert!(differ < 20, "the chief variant at rest draws no armor effect: {differ} pixels");
    }

    /// OBJ-FX ("the grid draws on top of the cortana model"): Halo 4's
    /// Cortana is a hologram, which lays no depth, so the grid drawn after
    /// the game's frame (depth tested only against the depth laid) drew its
    /// lines over her. The grid is laid under the composite now
    /// (`object_draws::GridUnder`), so her picture blends over the lines:
    /// where the gridless shot shows her, no pixel of the grid shot is the
    /// grid's own colour. The control: where the gridless shot shows the
    /// background, the grid draws in that colour.
    #[test]
    fn halo4_hologram_draws_over_the_grid() {
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo4) else {
            eprintln!("halo4_hologram_draws_over_the_grid: kit skipped");
            return;
        };
        let Some(gpu) = blam_render::harness::device::gpu_for("halo4_hologram_draws_over_the_grid") else {
            return;
        };
        let shot = Shot { model: "objects\\characters\\storm_cortana\\storm_cortana".to_owned(), shaders: true, lights: true, yaw: 0.3, pitch: 0.15, kind: Some("biped".to_owned()) };
        let options = |grid: bool| ShotOptions { time: 2.0, biped: true, grid, ..ShotOptions::new(GameId::Halo4) };
        let bare = shoot_with_options(gpu, &source, &shot, &options(false));
        let gridded = shoot_with_options(gpu, &source, &shot, &options(true));
        let background = bare[..4].to_vec();
        let pixels = |shot: &[u8]| shot.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>();
        let (bare, gridded) = (pixels(&bare), pixels(&gridded));
        // The grid's minor-line colour: the commonest the grid lays on the
        // background.
        let mut counts = std::collections::HashMap::new();
        for (off, on) in bare.iter().zip(&gridded) {
            if off[..] == background[..3] && on != off {
                *counts.entry(*on).or_insert(0usize) += 1;
            }
        }
        let (line, on_background) = counts.into_iter().max_by_key(|(_, count)| *count).expect("the grid draws");
        let over_her = bare.iter().zip(&gridded).filter(|(off, on)| off[..] != background[..3] && **on == line).count();
        eprintln!("grid colour {line:?}: {on_background} pixels on the background, {over_her} over the model");
        assert!(on_background > 1000, "control: the grid draws on the background: {on_background}");
        assert!(over_her < 20, "the grid draws over the hologram: {over_her} pixels");
    }

    /// OBJ-FX (a): a play of Halo 3's `shield depleted effect` runs the
    /// shield as the game's damage does (`functions::shield`): at the hit
    /// the shield is empty, depleted, and `current_shield_damage` is 1, so
    /// the shell shows (`gen3_shield_showing`: damage on a model with `has
    /// shield impact effect`); a tick later the depleted shield's damage is
    /// cleared and the shell is gone; past the chief's 5 s stun the shield
    /// recharges and the `shield recharging effect`'s function comes on.
    /// The control: the same frames with nothing played keep the shield
    /// whole, undamaged, and the recharge's function unset.
    #[test]
    #[allow(clippy::neg_cmp_op_on_partial_ord, reason = "the negated compare is meant: NaN takes the other branch")]
    fn halo3_shield_collapse_runs_the_shield() {
        use blam_sim::objects::object_functions::CURRENT_SHIELD_DAMAGE;
        use blam_sim::objects::object_functions::SHIELD_DEPLETED;
        use blam_sim::objects::object_functions::SHIELD_VITALITY;
        use blam_sim::objects::damage_reach::gen3_shield_showing;
        use blam_sim::objects::damage_reach::object_shield_of;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo3) else {
            eprintln!("halo3_shield_collapse_runs_the_shield: kit skipped");
            return;
        };
        let shot = Shot { model: "objects\\characters\\masterchief\\masterchief".to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.2, kind: Some("biped".to_owned()) };
        let mut loaded = shot_frame(&source, &shot, &ShotOptions { time: 2.0, biped: true, ..ShotOptions::new(GameId::Halo3) });
        let rules = loaded.data.shield.clone().expect("the chief's model has a shield");
        assert_eq!((rules.stun, rules.recharge), (5.0, 2.0));
        let recharge = rules.recharging_effect.clone().expect("a recharging effect");
        let at = |loaded: &crate::app::model_preview::harness::shot::ShotFrame, time: f32| {
            let frame = crate::app::model_preview::frame::build_frame(&loaded.data, &loaded.state, loaded.rect, time, loaded.frame.background, &[]);
            let values = frame.function_values.clone().unwrap_or_default();
            let read = |name: &str| values.get(name).copied().unwrap_or(f32::NAN);
            let showing = gen3_shield_showing(frame.function_values.as_ref(), Some(object_shield_of(&frame.preview.h3.object_shields, 0)));
            (read(SHIELD_VITALITY), read(SHIELD_DEPLETED), read(CURRENT_SHIELD_DAMAGE), read(&recharge), showing)
        };
        let rest = [at(&loaded, 10.0), at(&loaded, 10.5), at(&loaded, 15.5)];
        eprintln!("at rest: {rest:?}");
        assert!(rest.iter().all(|(_, _, damage, _, showing)| !showing && !(*damage > 0.0)), "control: at rest no shell");
        let play = rules.play_of("shield depleted effect: shield_collapse", 10.0).unwrap();
        loaded.state.shield_plays.insert(loaded.data.geometry_id, play);
        let (hit, later, recharging) = (at(&loaded, 10.0), at(&loaded, 10.5), at(&loaded, 15.5));
        eprintln!("hit {hit:?}, later {later:?}, recharging {recharging:?}");
        assert_eq!((hit.0, hit.1, hit.2, hit.3), (0.0, 1.0, 1.0, 0.0), "the hit: empty, depleted, damaged");
        assert!(hit.4, "the shell shows at the hit");
        assert_eq!((later.0, later.1, later.2), (0.0, 1.0, 0.0), "stunned: a depleted shield's damage is cleared");
        assert!(!later.4, "the shell is gone");
        assert!(recharging.0 > 0.0 && recharging.1 == 0.0 && recharging.3 == 1.0, "past the stun the shield recharges and plays its effect");
    }

    /// OBJ-FX (a), Reach: a play of the spartan's shield section's collapse
    /// (`transition effect (generic): shield_collapse`) runs the section as
    /// `object_damage_update_recharging` does (`functions::shield`): the
    /// rules read from the model's live `damage info` (section 2, stun 6 s,
    /// recharge 3 s); at the hit the shield is empty, depleted, damaged; in
    /// the stun the damage is cleared; at 6 s the pre-recharge effect's
    /// function is on; at 6.5 s the shield recharges with the recharging
    /// effect's on. The control: nothing played keeps the shield whole.
    #[test]
    fn reach_shield_collapse_runs_the_section() {
        use blam_sim::objects::object_functions::CURRENT_SHIELD_DAMAGE;
        use blam_sim::objects::object_functions::SHIELD_DEPLETED;
        use blam_sim::objects::object_functions::SHIELD_VITALITY;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::HaloReach) else {
            eprintln!("reach_shield_collapse_runs_the_section: kit skipped");
            return;
        };
        let shot = Shot { model: "objects\\characters\\spartans\\spartans".to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.2, kind: Some("biped".to_owned()) };
        let mut loaded = shot_frame(&source, &shot, &ShotOptions { time: 2.0, biped: true, ..ShotOptions::new(GameId::HaloReach) });
        let rules = loaded.data.shield.clone().expect("the spartan's model has a shield section");
        eprintln!("{rules:?}");
        assert_eq!((rules.stun, rules.recharge, rules.only_when_empty), (6.0, 3.0, true));
        let (collapse, recharge, precharge) = (rules.depleted_effect.clone().unwrap(), rules.recharging_effect.clone().unwrap(), rules.precharge_effect.clone().unwrap());
        let at = |loaded: &crate::app::model_preview::harness::shot::ShotFrame, time: f32| {
            let frame = crate::app::model_preview::frame::build_frame(&loaded.data, &loaded.state, loaded.rect, time, loaded.frame.background, &[]);
            let values = frame.function_values.unwrap_or_default();
            let read = |name: &str| values.get(name).copied().unwrap_or(f32::NAN);
            // The recharge's function as the frame's inputs hold it: nothing
            // this preview draws reads it (the effect's parts are not
            // particles), so the functions' values leave it out.
            let inputs = crate::app::model_preview::frame::shield_inputs(&loaded.data, &loaded.state, time);
            let set = inputs.and_then(|inputs| inputs.get(loaded.data.geometry_id, &recharge)).unwrap_or(f32::NAN);
            (read(SHIELD_VITALITY), read(SHIELD_DEPLETED), read(CURRENT_SHIELD_DAMAGE), read(&precharge), set)
        };
        let rest = at(&loaded, 16.5);
        eprintln!("at rest {rest:?}");
        assert!(rest.0 == 1.0 && rest.1 == 0.0, "control: at rest the shield is whole");
        let play = rules.play_of(&collapse, 10.0).expect("the collapse is a shield play");
        loaded.state.shield_plays.insert(loaded.data.geometry_id, play);
        let (hit, stunned, warned, recharging) = (at(&loaded, 10.0), at(&loaded, 13.0), at(&loaded, 16.0), at(&loaded, 16.5));
        eprintln!("hit {hit:?}, stunned {stunned:?}, warned {warned:?}, recharging {recharging:?}");
        assert_eq!((hit.0, hit.1, hit.2), (0.0, 1.0, 1.0), "the hit");
        assert_eq!((stunned.0, stunned.2, stunned.3), (0.0, 0.0, 0.0), "stunned");
        assert_eq!((warned.0, warned.3, warned.4), (0.0, 1.0, 0.0), "the pre-recharge warning");
        assert!(recharging.0 > 0.0 && recharging.1 == 0.0 && recharging.4 == 1.0, "recharging with its effect");
    }

    /// OBJ-FX (a), Halo 4: the chief's shield section (`storm_masterchief`
    /// `damage info` section 2: stun 6 s, recharge 2 s) runs as Reach's
    /// (`functions::shield`, confirmed in MCC Halo 4 Sapien): the collapse
    /// empties and depletes it, its stun holds it empty, and past 6 s it
    /// recharges with the recharging effect's function on, under the name
    /// the Effects card lists it by. The control: nothing played leaves the
    /// shield whole.
    #[test]
    fn halo4_shield_collapse_runs_the_section() {
        use blam_sim::objects::object_functions::SHIELD_DEPLETED;
        use blam_sim::objects::object_functions::SHIELD_VITALITY;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo4) else {
            eprintln!("halo4_shield_collapse_runs_the_section: kit skipped");
            return;
        };
        let shot = Shot { model: "objects\\characters\\storm_masterchief\\storm_masterchief".to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.2, kind: Some("biped".to_owned()) };
        let mut loaded = shot_frame(&source, &shot, &ShotOptions { time: 2.0, biped: true, variant: Some("chief".to_owned()), ..ShotOptions::new(GameId::Halo4) });
        let rules = loaded.data.shield.clone().expect("the chief's model has a shield section");
        eprintln!("{rules:?}");
        assert_eq!((rules.stun, rules.recharge), (6.0, 2.0));
        let inputs = crate::app::model_preview::frame::shader_input_names(&loaded.data, 0);
        let events: Vec<String> = loaded.data.object_functions.as_ref().map(|functions| crate::app::model_preview::functions::function_names(functions, &inputs).0.into_iter().map(str::to_owned).collect()).unwrap_or_default();
        let (collapse, recharge) = (rules.depleted_effect.clone().unwrap(), rules.recharging_effect.clone().unwrap());
        assert!(events.contains(&collapse) && events.contains(&recharge), "the card lists both: {events:?}");
        let at = |loaded: &crate::app::model_preview::harness::shot::ShotFrame, time: f32| {
            let frame = crate::app::model_preview::frame::build_frame(&loaded.data, &loaded.state, loaded.rect, time, loaded.frame.background, &[]);
            let values = frame.function_values.unwrap_or_default();
            let read = |name: &str| values.get(name).copied().unwrap_or(f32::NAN);
            (read(SHIELD_VITALITY), read(SHIELD_DEPLETED), read(&recharge))
        };
        let rest = at(&loaded, 16.5);
        assert!(rest.0 == 1.0 && rest.1 == 0.0, "control: at rest the shield is whole: {rest:?}");
        loaded.state.shield_plays.insert(loaded.data.geometry_id, rules.play_of(&collapse, 10.0).unwrap());
        let (hit, stunned, recharging) = (at(&loaded, 10.0), at(&loaded, 15.0), at(&loaded, 16.5));
        eprintln!("hit {hit:?}, stunned {stunned:?}, recharging {recharging:?}");
        assert_eq!((hit.0, hit.1), (0.0, 1.0));
        assert_eq!((stunned.0, stunned.2), (0.0, 0.0));
        assert!(recharging.0 > 0.0 && recharging.1 == 0.0 && recharging.2 == 1.0, "recharging with its effect");
    }

    /// OBJ-FX (a), Halo 2: the chief's shield (`new damage info[0]`: the
    /// shield's own `stun time` 5 s and `recharge time` 2 s, the second of
    /// each beside the body's 10 s and 5 s) runs as Halo 2's damage does
    /// (`functions::shield`, MCC `halo2_tag_test`): the collapse empties and
    /// depletes it, the stun holds it, then it recharges and the recharging
    /// effect's input comes on. The control: nothing played leaves it whole.
    #[test]
    fn halo2_shield_collapse_runs_the_shield() {
        use blam_sim::objects::object_functions::SHIELD_DEPLETED;
        use blam_sim::objects::object_functions::SHIELD_VITALITY;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("halo2_shield_collapse_runs_the_shield: kit skipped");
            return;
        };
        let shot = Shot { model: "objects\\characters\\masterchief\\masterchief".to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.2, kind: Some("biped".to_owned()) };
        let mut loaded = shot_frame(&source, &shot, &ShotOptions { time: 2.0, biped: true, ..ShotOptions::new(GameId::Halo2) });
        let rules = loaded.data.shield.clone().expect("the chief's model has a shield");
        eprintln!("{rules:?}");
        assert_eq!((rules.stun, rules.recharge, rules.only_when_empty), (5.0, 2.0, false), "the shield's, not the body's");
        let (collapse, recharge) = (rules.depleted_effect.clone().unwrap(), rules.recharging_effect.clone().unwrap());
        let at = |loaded: &crate::app::model_preview::harness::shot::ShotFrame, time: f32| {
            let inputs = crate::app::model_preview::frame::shield_inputs(&loaded.data, &loaded.state, time);
            let read = |name: &str| inputs.as_ref().and_then(|inputs| inputs.get(loaded.data.geometry_id, name)).unwrap_or(f32::NAN);
            (read(SHIELD_VITALITY), read(SHIELD_DEPLETED), read(&recharge))
        };
        assert!(at(&loaded, 12.0).0.is_nan(), "control: nothing played writes no shield");
        loaded.state.shield_plays.insert(loaded.data.geometry_id, rules.play_of(&collapse, 10.0).expect("the collapse is a shield play"));
        let (hit, stunned, recharging) = (at(&loaded, 10.0), at(&loaded, 14.5), at(&loaded, 15.5));
        eprintln!("hit {hit:?}, stunned {stunned:?}, recharging {recharging:?}");
        assert_eq!(hit, (0.0, 1.0, 0.0));
        assert_eq!(stunned, (0.0, 1.0, 0.0));
        assert!(recharging.0 > 0.0 && recharging.1 == 0.0 && recharging.2 == 1.0, "recharging with its effect");
        // The frame built from it carries the shield into the functions.
        let frame = crate::app::model_preview::frame::build_frame(&loaded.data, &loaded.state, loaded.rect, 10.0, loaded.frame.background, &[]);
        assert!(frame.function_values.is_some(), "Halo 2's object has functions");
    }
}
