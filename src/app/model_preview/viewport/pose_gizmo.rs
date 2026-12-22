//! The object pose tool: joint selection, pins and drags using the shared handles.

use blam_render::main::preview_load::LoadedPreview;
use blam_sim::animations::animation_pose::PosedSkeleton;
use blam_sim::animations::animation_pose_solver::JointLimit;
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
use blam_sim::objects::object_definitions::ObjectRole;
use blam_sim::objects::object_placement::ObjectIndex;
use blam_tags::math::matrix_math::{IDENTITY_TRANSFORM, affine_inverse, transform_point, transform_vector};
use blam_tags::math::real_math::{dot, minus, plus_scaled, unit_or_unchanged};
use eframe::egui::{self, Pos2, Response, Ui};

use crate::app::model_preview::next::host::input::gestures::FrameInput;
use crate::app::model_preview::next::host::view::Eye;
use crate::app::model_preview::pose::{GizmoMode, PoseEdit, PoseGrab, PoseMove, earlier_parent};
use crate::app::model_preview::state::ModelPreviewState;

use super::handles::{self, Handle, HandleDrag, HandleFrame, HandleMove, JOINT};

pub(super) const ROOT: ObjectIndex = ObjectIndex(0);
const PRIMARY: egui::PointerButton = egui::PointerButton::Primary;
const PICK_DISTANCE: f32 = 8.0;

pub(in crate::app::model_preview) fn deepest_chain(nodes: &[RenderModelPreviewNode]) -> usize {
    let mut depths = Vec::with_capacity(nodes.len());
    let mut most = 0;
    for (joint, node) in nodes.iter().enumerate() {
        let depth = earlier_parent(node, joint).map_or(0, |parent| depths[parent] + 1);
        most = most.max(depth);
        depths.push(depth);
    }
    most
}

pub(super) fn nodes_of(loaded: &LoadedPreview) -> &[RenderModelPreviewNode] {
    let Some(object) = &loaded.object else { return &[] };
    let nodes = object.objects.model_of(ROOT).map_or(&[][..], |model| &model.nodes[..]);
    if nodes.is_empty() {
        object.mesh.as_ref().map_or(&[], |mesh| &mesh.nodes)
    } else {
        nodes
    }
}

fn limits_of(loaded: &LoadedPreview) -> &[JointLimit] {
    let Some(object) = &loaded.object else { return &[] };
    if let Some(definition) = object.objects.definition_of(ROOT)
        && let ObjectRole::Unit(unit) = &definition.role
        && !unit.limits.is_empty()
    {
        return &unit.limits;
    }
    object.helpers.get().map_or(&[], |helpers| helpers.joint_limits.as_slice())
}

fn transform(loaded: &LoadedPreview) -> [f32; 12] {
    if loaded.world.objects.is_empty() { IDENTITY_TRANSFORM } else { loaded.world.objects.row(ROOT).transform }
}

fn place(posed: &PosedSkeleton, joint: usize) -> Option<[f32; 3]> {
    posed.worlds.get(joint).map(|world| [world[9], world[10], world[11]])
}

fn frame(pose: &PoseEdit, posed: &PosedSkeleton, world: &[f32; 12]) -> Option<HandleFrame> {
    let at = transform_point(world, place(posed, pose.selected?)?);
    let shown = match pose.gizmo {
        GizmoMode::Move => (0..3).fold(0, |bits, axis| bits | HandleFrame::bit(Handle::Axis(axis)) | HandleFrame::bit(Handle::Plane(axis))),
        GizmoMode::Rotate => (0..3).fold(0, |bits, axis| bits | HandleFrame::bit(Handle::Ring(axis))),
        GizmoMode::Scale => HandleFrame::bit(Handle::Scale),
    };
    let axes = pose.gizmo_axes(posed).map(|axis| unit_or_unchanged(transform_vector(world, axis)));
    Some(HandleFrame { at, axes, shown })
}

fn joint_under(eye: &Eye<'_>, posed: &PosedSkeleton, world: &[f32; 12], pointer: Pos2) -> Option<usize> {
    posed.worlds.iter().enumerate().filter_map(|(joint, matrix)| {
        let at = transform_point(world, [matrix[9], matrix[10], matrix[11]]);
        let distance = eye.project(at)?.distance(pointer);
        (distance <= PICK_DISTANCE).then_some((joint, distance))
    }).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(joint, _)| joint)
}

/// True when the pose tool consumed the gesture. Camera input still runs on
/// empty space and on buttons the pose tool doesn't use.
pub(in crate::app::model_preview) fn pose_input(
    ui: &Ui, response: &Response, eye: &Eye<'_>, loaded: &LoadedPreview, state: &mut ModelPreviewState,
) -> bool {
    state.inspect.observe(ui, response, eye, state.pose.on);
    let pose = &mut state.pose;
    if !pose.on {
        pose.release();
        return false;
    }
    if pose.dragging.is_some() && (response.drag_stopped_by(PRIMARY) || !ui.input(|input| input.pointer.primary_down())) {
        pose.release();
        return response.drag_stopped_by(PRIMARY);
    }
    let pressed = response.drag_started_by(PRIMARY);
    let clicked = response.clicked_by(PRIMARY);
    let dragging = response.dragged_by(PRIMARY) && pose.dragging.is_some();
    if !pressed && !clicked && !dragging {
        return false;
    }
    let posed = pose.posed();
    let world = transform(loaded);
    let stand = frame(pose, &posed, &world);
    let (pointer, shift, alt) = ui.input(|input| {
        let pointer = if pressed { input.pointer.press_origin() } else { input.pointer.interact_pos() };
        (pointer, input.modifiers.shift, input.modifiers.alt)
    });
    if let Some(pointer) = pointer.filter(|_| pressed || clicked) {
        let handle = stand.as_ref().filter(|_| !alt).and_then(|stand| handles::pick(eye, stand, &JOINT, pointer));
        let joint = joint_under(eye, &posed, &world, pointer);
        if pressed {
            let grabbed = match (pose.selected, stand.as_ref(), handle) {
                (Some(joint), Some(stand), Some(handle)) => HandleDrag::begin(eye, stand, handle, pointer)
                    .map(|drag| (joint, PoseGrab::Handle(handle, drag))),
                _ => joint.map(|joint| (joint, if alt { PoseGrab::Twist } else { PoseGrab::Joint })),
            };
            if let Some((joint, by)) = grabbed {
                pose.press(joint, by);
            }
        } else if response.double_clicked_by(PRIMARY) && let Some(joint) = joint {
            if shift {
                pose.select_below(joint);
            } else if let Some(at) = place(&posed, joint) {
                pose.toggle_pin(joint, at);
                pose.select_only(Some(joint));
            }
        } else if handle.is_none() {
            match (joint, shift) {
                (Some(joint), true) => pose.toggle_selected(joint),
                (None, true) => {}
                (joint, false) => pose.select_only(joint),
            }
        }
    }
    let Some(drag) = pose.dragging.as_mut().filter(|_| response.dragged_by(PRIMARY)) else { return clicked };
    let moving = matches!(drag.by, PoseGrab::Joint | PoseGrab::Handle(Handle::Center | Handle::Axis(_) | Handle::Plane(_), _));
    let inverse = affine_inverse(&world);
    let movement = match &mut drag.by {
        PoseGrab::Handle(_, handle) => ui.input(|input| input.pointer.interact_pos()).map(|pointer| {
            PoseMove::Handle(match handle.to(eye, pointer) {
                HandleMove::Translate(by) => HandleMove::Translate(transform_vector(&inverse, by)),
                HandleMove::Rotate { axis, angle } => HandleMove::Rotate { axis: unit_or_unchanged(transform_vector(&inverse, axis)), angle },
                scale @ HandleMove::Scale(_) => scale,
            })
        }),
        PoseGrab::Twist => Some(PoseMove::Twist(ui.input(|input| input.pointer.delta().x) * 0.01)),
        PoseGrab::Joint => ui.input(|input| input.pointer.interact_pos()).and_then(|pointer| {
            let at = transform_point(&world, place(&posed, drag.joint)?);
            let (from, along) = eye.ray(pointer);
            let normal = eye.view.forward;
            let across = dot(along, normal);
            if across.abs() <= 1e-4 { return None }
            let distance = dot(minus(at, from), normal) / across;
            (distance > 0.0).then(|| PoseMove::To(transform_point(&inverse, plus_scaled(from, along, distance))))
        }),
    };
    if moving {
        let longest = deepest_chain(nodes_of(loaded));
        let (wheel, longer, shorter) = ui.ctx().input_mut(|input| {
            let wheel = input.events.iter().find_map(|event| match event {
                egui::Event::MouseWheel { delta, .. } if delta.y != 0.0 => Some(delta.y > 0.0),
                _ => None,
            });
            if wheel.is_some() {
                FrameInput::consume_scroll(input);
            }
            (wheel, input.consume_key(egui::Modifiers::NONE, egui::Key::CloseBracket), input.consume_key(egui::Modifiers::NONE, egui::Key::OpenBracket))
        });
        for more in [wheel, longer.then_some(true), shorter.then_some(false)].into_iter().flatten() {
            pose.step_chain(more, longest);
        }
    }
    if let Some(movement) = movement {
        pose.drag(movement, limits_of(loaded));
        ui.ctx().request_repaint();
    }
    true
}

pub(in crate::app::model_preview) fn draw_pose_handles(
    ui: &Ui, response: &Response, eye: &Eye<'_>, loaded: &LoadedPreview, state: &ModelPreviewState,
) {
    let pose = &state.pose;
    if !pose.on || matches!(pose.dragging.as_ref().map(|drag| &drag.by), Some(PoseGrab::Twist)) {
        return;
    }
    let hovered = response.hover_pos();
    let posed = pose.posed();
    let Some(stand) = frame(pose, &posed, &transform(loaded)) else { return };
    let locked = pose.dragging.as_ref().and_then(|drag| match &drag.by {
        PoseGrab::Handle(handle, _) => Some(*handle),
        PoseGrab::Joint | PoseGrab::Twist => None,
    });
    let hot = locked.or_else(|| hovered.and_then(|pointer| handles::pick(eye, &stand, &JOINT, pointer)));
    handles::draw(&ui.painter_at(eye.pane.rect), eye, &stand, &JOINT, hot, locked);
}
