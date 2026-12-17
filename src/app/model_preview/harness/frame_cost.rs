//! What a preview frame costs on the CPU, measured on real kit objects: the
//! PERF-01 preview scenario. Every test here is `#[ignore]`d and asserts no
//! time; each fails only when its scenario did not happen (a model that did
//! not load, a target that was not found, a drag that moved nothing). Run them
//! all with
//!
//! ```text
//! BLAM_TEST_H3EK=… BLAM_TEST_HREK=… BLAM_TEST_H4EK=… BLAM_TEST_H2EK=… BLAM_TEST_ODSTEK=… \
//!   BABOON_FRAME_COST_CSV=<file> \
//!   cargo test --release frame_cost -- --ignored --nocapture --test-threads=1
//! ```
//!
//! | Test | What it logs |
//! |---|---|
//! | [`frame_cost_cpu`] | Per frame and target: `build_frame` and `FeatureShown::of` alone, each as ms, allocations and the [`counters`](super::counters); frame 0 is the 6 s pre-roll. A CSV at `BABOON_FRAME_COST_CSV`. |
//! | [`frame_cost_pose_drag`] | The Chief's hand dragged along the gizmo's x arrow (an axis lock), limits on, through the viewport: per pointer event its ms and `pose::apply` calls. |
//! | [`frame_cost_h2_layer_passes`] | `resolve_h2_layer_passes` over every Halo 2 shader, each layer, timed per shader ([`timing_log`]). |
//!
//! Targets: the Halo 3 Chief, the Reach warthog, the Reach Spartan holding the
//! assault rifle in its rifle idle (Reach IK), and the Halo 4 `effect_scenery`
//! with the most particle systems, found by scanning the kit. Each is looked
//! up by name and its path printed; `BABOON_FRAME_COST_TAGS=game|path|extension[|clip[|weapon]],…`
//! replaces them (`game` one of `h2`, `h3`, `odst`, `reach`, `h4`).
//! `BABOON_FRAME_COST_FRAMES` sets how many frames each runs (300).

use crate::app::model_preview::*;
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
use crate::app::model_preview::animation::armature_node_matrices;
use crate::app::model_preview::animation::armature_node_positions;
use crate::app::model_preview::viewport::camera::PreviewCamera;
use crate::app::model_preview::load::PreviewLoadSettings;
use crate::app::model_preview::selection::default_variant_index;
use crate::app::model_preview::selection::reset_model_preview_selection;
use blam_sim::game::game_counters as counters;
use super::kit::{kit_root, tags_under, try_kit_preview_with};
use blam_sim::models::model_features::FeatureShown;
use crate::app::tests::counting_alloc::ALLOCATIONS;
use crate::core::game::GameId;
use eframe::egui;
use std::fmt::Write as _;
use std::time::{Duration, Instant};
use blam_sim::game::game_time::timing_log;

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
                let (systems, cheap) = (data.model.particles.len(), data.model.gen3.cheap_emitters.len());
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
const SECTIONS: [&str; 2] = ["build_frame", "feature_shown"];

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
/// frames at 60 a second from time 0: what the viewport builds on the CPU
/// every frame before any renderer draws.
fn step(data: &ModelPreviewData, state: &ModelPreviewState, frames: usize) -> Vec<[Cost; 2]> {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 760.0));
    (0..frames)
        .map(|at| {
            let time = at as f32 / 60.0;
            let (_, build) = measure(|| frame::build_frame(data, state, rect, time, [0.0; 3], &[]));
            let (_, shown) = measure(|| FeatureShown::of(&data.model, &state.region_selections));
            [build, shown]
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
            data.model.batches.len(),
            data.model.nodes.len(),
            data.model.particles.len(),
            data.model.gen3.cheap_emitters.len(),
            data.model.gen3.strips.len(),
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
    let hand = right_hand(&data.model.nodes);
    state.pose.on = true;
    state.pose.limits = true;
    eprintln!(
        "NOTE pose drag on {}: {} nodes, {} joint limits, joint {hand} {:?}",
        target.label(),
        data.model.nodes.len(),
        data.model.joint_limits.len(),
        data.model.nodes[hand].name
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

#[test]
#[ignore = "manual: BLAM_TEST_H2EK and BABOON_TIMING_LOG=1"]
fn frame_cost_h2_layer_passes() {
    use blam_sim::render::render_layers_dx9::Dx9Layer;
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
            match blam_sim::render_methods::render_method_definitions_halo2::passes::resolve_h2_layer_passes(&shader, read, layer.tag_name(), layer.implementation()) {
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
