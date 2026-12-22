//! The viewport driven headless: pose mode's selection, gizmos and drags,
//! and the joint names it paints, through [`draw_model_viewport`] as the
//! panel draws it.

use crate::app::model_preview::pose::GizmoMode;
use crate::app::model_preview::data::ModelPreviewData;
use blam_sim::models::models::LoadedRenderModel;
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
use crate::app::model_preview::data::model_preview_data;
use crate::app::model_preview::state::ModelPreviewState;
use crate::app::model_preview::viewport::camera::PreviewCamera;
use crate::app::model_preview::animation::armature_node_positions;
use super::draw_model_viewport;
use eframe::egui;
use eframe::egui::Vec2;

#[test]
fn scrolling_camo_keeps_static_h4_family_previews_redrawing() {
    use crate::app::model_preview::{harness::kit::kit_source, load::TagReader};
    use crate::core::game::GameId;
    use blam_render::render::render::RenderMode;
    use blam_sim::render::render_active_camo_halo4::H4Camo;
    use std::sync::Arc;

    let Some(source) = kit_source(GameId::Halo4) else { return };
    let reader = TagReader::new(&source);
    let camo = H4Camo::read(&reader).expect("globals' active camo");
    let data = bent_arm(UNTURNED);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64.0, 64.0));
    let mut frame = super::build_frame(&data, &ModelPreviewState::default(), rect, 0.0, [0.0; 3], &[]);
    frame.active_camo = true;
    frame.game_shaders = true;
    frame.render_mode = RenderMode::Textured;
    frame.textures = Some(Arc::new(Vec::new()));
    Arc::make_mut(&mut frame.preview).h4.camo = Some(Arc::new(camo));
    assert!(!frame.moves(), "the object has no other animation");
    for game in [GameId::Halo4, GameId::Halo2Amp] {
        Arc::make_mut(&mut frame.preview).game = Some(game);
        assert!(super::has_scrolling_camo(&frame), "{game:?}");
    }

    frame.active_camo = false;
    assert!(!super::has_scrolling_camo(&frame));
    frame.active_camo = true;
    frame.game_shaders = false;
    assert!(!super::has_scrolling_camo(&frame));
    frame.game_shaders = true;
    frame.render_mode = RenderMode::Solid;
    assert!(!super::has_scrolling_camo(&frame));
    frame.render_mode = RenderMode::Textured;
    let textures = frame.textures.take();
    assert!(!super::has_scrolling_camo(&frame));
    frame.textures = textures;
    Arc::make_mut(&mut frame.preview).game = Some(GameId::HaloReach);
    assert!(!super::has_scrolling_camo(&frame));
    let preview = Arc::make_mut(&mut frame.preview);
    preview.game = Some(GameId::Halo4);
    Arc::get_mut(preview.h4.camo.as_mut().unwrap()).unwrap().texture = None;
    assert!(!super::has_scrolling_camo(&frame));
}

/// A bent arm: a root, an elbow up and out, a hand back down level, the
/// hand turned by `hand_rotation` (x, y, z, w) at bind.
fn bent_arm(hand_rotation: [f32; 4]) -> ModelPreviewData {
    let worlds = [[0.0, 0.0, 0.0], [0.4, 0.0, 0.3], [0.8, 0.0, 0.0]];
    let parents = [-1_i16, 0, 1];
    skeleton(&worlds, &parents, |index| if index == 2 { hand_rotation } else { [0.0, 0.0, 0.0, 1.0] })
}

/// No turn: (x, y, z, w).
const UNTURNED: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// Two arms off one root: shoulders, elbows and hands at 1-3 and 4-6, the
/// hands at the arms' ends.
fn two_arms() -> ModelPreviewData {
    let worlds = [
        [0.0, 0.0, 0.0],
        [0.0, 0.2, 0.5],
        [0.25, 0.45, 0.5],
        [0.0, 0.7, 0.5],
        [0.0, -0.2, 0.5],
        [0.25, -0.45, 0.5],
        [0.0, -0.7, 0.5],
    ];
    skeleton(&worlds, &[-1, 0, 1, 2, 0, 4, 5], |_| UNTURNED)
}

/// Nodes at `worlds` under `parents`, each bound by `rotation` of its index,
/// in a model a unit each way about the origin.
fn skeleton(worlds: &[[f32; 3]], parents: &[i16], rotation: impl Fn(usize) -> [f32; 4]) -> ModelPreviewData {
    let nodes = (0..worlds.len())
        .map(|index| {
            let parent = usize::try_from(parents[index]).map_or([0.0; 3], |parent| worlds[parent]);
            RenderModelPreviewNode {
                name: format!("node {index}"),
                parent: parents[index],
                bind_rotation: rotation(index),
                bind_translation: std::array::from_fn(|axis| worlds[index][axis] - parent[axis]),
                inverse_bind: [
                    [1.0, 0.0, 0.0, -worlds[index][0]],
                    [0.0, 1.0, 0.0, -worlds[index][1]],
                    [0.0, 0.0, 1.0, -worlds[index][2]],
                ],
            }
        })
        .collect();
    let preview = LoadedRenderModel {
        nodes,
        bounds_min: [-1.0; 3],
        bounds_max: [1.0; 3],
        ..Default::default()
    };
    model_preview_data("test".into(), "test".into(), preview, vec![])
}

/// A 400 by 300 viewport in a 500 by 400 screen, a sixtieth of a second a
/// pass.
struct ViewportHarness {
    context: egui::Context,
    data: ModelPreviewData,
    time: f64,
    rect: egui::Rect,
    /// Each pass opens and closes a wheel gesture, as the app's does.
    wheel_gestures: bool,
}

impl ViewportHarness {
    fn new(data: ModelPreviewData) -> Self {
        Self { context: egui::Context::default(), data, time: 0.0, rect: egui::Rect::NOTHING, wheel_gestures: false }
    }

    /// One pass with `events`.
    fn frame(&mut self, state: &mut ModelPreviewState, events: Vec<egui::Event>) -> egui::FullOutput {
        self.time += 1.0 / 60.0;
        let (data, rect, wheel_gestures) = (&self.data, &mut self.rect, self.wheel_gestures);
        crate::app::run_ui_test(
            &self.context,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(500.0, 400.0))),
                time: Some(self.time),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                if wheel_gestures {
                    crate::app::ui_kit::wheel::begin_wheel_gesture(ui.ctx());
                }
                egui::CentralPanel::default().show(ui, |ui| {
                    *rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(400.0, 300.0));
                    draw_model_viewport(ui, data, state, rect.size());
                });
                if wheel_gestures {
                    crate::app::ui_kit::wheel::end_wheel_gesture(ui.ctx());
                }
            },
        )
    }

    /// One pass with `modifiers` held: a `ModifiersChanged` before `events`.
    fn frame_held(
        &mut self,
        state: &mut ModelPreviewState,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> egui::FullOutput {
        let events = std::iter::once(egui::Event::ModifiersChanged(modifiers)).chain(events).collect();
        self.frame(state, events)
    }

    /// Two passes, so the viewport has its rect and camera.
    fn settle(&mut self, state: &mut ModelPreviewState) {
        self.frame(state, vec![]);
        self.frame(state, vec![]);
    }

    /// The pointer slid from `from` onto `to` over four passes, as a pointer
    /// comes (`egui-headless-test-pointer`).
    fn slide(&mut self, state: &mut ModelPreviewState, from: egui::Pos2, to: egui::Pos2) {
        for step in 1..=4 {
            self.frame(state, vec![egui::Event::PointerMoved(from + (to - from) * (step as f32 / 4.0))]);
        }
    }

    /// [`Self::slide`] with `modifiers` held.
    fn slide_held(&mut self, state: &mut ModelPreviewState, from: egui::Pos2, to: egui::Pos2, modifiers: egui::Modifiers) {
        for step in 1..=4 {
            let at = from + (to - from) * (step as f32 / 4.0);
            self.frame_held(state, vec![egui::Event::PointerMoved(at)], modifiers);
        }
    }

    /// The primary button pressed or let go at `pos`, in its own pass.
    fn button(&mut self, state: &mut ModelPreviewState, pos: egui::Pos2, pressed: bool) -> egui::FullOutput {
        self.frame(state, vec![button(pos, pressed, egui::Modifiers::NONE)])
    }

    /// A press and a release at `pos`, a pass each.
    fn click(&mut self, state: &mut ModelPreviewState, pos: egui::Pos2) {
        self.button(state, pos, true);
        self.button(state, pos, false);
    }

    /// [`Self::click`] with `modifiers` held.
    fn click_held(&mut self, state: &mut ModelPreviewState, pos: egui::Pos2, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            self.frame_held(state, vec![button(pos, pressed, modifiers)], modifiers);
        }
    }

    fn camera(&self, state: &ModelPreviewState) -> PreviewCamera {
        PreviewCamera::new(&self.data, state, self.rect)
    }

    fn positions(&self, state: &ModelPreviewState) -> Vec<[f32; 3]> {
        armature_node_positions(&self.data, state)
    }
}

fn button(pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers }
}

/// Whether `output` painted a text `test` holds for.
fn painted(output: &egui::FullOutput, test: impl Fn(&str) -> bool) -> bool {
    crate::app::painted_texts(output).iter().any(|(text, _)| test(text))
}

/// Pose mode's gizmo, driven through the viewport: a click on a joint
/// selects it; a drag that starts on its x arrow moves it along x alone,
/// though the pointer strays across the arrow too; a click on empty space
/// deselects it.
#[test]
fn a_drag_on_the_gizmos_x_arrow_moves_the_joint_along_x_alone() {
    let mut harness = ViewportHarness::new(bent_arm(UNTURNED));
    let mut state = ModelPreviewState::default();
    state.pose.on = true;
    harness.settle(&mut state);
    let (rect, camera) = (harness.rect, harness.camera(&state));
    let hand = harness.positions(&state)[2];
    let at = camera.project(hand).pos;
    harness.slide(&mut state, rect.center(), at);
    harness.click(&mut state, at);
    assert_eq!(state.pose.selected, Some(2), "a click selects the joint");
    // Along the x arrow, most of the way out.
    let length = 70.0 / camera.points_per_unit(hand);
    let arrow = camera.project([hand[0] + length * 0.7, hand[1], hand[2]]).pos;
    let along = (arrow - at).normalized();
    let across = Vec2::new(-along.y, along.x);
    harness.slide(&mut state, at, arrow);
    harness.button(&mut state, arrow, true);
    let to = arrow + along * 25.0 + across * 20.0;
    harness.slide(&mut state, arrow, to);
    harness.button(&mut state, to, false);
    let moved = harness.positions(&state)[2];
    assert!((moved[0] - hand[0]).abs() > 0.01, "moved along x: {moved:?}");
    assert!((moved[1] - hand[1]).abs() < 1e-3 && (moved[2] - hand[2]).abs() < 1e-3, "y and z held: {hand:?} → {moved:?}");
    // A click on empty space lets the joint go.
    let empty = rect.min + Vec2::new(12.0, 12.0);
    harness.slide(&mut state, to, empty);
    harness.click(&mut state, empty);
    assert_eq!(state.pose.selected, None, "a click on empty space deselects");
}

/// Pose mode's gizmo in the joint's own axes, driven through the viewport:
/// the hand turned a quarter about up, its x runs along the model's y, and
/// with Local on a drag on its x arrow moves it along the model's y alone.
#[test]
fn with_local_axes_the_x_arrow_runs_along_the_joints_own_x() {
    let quarter_about_z = [0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];
    let mut harness = ViewportHarness::new(bent_arm(quarter_about_z));
    let mut state = ModelPreviewState::default();
    state.pose.on = true;
    state.pose.local = true;
    // Turned a quarter round, so the model's y lies across the screen
    // rather than into it.
    state.yaw = std::f32::consts::FRAC_PI_2;
    state.pitch = 0.3;
    harness.settle(&mut state);
    let (rect, camera) = (harness.rect, harness.camera(&state));
    let hand = harness.positions(&state)[2];
    let at = camera.project(hand).pos;
    harness.slide(&mut state, rect.center(), at);
    harness.click(&mut state, at);
    assert_eq!(state.pose.selected, Some(2), "a click selects the joint");
    // Along the x arrow, most of the way out: the model's y, as turned.
    let length = 70.0 / camera.points_per_unit(hand);
    let arrow = camera.project([hand[0], hand[1] + length * 0.7, hand[2]]).pos;
    let along = (arrow - at).normalized();
    let across = Vec2::new(-along.y, along.x);
    harness.slide(&mut state, at, arrow);
    harness.button(&mut state, arrow, true);
    // Short of the arm's full reach, where the hand keeps to the line.
    let to = arrow + along * 6.0 + across * 20.0;
    harness.slide(&mut state, arrow, to);
    harness.button(&mut state, to, false);
    let moved = harness.positions(&state)[2];
    assert!((moved[1] - hand[1]).abs() > 0.01, "moved along the model's y: {moved:?}");
    assert!((moved[0] - hand[0]).abs() < 1e-3 && (moved[2] - hand[2]).abs() < 1e-3, "x and z held: {hand:?} → {moved:?}");
    // Moved by the pointer's run past where it took the arrow, 6 points of
    // the arrow's 70: not jumped to the pointer, 0.7 of an arrow out.
    let run = (moved[1] - hand[1]).abs() / length;
    assert!(run < 0.2, "kept behind the pointer as taken, not jumped to it: {run} of an arrow");
}

/// Pose mode's rotate gizmo, driven through the viewport: with the elbow
/// selected, a drag along its z ring the way the ring runs turns the hand
/// about z that way round, the elbow staying put and the hand's height kept.
#[test]
fn a_drag_round_the_gizmos_z_ring_turns_the_joint_about_z() {
    let mut harness = ViewportHarness::new(bent_arm(UNTURNED));
    let mut state = ModelPreviewState::default();
    state.pose.on = true;
    state.pose.gizmo = GizmoMode::Rotate;
    state.pitch = 1.2;
    state.pose.follow(&harness.data.model.nodes);
    state.pose.selected = Some(1);
    harness.settle(&mut state);
    let (rect, camera) = (harness.rect, harness.camera(&state));
    let before = harness.positions(&state);
    let elbow = before[1];
    let radius = 60.0 / camera.points_per_unit(elbow);
    let on_ring = |t: f32| camera.project([elbow[0] + radius * t.cos(), elbow[1] + radius * t.sin(), elbow[2]]).pos;
    let (t, step) = (3.8_f32, 0.05_f32);
    let start = on_ring(t);
    let way = (on_ring(t + step) - on_ring(t - step)).normalized();
    let to = start + way * 30.0;
    harness.slide(&mut state, rect.center(), start);
    harness.button(&mut state, start, true);
    harness.slide(&mut state, start, to);
    harness.button(&mut state, to, false);
    let after = harness.positions(&state);
    let around = |hand: [f32; 3]| (hand[1] - elbow[1]).atan2(hand[0] - elbow[0]);
    assert!((0..3).all(|axis| (after[1][axis] - elbow[axis]).abs() < 1e-4), "the elbow stays");
    assert!((after[2][2] - before[2][2]).abs() < 1e-4, "the hand keeps its height");
    let turned = around(after[2]) - around(before[2]);
    assert!(turned > 0.1, "turned about z the way the ring runs: {turned}");
}

/// Pose mode's scale gizmo, driven through the viewport: with the elbow
/// selected, a drag taking its circle out to twice as far from the joint
/// doubles the elbow's scale, and the forearm with it, the elbow staying put.
#[test]
fn a_drag_outward_on_the_scale_circle_grows_the_joint() {
    let mut harness = ViewportHarness::new(bent_arm(UNTURNED));
    let mut state = ModelPreviewState::default();
    state.pose.on = true;
    state.pose.gizmo = GizmoMode::Scale;
    state.pose.follow(&harness.data.model.nodes);
    state.pose.selected = Some(1);
    harness.settle(&mut state);
    let (rect, camera) = (harness.rect, harness.camera(&state));
    let before = harness.positions(&state);
    let elbow = before[1];
    let centre = camera.project(elbow).pos;
    let start = centre + Vec2::new(45.0, 0.0);
    let to = centre + Vec2::new(90.0, 0.0);
    harness.slide(&mut state, rect.center(), start);
    harness.button(&mut state, start, true);
    harness.slide(&mut state, start, to);
    harness.button(&mut state, to, false);
    let after = harness.positions(&state);
    let forearm = |positions: &[[f32; 3]]| (0..3).map(|axis| (positions[2][axis] - positions[1][axis]).powi(2)).sum::<f32>().sqrt();
    assert!((0..3).all(|axis| (after[1][axis] - elbow[axis]).abs() < 1e-4), "the elbow stays");
    assert!((state.pose.scale_of(1) - 2.0).abs() < 0.05, "scaled by 2: {}", state.pose.scale_of(1));
    let grown = forearm(&after) / forearm(&before);
    assert!((grown - state.pose.scale_of(1)).abs() < 1e-3, "the forearm grows with it: {grown}");
    assert_eq!(state.pose.selected, Some(1), "the press on the circle keeps the joint selected");
}

/// Selecting several joints, driven through the viewport: a click on one
/// hand and a Shift+click on the other select both, the second active; a
/// drag up its z arrow raises both hands alike, each through its own arm.
/// A Shift+double-click on a shoulder selects it and its arm below.
#[test]
fn shift_click_selects_both_hands_and_the_arrow_moves_them_together() {
    let mut harness = ViewportHarness::new(two_arms());
    let mut state = ModelPreviewState::default();
    state.pose.on = true;
    let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
    harness.frame_held(&mut state, vec![], none);
    harness.frame_held(&mut state, vec![], none);
    let (rect, camera) = (harness.rect, harness.camera(&state));
    let before = harness.positions(&state);
    let (left, right) = (camera.project(before[3]).pos, camera.project(before[6]).pos);
    harness.slide_held(&mut state, rect.center(), left, none);
    harness.click_held(&mut state, left, none);
    harness.time += 1.0;
    harness.slide_held(&mut state, left, right, shift);
    harness.click_held(&mut state, right, shift);
    assert_eq!((state.pose.selected, state.pose.joints()), (Some(6), vec![3, 6]), "both hands, the right active");
    harness.time += 1.0;
    let length = 70.0 / camera.points_per_unit(before[6]);
    let arrow = camera.project([before[6][0], before[6][1], before[6][2] + length * 0.7]).pos;
    let along = (arrow - right).normalized();
    harness.slide_held(&mut state, right, arrow, none);
    harness.frame_held(&mut state, vec![button(arrow, true, none)], none);
    let to = arrow + along * 20.0;
    harness.slide_held(&mut state, arrow, to, none);
    harness.frame_held(&mut state, vec![button(to, false, none)], none);
    let after = harness.positions(&state);
    let risen = |hand: usize| after[hand][2] - before[hand][2];
    assert!(risen(6) > 0.01, "the right hand rose: {}", risen(6));
    assert!((after[6][0] - before[6][0]).abs() < 1e-3 && (after[6][1] - before[6][1]).abs() < 1e-3, "along z alone");
    assert!((risen(3) - risen(6)).abs() < 1e-3, "the left hand rose alike: {} and {}", risen(3), risen(6));
    assert!((0..3).all(|axis| (after[0][axis] - before[0][axis]).abs() < 1e-5), "the root stays");
    harness.time += 1.0;
    let shoulder = camera.project(after[1]).pos;
    harness.slide_held(&mut state, to, shoulder, shift);
    for _ in 0..2 {
        harness.click_held(&mut state, shoulder, shift);
    }
    assert_eq!(state.pose.selected, Some(1));
    assert_eq!(state.pose.joints(), vec![1, 2, 3, 6], "the shoulder and its arm, added to the hands");
    assert!(state.pose.pins.is_empty(), "with Shift, a double-click pins nothing");
}

/// A joint under the pointer is named while the view is still, not while
/// the camera moves (here zooming in on it, which keeps it under the
/// pointer), and named again once the camera has settled.
#[test]
fn a_joints_name_waits_for_the_camera_to_settle() {
    let mut harness = ViewportHarness::new(bent_arm(UNTURNED));
    harness.wheel_gestures = true;
    let mut state = ModelPreviewState { show_armature: true, ..Default::default() };
    let named = |output: &egui::FullOutput| painted(output, |text| text == "node 2");
    harness.settle(&mut state);
    let rect = harness.rect;
    let hand = harness.camera(&state).project(harness.positions(&state)[2]).pos;
    harness.slide(&mut state, rect.center(), hand);
    assert!(named(&harness.frame(&mut state, vec![])), "still, the joint under the pointer is named");
    let wheel = egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 20.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    };
    let scale = state.scale;
    let zooming = named(&harness.frame(&mut state, vec![wheel.clone()]));
    assert!(state.scale > scale, "the wheel zoomed: {scale} → {}", state.scale);
    assert!(!zooming, "zooming, it is not");
    assert!(!named(&harness.frame(&mut state, vec![])), "nor between a zoom's wheel ticks");
    assert!(!named(&harness.frame(&mut state, vec![wheel])));
    harness.time += 0.5;
    assert!(named(&harness.frame(&mut state, vec![])), "settled, it is named again");
}

/// During a drag, `[` takes a node from the chain and `]` adds one back,
/// for a trackpad with no wheel, up to the most above the joint; nothing is
/// labelled while the joint is dragged.
#[test]
fn brackets_change_how_many_joints_follow_a_drag_and_no_label_shows() {
    let mut harness = ViewportHarness::new(bent_arm(UNTURNED));
    let mut state = ModelPreviewState::default();
    state.pose.on = true;
    state.show_armature = true;
    let labelled = |output: &egui::FullOutput| painted(output, |text| text.starts_with("node"));
    let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    harness.settle(&mut state);
    let rect = harness.rect;
    let hand = harness.camera(&state).project(harness.positions(&state)[2]).pos;
    harness.slide(&mut state, rect.center(), hand);
    assert!(labelled(&harness.frame(&mut state, vec![])), "hovered, the hand is named");
    harness.button(&mut state, hand, true);
    let mut at = hand;
    for _ in 0..3 {
        at += Vec2::new(0.0, -3.0);
        harness.frame(&mut state, vec![egui::Event::PointerMoved(at)]);
    }
    assert!(state.pose.dragging.is_some(), "the hand is dragged");
    at += Vec2::new(0.0, -3.0);
    assert!(!labelled(&harness.frame(&mut state, vec![egui::Event::PointerMoved(at)])), "dragged, nothing is labelled");
    assert_eq!(state.pose.chain, 2);
    at += Vec2::new(0.0, -3.0);
    harness.frame(&mut state, vec![egui::Event::PointerMoved(at), key(egui::Key::OpenBracket)]);
    assert_eq!(state.pose.chain, 1, "[ takes one");
    at += Vec2::new(0.0, -3.0);
    harness.frame(&mut state, vec![egui::Event::PointerMoved(at), key(egui::Key::CloseBracket)]);
    at += Vec2::new(0.0, -3.0);
    harness.frame(&mut state, vec![egui::Event::PointerMoved(at), key(egui::Key::CloseBracket)]);
    assert_eq!(state.pose.chain, 2, "] adds one back, no more than the two above the hand");
    harness.button(&mut state, at, false);
}

/// Posing with the Armature toggle off, the joints are hidden and name
/// nothing, but a press still takes one.
#[test]
fn posing_with_the_armature_hidden_still_takes_a_joint() {
    let mut harness = ViewportHarness::new(bent_arm(UNTURNED));
    let mut state = ModelPreviewState::default();
    state.pose.on = true;
    state.show_armature = false;
    let labelled = |output: &egui::FullOutput| painted(output, |text| text.starts_with("node"));
    harness.settle(&mut state);
    let rect = harness.rect;
    let hand = harness.camera(&state).project(harness.positions(&state)[2]).pos;
    harness.slide(&mut state, rect.center(), hand);
    assert!(!labelled(&harness.frame(&mut state, vec![])), "hidden joints name nothing");
    harness.click(&mut state, hand);
    harness.frame(&mut state, vec![]);
    assert_eq!(state.pose.selected, Some(2));
}

/// Under wgpu the viewport's failure names the adapter and backend it
/// failed on, as GL's named what crashed; with no host to name (the
/// control) it says the failure alone.
#[test]
fn the_wgpu_failure_names_the_adapter() {
    let on = super::wgpu_failure_note("2 pipelines failed; bad", Some("Apple M5 (Metal, IntegratedGpu)"));
    assert_eq!(on, "The new renderer could not draw this on Apple M5 (Metal, IntegratedGpu): 2 pipelines failed; bad");
    let bare = super::wgpu_failure_note("2 pipelines failed; bad", None);
    assert_eq!(bare, "The new renderer could not draw this: 2 pipelines failed; bad");
    assert_ne!(on, bare);
}
