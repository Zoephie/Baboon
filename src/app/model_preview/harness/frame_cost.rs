//! What a preview frame costs on the CPU, measured on real kit objects: the
//! PERF-01 preview scenario. Every test here is `#[ignore]`d and asserts no
//! time; each fails only when its scenario did not happen (a model that did
//! not load, a target that was not found, a drag that moved nothing). Run them
//! all with
//!
//! ```text
//! BLAM_TEST_H3EK=… BLAM_TEST_HREK=… BLAM_TEST_H4EK=… BLAM_TEST_H2EK=… BLAM_TEST_ODSTEK=… \
//!   BABOON_FRAME_COST_CSV=<file> H3_PICTURE_FORMAT_SHOT=<folder> REACH_BLUR_SHOT=<folder> \
//!   cargo test --release frame_cost -- --ignored --nocapture --test-threads=1
//! ```
//!
//! | Test | What it logs |
//! |---|---|
//! | [`frame_cost_cpu`] | Per frame and target: `build_frame`, `FeatureShown::of` alone, the gen3 batch gathering, and the particle, cheap particle and strip steps, each as ms, allocations and the [`counters`](super::counters); frame 0 is the 6 s pre-roll. A CSV at `BABOON_FRAME_COST_CSV`. |
//! | [`frame_cost_pose_drag`] | The Chief's hand dragged along the gizmo's x arrow (an axis lock), limits on, through the viewport: per pointer event its ms and `pose::apply` calls. |
//! | [`frame_cost_h2_pass_programs`] | macOS: the first 50 Halo 2 models into one renderer, the dx9 pass programs it holds after each. |
//! | [`frame_cost_picture_format`] | macOS: WP16-a-S4-02's evidence, a snapshot matte and a light-theme shot of an ODST object whose screen effects round-trip through `picture`, with `picture` and `behind` as `SRGB8_ALPHA8` and as `RGBA16F`; PNGs and their channel deltas into `H3_PICTURE_FORMAT_SHOT` (see `shot`'s variables). |
//! | [`frame_cost_blur_space`] | macOS: the Reach warthog under the blurring definition of `reach_test_explosion_large`'s screen effect, its blur in light (before) and on the encoded picture (Reach's, after): snapshot mattes, fit and close-up, and a light-theme shot with the grid; PNGs and their channel deltas into `REACH_BLUR_SHOT`. |
//! | [`frame_cost_h2_layer_passes`] | `resolve_h2_layer_passes` over every Halo 2 shader, each layer, timed per shader ([`timing_log`]). |
//!
//! Targets: the Halo 3 Chief, the Reach warthog, the Reach Spartan holding the
//! assault rifle in its rifle idle (Reach IK), and the Halo 4 `effect_scenery`
//! with the most particle systems, found by scanning the kit. Each is looked
//! up by name and its path printed; `BABOON_FRAME_COST_TAGS=game|path|extension[|clip[|weapon]],…`
//! replaces them (`game` one of `h2`, `h3`, `odst`, `reach`, `h4`).
//! `BABOON_FRAME_COST_FRAMES` sets how many frames each runs (300).

use crate::app::model_preview::*;
use crate::app::model_preview::data::RenderModelPreviewNode;
use crate::app::model_preview::animation::armature_node_matrices;
use crate::app::model_preview::animation::armature_node_positions;
use crate::app::model_preview::common::camera::PreviewCamera;
use crate::app::model_preview::load::PreviewLoadSettings;
use crate::app::model_preview::selection::default_variant_index;
use crate::app::model_preview::selection::reset_model_preview_selection;
use super::counters;
use super::kit::{kit_root, tags_under, try_kit_preview_with};
use crate::app::model_preview::common::features::FeatureShown;
use crate::app::model_preview::common::sprites::{advance_cheap_particles, advance_particles, advance_strips};
use crate::app::model_preview::common::view::camera_view_frame;
use crate::app::model_preview::gen3::render::Gen3BatchRef;
use crate::app::model_preview::renderer::{SlotSimulations, particle_ground};
use crate::app::tests::counting_alloc::ALLOCATIONS;
use crate::core::game::GameId;
#[cfg(target_os = "macos")]
use crate::core::source::TagSource;
use eframe::egui;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

/// How many frames each target runs, at 60 a second.
fn frames() -> usize {
    std::env::var("BABOON_FRAME_COST_FRAMES")
        .ok()
        .and_then(|frames| frames.parse().ok())
        .unwrap_or(300)
}

/// A game by the short name the target list uses.
fn game_named(name: &str) -> GameId {
    match name {
        "h2" => GameId::Halo2,
        "h3" => GameId::Halo3,
        "odst" => GameId::Halo3Odst,
        "reach" => GameId::HaloReach,
        "h4" => GameId::Halo4,
        other => panic!("no game {other:?}; the games are h2, h3, odst, reach, h4"),
    }
}

/// One object the harness steps.
#[derive(Debug, Clone)]
struct Target {
    game: GameId,
    path: String,
    extension: String,
    clip: Option<String>,
    weapon: Option<String>,
}

impl Target {
    fn new(game: GameId, path: &str, extension: &str) -> Self {
        Self { game, path: path.to_owned(), extension: extension.to_owned(), clip: None, weapon: None }
    }

    /// `game|path|extension[|clip[|weapon]]`.
    fn parse(spec: &str) -> Self {
        let fields: Vec<&str> = spec.split('|').map(str::trim).collect();
        assert!(fields.len() >= 3, "BABOON_FRAME_COST_TAGS: {spec:?} is not game|path|extension[|clip[|weapon]]");
        let named = |at: usize| fields.get(at).filter(|field| !field.is_empty()).map(|field| (*field).to_owned());
        Self { clip: named(3), weapon: named(4), ..Self::new(game_named(fields[0]), fields[1], fields[2]) }
    }

    fn label(&self) -> String {
        format!("{:?}:{}.{}", self.game, self.path, self.extension)
    }

    fn group(&self) -> [u8; 4] {
        crate::core::document::value::extension_to_group_tag_in_game(&self.extension, Some(self.game))
            .unwrap_or_else(|| panic!("no {:?} group named {}", self.game, self.extension))
            .to_be_bytes()
    }
}

/// The preview of `target` with its state as the panel sets it up, posed at
/// its clip, or why it did not load.
fn load_target(target: &Target) -> Result<(ModelPreviewData, ModelPreviewState), String> {
    let root = kit_root(target.game).ok_or_else(|| format!("no {:?} kit", target.game))?;
    let settings = PreviewLoadSettings { weapon: target.weapon.clone(), ..Default::default() };
    let mut data = try_kit_preview_with(&root, target.game, &target.path, &target.extension, target.group(), &settings)?;
    let mut state = ModelPreviewState::default();
    reset_model_preview_selection(&mut state, &data, default_variant_index(&data));
    state.game_shaders = true;
    state.default_lights = true;
    state.yaw = 0.6;
    state.pitch = 0.25;
    state.perspective = true;
    state.weapon = target.weapon.clone();
    if let Some(clip) = &target.clip {
        let source = super::kit::kit_source_at(&root, target.game);
        let entry = super::kit::kit_entry(&root, &target.path, &target.extension, target.group());
        animation::pose_for_shot(&source, &entry, &mut data, &mut state, clip);
    }
    Ok((data, state))
}

/// The Halo 4 `effect_scenery` with the most particle systems (then cheap
/// emitters), each one's counts printed; `None` with no kit.
fn busiest_h4_effect() -> Option<Target> {
    let root = kit_root(GameId::Halo4)?;
    let mut best: Option<(usize, usize, Target)> = None;
    for path in tags_under(&root, &root, "effect_scenery") {
        let target = Target::new(GameId::Halo4, &path, "effect_scenery");
        match load_target(&target) {
            Ok((data, _)) => {
                let (systems, cheap) = (data.preview.particles.len(), data.preview.gen3.cheap_emitters.len());
                eprintln!("NOTE scan {path}: {systems} particle systems, {cheap} cheap emitters");
                if best.as_ref().is_none_or(|(most, most_cheap, _)| (systems, cheap) > (*most, *most_cheap)) {
                    best = Some((systems, cheap, target));
                }
            }
            Err(error) => eprintln!("NOTE scan {path}: did not load: {error}"),
        }
    }
    best.map(|(.., target)| target)
}

/// The targets: `BABOON_FRAME_COST_TAGS`, else the four this module names.
fn targets() -> Vec<Target> {
    if let Ok(list) = std::env::var("BABOON_FRAME_COST_TAGS") {
        return list.split(',').filter(|spec| !spec.trim().is_empty()).map(Target::parse).collect();
    }
    let mut targets = vec![
        Target::new(GameId::Halo3, "objects\\characters\\masterchief\\masterchief", "biped"),
        Target::new(GameId::HaloReach, "objects\\vehicles\\human\\warthog\\warthog", "vehicle"),
        Target {
            clip: Some("combat:rifle:idle".to_owned()),
            weapon: Some("objects\\weapons\\rifle\\assault_rifle\\assault_rifle".to_owned()),
            ..Target::new(GameId::HaloReach, "objects\\characters\\spartans\\spartans", "biped")
        },
    ];
    targets.extend(busiest_h4_effect());
    targets
}

/// The sections of a frame, in the order they run.
const SECTIONS: [&str; 6] = ["build_frame", "feature_shown", "batch_select", "particles", "cheap", "strips"];

/// One section's cost in one frame.
#[derive(Clone, Copy, Default)]
struct Cost {
    time: Duration,
    allocations: usize,
    counts: [u64; 7],
}

/// `work`'s time, allocations and counts on this thread.
fn measure<R>(work: impl FnOnce() -> R) -> (R, Cost) {
    let (allocated, counted) = (ALLOCATIONS.with(std::cell::Cell::get), counters::snapshot());
    let start = Instant::now();
    let out = work();
    let time = start.elapsed();
    let allocations = ALLOCATIONS.with(std::cell::Cell::get) - allocated;
    (out, Cost { time, allocations, counts: counters::since(counted) })
}

/// Each section's cost per frame of `data` shown as `state`, over `frames`
/// frames at 60 a second from time 0: what the viewport and the gen3
/// pipeline do on the CPU every frame, without GL. The gen3 batch gathering
/// is `begin_frame`'s, short of the material lookup, which needs the GPU.
fn step(data: &ModelPreviewData, state: &ModelPreviewState, frames: usize) -> Vec<[Cost; 6]> {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 760.0));
    let mut simulations = SlotSimulations::default();
    let ground = particle_ground(&data.preview);
    (0..frames)
        .map(|at| {
            let time = at as f32 / 60.0;
            let (frame, build) = measure(|| frame::build_frame(data, state, rect, time, [0.0; 3], &[]));
            let (_, shown) = measure(|| FeatureShown::of(&data.preview, &state.region_selections));
            let (_, batches) = measure(|| {
                frame
                    .visible_batches
                    .iter()
                    .filter_map(|&index| Gen3BatchRef::new(&frame.preview, index))
                    .collect::<Vec<_>>()
            });
            let view = camera_view_frame(&frame.camera);
            let bones = frame.bones.as_deref().map(Vec::as_slice);
            let (_, particles) = measure(|| advance_particles(&mut simulations, ground, &frame, bones, &view));
            let (_, cheap) = measure(|| advance_cheap_particles(&mut simulations, &frame, bones, &view));
            let (_, strips) = measure(|| advance_strips(&mut simulations, &frame, bones, &view));
            [build, shown, batches, particles, cheap, strips]
        })
        .collect()
}

/// `values`' median, 95th centile and largest.
fn spread(values: &mut [f64]) -> (f64, f64, f64) {
    if values.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    values.sort_by(f64::total_cmp);
    let at = |fraction: f64| values[((values.len() - 1) as f64 * fraction).round() as usize];
    (at(0.5), at(0.95), values[values.len() - 1])
}

#[test]
#[ignore = "manual: the kits named in the module doc"]
fn frame_cost_cpu() {
    let mut csv = String::from("target,frame,time,section,ms,allocations");
    for (name, _) in counters::ALL {
        let _ = write!(csv, ",{name}");
    }
    csv.push('\n');
    let mut ran = 0;
    let frames = frames();
    for target in targets() {
        let label = target.label();
        eprintln!("NOTE target {label} (clip {:?}, weapon {:?})", target.clip, target.weapon);
        let (data, state) = load_target(&target).unwrap_or_else(|error| panic!("{label}: {error}"));
        eprintln!(
            "NOTE {label}: {} batches, {} nodes, {} particle systems, {} cheap emitters, {} strips, {} solvers posed",
            data.preview.batches.len(),
            data.preview.nodes.len(),
            data.preview.particles.len(),
            data.preview.gen3.cheap_emitters.len(),
            data.preview.gen3.strips.len(),
            state.animation.pose.as_ref().map_or(0, |pose| pose.solvers.len()),
        );
        let costs = step(&data, &state, frames);
        for (at, frame) in costs.iter().enumerate() {
            for (section, cost) in SECTIONS.iter().zip(frame) {
                let _ = write!(
                    csv,
                    "{label},{at},{:.4},{section},{:.4},{}",
                    at as f32 / 60.0,
                    cost.time.as_secs_f64() * 1000.0,
                    cost.allocations
                );
                for count in cost.counts {
                    let _ = write!(csv, ",{count}");
                }
                csv.push('\n');
            }
        }
        for (index, section) in SECTIONS.iter().enumerate() {
            let first = &costs[0][index];
            let rest = &costs[1..];
            let mut times: Vec<f64> = rest.iter().map(|frame| frame[index].time.as_secs_f64() * 1000.0).collect();
            let (median, p95, most) = spread(&mut times);
            let per_frame = |value: f64| value / rest.len().max(1) as f64;
            let allocations = per_frame(rest.iter().map(|frame| frame[index].allocations as f64).sum());
            let counts: Vec<String> = counters::ALL
                .iter()
                .enumerate()
                .map(|(at, (name, _))| (name, per_frame(rest.iter().map(|frame| frame[index].counts[at] as f64).sum())))
                .filter(|(_, mean)| *mean > 0.0)
                .map(|(name, mean)| format!("{name} {mean:.1}"))
                .collect();
            eprintln!(
                "SUMMARY {label} {section}: frame0 {:.3} ms ({} allocs); frames 1..{frames}: median {median:.4} ms, p95 {p95:.4} ms, max {most:.4} ms, {allocations:.1} allocs/frame; per frame {}",
                first.time.as_secs_f64() * 1000.0,
                first.allocations,
                counts.join(", ")
            );
        }
        ran += 1;
    }
    assert!(ran > 0, "no target ran");
    match std::env::var_os("BABOON_FRAME_COST_CSV") {
        Some(path) => std::fs::write(&path, csv).unwrap_or_else(|error| panic!("{}: {error}", path.to_string_lossy())),
        None => eprintln!("NOTE BABOON_FRAME_COST_CSV unset: the CSV was not written"),
    }
}

/// The node `nodes` names the right hand (`r_hand`, `b_r_hand` …), else the
/// last node.
fn right_hand(nodes: &[RenderModelPreviewNode]) -> usize {
    nodes
        .iter()
        .position(|node| {
            let name = node.name.to_ascii_lowercase();
            name.ends_with("r_hand") || name.ends_with("right_hand")
        })
        .unwrap_or(nodes.len().saturating_sub(1))
}

#[test]
#[ignore = "manual: BLAM_TEST_H3EK"]
fn frame_cost_pose_drag() {
    let target = Target::new(GameId::Halo3, "objects\\characters\\masterchief\\masterchief", "biped");
    let Some(_) = kit_root(target.game) else {
        return;
    };
    let (data, mut state) = load_target(&target).unwrap_or_else(|error| panic!("{}: {error}", target.label()));
    let hand = right_hand(&data.preview.nodes);
    state.pose.on = true;
    state.pose.limits = true;
    eprintln!(
        "NOTE pose drag on {}: {} nodes, {} joint limits, joint {hand} {:?}",
        target.label(),
        data.preview.nodes.len(),
        data.preview.joint_limits.len(),
        data.preview.nodes[hand].name
    );
    let context = egui::Context::default();
    let size = egui::vec2(1000.0, 760.0);
    let mut clock = 0.0;
    let mut rect = egui::Rect::NOTHING;
    // One UI frame through the viewport: its ms and the pose applies it made.
    let mut frame = |state: &mut ModelPreviewState, events: Vec<egui::Event>| {
        clock += 1.0 / 60.0;
        let (_, cost) = measure(|| {
            crate::app::run_ui_test(
                &context,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size + egui::vec2(40.0, 40.0))),
                    time: Some(clock),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        rect = egui::Rect::from_min_size(ui.cursor().min, size);
                        viewport::draw_model_viewport(ui, &data, state, size);
                    });
                },
            )
        });
        (rect, cost)
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    /// A frame drawn with these events: where the viewport sat, and its cost.
    type DrawFrame<'f> = dyn FnMut(&mut ModelPreviewState, Vec<egui::Event>) -> (egui::Rect, Cost) + 'f;
    let slide = |frame: &mut DrawFrame<'_>,
                     state: &mut ModelPreviewState,
                     from: egui::Pos2,
                     to: egui::Pos2,
                     steps: usize|
     -> Vec<Cost> {
        (1..=steps)
            .map(|step| frame(state, vec![egui::Event::PointerMoved(from + (to - from) * (step as f32 / steps as f32))]).1)
            .collect()
    };
    frame(&mut state, vec![]);
    let (rect, _) = frame(&mut state, vec![]);
    state.pose.select_only(Some(hand));
    let camera = PreviewCamera::new(&data, &state, rect);
    let at = armature_node_positions(&data, &state)[hand];
    // The x arrow, most of the way out, as the gizmo draws it.
    let length = 70.0 / camera.points_per_unit(at);
    let arrow = camera.project([at[0] + length * 0.7, at[1], at[2]]).pos;
    let along = (arrow - camera.project(at).pos).normalized();
    slide(&mut frame, &mut state, rect.center(), arrow, 4);
    frame(&mut state, vec![button(arrow, true)]);
    let to = arrow + along * 120.0;
    let events = slide(&mut frame, &mut state, arrow, to, 30);
    frame(&mut state, vec![button(to, false)]);
    let moved = armature_node_positions(&data, &state)[hand];
    let dragged = events.iter().filter(|cost| cost.counts[6] > 0).count();
    let mut times: Vec<f64> = events.iter().map(|cost| cost.time.as_secs_f64() * 1000.0).collect();
    for (index, cost) in events.iter().enumerate() {
        eprintln!(
            "POSE event {index}: {:.3} ms, {} pose applies, {} allocations",
            cost.time.as_secs_f64() * 1000.0,
            cost.counts[6],
            cost.allocations
        );
    }
    let applies: u64 = events.iter().map(|cost| cost.counts[6]).sum();
    let (median, p95, most) = spread(&mut times);
    // The matrices the drag reads, timed alone, for the share of a frame they are.
    let (_, matrices) = measure(|| armature_node_matrices(&data, &state));
    eprintln!(
        "SUMMARY pose drag: {} events, median {median:.3} ms, p95 {p95:.3} ms, max {most:.3} ms per event, {:.1} pose applies per event; armature_node_matrices alone {:.3} ms ({} applies); hand {at:?} -> {moved:?}",
        events.len(),
        applies as f64 / events.len() as f64,
        matrices.time.as_secs_f64() * 1000.0,
        matrices.counts[6]
    );
    assert!(dragged > 0 && state.pose.is_posed(), "the drag posed nothing: the arrow at {arrow:?} took no press");
    assert!((moved[0] - at[0]).abs() > 1e-3, "the hand did not move along x: {at:?} -> {moved:?}");
}

/// With `BABOON_TIMING_LOG=1`: the 20 slowest of `timed`, by name, under
/// `label`, and their total. Nothing otherwise.
pub(in crate::app::model_preview) fn timing_log(label: &str, timed: &mut [(String, Duration)]) {
    if std::env::var_os("BABOON_TIMING_LOG").is_none() {
        return;
    }
    let total: Duration = timed.iter().map(|(_, time)| *time).sum();
    timed.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
    eprintln!("TIMING {label}: {} items, {:.3} ms in all; the slowest:", timed.len(), total.as_secs_f64() * 1000.0);
    for (name, time) in timed.iter().take(20) {
        eprintln!("TIMING {label}   {:.3} ms  {name}", time.as_secs_f64() * 1000.0);
    }
}

#[test]
#[ignore = "manual: BLAM_TEST_H2EK and BABOON_TIMING_LOG=1"]
fn frame_cost_h2_layer_passes() {
    use crate::app::model_preview::dx9::passes::Dx9Layer;
    let Some(root) = kit_root(GameId::Halo2) else {
        return;
    };
    let source = super::kit::kit_source_at(&root, GameId::Halo2);
    let shaders = tags_under(&root, &root, "shader");
    let mut timed = Vec::new();
    let (mut resolved, mut passes, mut refused) = (0, 0, 0);
    for path in &shaders {
        let shader = crate::app::export::load_referenced_tag_from_source(&source, path, "shader", *b"shad");
        let Ok(shader) = shader else {
            refused += 1;
            continue;
        };
        // A reader per shader, as a model's load makes one.
        let reader = load::TagReader::new(&source);
        let start = Instant::now();
        for layer in Dx9Layer::ALL {
            let read = |path: &str, extension: &str, group: &[u8; 4]| reader.load(path, extension, *group).ok();
            match h2::shader::resolve_h2_layer_passes(&shader, read, layer.tag_name(), layer.implementation()) {
                Ok(found) => passes += found.len(),
                Err(_) => refused += 1,
            }
        }
        timed.push((path.clone(), start.elapsed()));
        resolved += 1;
    }
    eprintln!("NOTE {resolved} of {} shaders resolved, {passes} passes, {refused} refusals", shaders.len());
    timing_log("resolve_h2_layer_passes per shader", &mut timed);
    assert!(resolved > 1000, "the Halo 2 kit's shaders: {resolved}");
}

/// The pass programs `renderer` holds: its dx9 keys, and every program linked under them.
#[cfg(target_os = "macos")]
fn pass_programs(renderer: &mut renderer::ModelGlRenderer) -> (usize, usize) {
    let programs = &renderer.core_mut().dx9.pass_programs;
    (programs.len(), programs.values().flat_map(|fragments| fragments.values()).map(Vec::len).sum())
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "manual: BLAM_TEST_H2EK"]
fn frame_cost_h2_pass_programs() {
    use super::shot::{Shot, ShotOptions, render};
    let Some(root) = kit_root(GameId::Halo2) else {
        return;
    };
    let source = super::kit::kit_source_at(&root, GameId::Halo2);
    let models: Vec<String> = tags_under(&root, &root.join("objects"), "model").into_iter().take(50).collect();
    let gl = std::sync::Arc::new(super::gl::headless_gl());
    let mut renderer = renderer::ModelGlRenderer::new(&gl).unwrap();
    let options = ShotOptions::new(GameId::Halo2);
    let mut drawn = 0;
    for (index, model) in models.iter().enumerate() {
        let shot = Shot { model: model.clone(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: None };
        let start = Instant::now();
        let painted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            render(&gl, &mut renderer, &source, &shot, &options);
        }));
        let (keys, linked) = pass_programs(&mut renderer);
        eprintln!(
            "PASSPROGRAMS {index} {model}: {} in {:.1} ms; pass_programs.len() {keys}, {linked} linked",
            if painted.is_ok() { "drawn" } else { "FAILED" },
            start.elapsed().as_secs_f64() * 1000.0
        );
        drawn += usize::from(painted.is_ok());
    }
    let (keys, linked) = pass_programs(&mut renderer);
    eprintln!("SUMMARY pass programs after {} models ({drawn} drawn): {keys} keys, {linked} linked", models.len());
    assert!(drawn > 40, "the Halo 2 models drew: {drawn} of {}", models.len());
}

/// The ODST objects whose screen effects run the picture round trip, tried
/// in order: the drone fighter's flight effect hangs a `shader_screen`, the
/// recon's helmet VISR's.
#[cfg(target_os = "macos")]
const PICTURE_FORMAT_CANDIDATES: [(&str, &str); 2] = [
    ("objects\\levels\\atlas\\beacons\\drone_fighter\\drone_fighter", "machine"),
    ("objects\\characters\\odst_recon\\odst_recon", "biped"),
];

/// RGBA `a` against `b`, colour and alpha: the largest channel difference,
/// the mean over every channel, and how many pixels differ at all.
#[cfg(target_os = "macos")]
fn channel_delta(a: &[u8], b: &[u8]) -> (u8, f64, usize) {
    let most = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    let sum: u64 = a.iter().zip(b).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
    let differing = a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a != b).count();
    (most, sum as f64 / a.len().max(1) as f64, differing)
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "manual: set H3_PICTURE_FORMAT_SHOT and BLAM_TEST_ODSTEK"]
fn frame_cost_picture_format() {
    use crate::app::model_preview::gen3::pipeline::PICTURE_FORMAT;
    use super::shot::{SHOT_SIZE, Shot, ShotFrame, ShotOptions, render, save_shot_png, shot_frame};
    use eframe::glow;
    let Some(folder) = std::env::var_os("H3_PICTURE_FORMAT_SHOT").map(std::path::PathBuf::from) else {
        eprintln!("skipped: set H3_PICTURE_FORMAT_SHOT to a folder for the picture-format pair");
        return;
    };
    let Some(root) = kit_root(GameId::Halo3Odst) else {
        return;
    };
    std::fs::create_dir_all(&folder).unwrap();
    let source = super::kit::kit_source_at(&root, GameId::Halo3Odst);
    let formats = [("srgb8", glow::SRGB8_ALPHA8), ("rgba16f", glow::RGBA16F)];
    let size = SHOT_SIZE.map(|edge| edge as i32);
    // A snapshot of `frame` with this thread's picture format at `format`,
    // in a renderer and context of its own so no target is reused.
    let matte = |frame: &frame::ModelGpuFrame, format: u32| {
        PICTURE_FORMAT.with(|held| held.set(format));
        let gl = std::sync::Arc::new(super::gl::headless_gl());
        let mut renderer = renderer::ModelGlRenderer::new(&gl).unwrap();
        let request = snapshot::SnapshotRequest::new(frame.clone(), size, Vec::new(), size.map(|edge| edge as f32), 1.0);
        let image = unsafe { renderer::draw_snapshot(&gl, &|_| None, &mut renderer, &request) }.expect("a snapshot");
        PICTURE_FORMAT.with(|held| held.set(glow::SRGB8_ALPHA8));
        image
    };
    let shot_with = |source: &TagSource, shot: &Shot, options: &ShotOptions, format: u32| {
        PICTURE_FORMAT.with(|held| held.set(format));
        let gl = std::sync::Arc::new(super::gl::headless_gl());
        let mut renderer = renderer::ModelGlRenderer::new(&gl).unwrap();
        let pixels = render(&gl, &mut renderer, source, shot, options).pixels;
        PICTURE_FORMAT.with(|held| held.set(glow::SRGB8_ALPHA8));
        pixels
    };
    let candidates: Vec<(String, String)> = match std::env::var("H3_PICTURE_FORMAT_TARGET") {
        Ok(spec) => {
            let (path, kind) = spec.split_once('|').expect("H3_PICTURE_FORMAT_TARGET is <path>|<kind>");
            vec![(path.to_owned(), kind.to_owned())]
        }
        Err(_) => PICTURE_FORMAT_CANDIDATES.iter().map(|(path, kind)| ((*path).to_owned(), (*kind).to_owned())).collect(),
    };
    let mut report = String::from("view,format_a,format_b,max_channel_delta,mean_channel_delta,pixels_differing\n");
    for (path, kind) in &candidates {
        for time in [1.5f32, 4.0] {
            let shot = Shot { model: path.clone(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.clone()) };
            let mut options = ShotOptions::new(GameId::Halo3Odst);
            options.time = time;
            let ShotFrame { frame, .. } = shot_frame(&source, &shot, &options);
            let screens = frame.preview.gen3.screen_effects.len();
            let [a, b] = formats.map(|(_, format)| matte(&frame, format));
            let fit = channel_delta(&a.rgba, &b.rgba);
            eprintln!("NOTE {path} at {time} s: {screens} screen effects; matte delta {fit:?}");
            if fit.2 == 0 {
                continue;
            }
            // The pair, a close-up pair, and a light-theme viewport pair.
            let name = path.rsplit('\\').next().unwrap_or(path);
            let save = |view: &str, format: &str, image: &snapshot::SnapshotImage| {
                image::RgbaImage::from_raw(image.width as u32, image.height as u32, image.rgba.clone())
                    .expect("a whole image")
                    .save(folder.join(format!("wp16_{name}_{view}_{format}.png")))
                    .expect("save the matte");
            };
            save("matte", formats[0].0, &a);
            save("matte", formats[1].0, &b);
            let _ = writeln!(report, "matte,{},{},{},{:.4},{}", formats[0].0, formats[1].0, fit.0, fit.1, fit.2);
            options.scale = Some(2.5);
            let ShotFrame { frame: close, .. } = shot_frame(&source, &shot, &options);
            let [c, d] = formats.map(|(_, format)| matte(&close, format));
            save("matte_closeup", formats[0].0, &c);
            save("matte_closeup", formats[1].0, &d);
            let near = channel_delta(&c.rgba, &d.rgba);
            let _ = writeln!(report, "matte_closeup,{},{},{},{:.4},{}", formats[0].0, formats[1].0, near.0, near.1, near.2);
            options.scale = None;
            options.light_theme = true;
            let [e, f] = formats.map(|(_, format)| shot_with(&source, &shot, &options, format));
            for (format, pixels) in [(formats[0].0, &e), (formats[1].0, &f)] {
                save_shot_png(&folder.join(format!("wp16_{name}_viewport_light_{format}.png")), pixels);
            }
            let light = channel_delta(&e, &f);
            let _ = writeln!(report, "viewport_light,{},{},{},{:.4},{}", formats[0].0, formats[1].0, light.0, light.1, light.2);
            let _ = writeln!(report, "# {path}.{kind} at {time} s, {screens} screen effects");
            std::fs::write(folder.join("wp16_picture_format_delta.csv"), &report).unwrap();
            eprint!("SUMMARY picture format, {path} at {time} s:\n{report}");
            return;
        }
    }
    panic!("no candidate's snapshot changed with the picture format: none ran the round trip ({candidates:?})");
}

/// The screen effect whose blurring definition `frame_cost_blur_space`
/// lays over its object: `flash`, horizontal and vertical blur 10. No Reach
/// object plays a blurring screen effect at rest (the four in the kit hang
/// off a damage transition, a health station and two cinematics).
#[cfg(target_os = "macos")]
const BLUR_SCREEN_EFFECT: &str =
    "fx\\fx_library\\explosions\\reach_test_explosion_large\\reach_test_explosion_large";

#[cfg(target_os = "macos")]
#[test]
#[ignore = "manual: set REACH_BLUR_SHOT and BLAM_TEST_HREK"]
fn frame_cost_blur_space() {
    use crate::app::model_preview::common::camera::preview_center_radius;
    use crate::app::model_preview::gen3::effects::screen::Gen3ScreenEffectAt;
    use crate::app::model_preview::gen3::pipeline::{BLUR_SPACE, Gen3BlurSpace};
    use super::shot::{SHOT_SIZE, Shot, ShotFrame, ShotOptions, paint_shot, save_shot_png, shot_frame};
    let Some(folder) = std::env::var_os("REACH_BLUR_SHOT").map(std::path::PathBuf::from) else {
        eprintln!("skipped: set REACH_BLUR_SHOT to a folder for the blur pair");
        return;
    };
    let Some(root) = kit_root(GameId::HaloReach) else {
        return;
    };
    std::fs::create_dir_all(&folder).unwrap();
    let source = super::kit::kit_source_at(&root, GameId::HaloReach);
    let spaces = [("light_before", Gen3BlurSpace::Light), ("encoded_after", Gen3BlurSpace::Encoded)];
    let size = SHOT_SIZE.map(|edge| edge as i32);
    let shot = Shot {
        model: "objects\\vehicles\\human\\warthog\\warthog".to_owned(),
        shaders: true,
        lights: true,
        yaw: 0.6,
        pitch: 0.25,
        kind: Some("vehicle".to_owned()),
    };
    // `shot`'s frame under the blur, which runs from 0 s for half a second.
    let blurred_frame = |options: &ShotOptions| {
        let ShotFrame { data, state, mut frame, rect } = shot_frame(&source, &shot, options);
        let (center, _) = preview_center_radius(&data.preview);
        let reader = load::TagReader::new(&source);
        let effect = Gen3ScreenEffectAt::blurring_at(&reader, BLUR_SCREEN_EFFECT, center)
            .expect("the screen effect's blurring definition");
        std::sync::Arc::make_mut(&mut frame.preview).gen3.screen_effects.push(effect);
        ShotFrame { data, state, frame, rect }
    };
    let matte = |frame: &frame::ModelGpuFrame, space: Gen3BlurSpace| {
        BLUR_SPACE.with(|held| held.set(Some(space)));
        let gl = std::sync::Arc::new(super::gl::headless_gl());
        let mut renderer = renderer::ModelGlRenderer::new(&gl).unwrap();
        let request = snapshot::SnapshotRequest::new(frame.clone(), size, Vec::new(), size.map(|edge| edge as f32), 1.0);
        let image = unsafe { renderer::draw_snapshot(&gl, &|_| None, &mut renderer, &request) }.expect("a snapshot");
        BLUR_SPACE.with(|held| held.set(None));
        image
    };
    let save = |view: &str, label: &str, image: &snapshot::SnapshotImage| {
        image::RgbaImage::from_raw(image.width as u32, image.height as u32, image.rgba.clone())
            .expect("a whole image")
            .save(folder.join(format!("blur_warthog_{view}_{label}.png")))
            .expect("save the matte");
    };
    let mut report = String::from("view,space_a,space_b,max_channel_delta,mean_channel_delta,pixels_differing\n");
    let mut options = ShotOptions::new(GameId::HaloReach);
    options.time = 0.2;
    for (view, scale) in [("matte", None), ("matte_closeup", Some(2.5))] {
        options.scale = scale;
        let ShotFrame { frame, .. } = blurred_frame(&options);
        let [a, b] = spaces.map(|(_, space)| matte(&frame, space));
        save(view, spaces[0].0, &a);
        save(view, spaces[1].0, &b);
        let delta = channel_delta(&a.rgba, &b.rgba);
        let _ = writeln!(report, "{view},{},{},{},{:.4},{}", spaces[0].0, spaces[1].0, delta.0, delta.1, delta.2);
        assert!(delta.2 > 0, "{view}: the blur space changed nothing; did the blur run?");
    }
    options.scale = None;
    options.light_theme = true;
    options.grid = true;
    let viewports = spaces.map(|(label, space)| {
        let ShotFrame { data, mut state, mut frame, rect } = blurred_frame(&options);
        BLUR_SPACE.with(|held| held.set(Some(space)));
        let gl = std::sync::Arc::new(super::gl::headless_gl());
        let mut renderer = renderer::ModelGlRenderer::new(&gl).unwrap();
        let pixels = paint_shot(&gl, &mut renderer, &options, &data, &mut state, &mut frame, rect).pixels;
        BLUR_SPACE.with(|held| held.set(None));
        save_shot_png(&folder.join(format!("blur_warthog_viewport_light_grid_{label}.png")), &pixels);
        pixels
    });
    let delta = channel_delta(&viewports[0], &viewports[1]);
    let _ = writeln!(report, "viewport_light_grid,{},{},{},{:.4},{}", spaces[0].0, spaces[1].0, delta.0, delta.1, delta.2);
    std::fs::write(folder.join("blur_space_delta.csv"), &report).unwrap();
    eprint!("SUMMARY blur space:\n{report}");
}
