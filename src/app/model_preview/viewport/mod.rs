//! The egui widget over the GL picture: input, the camera it moves, and the
//! overlays drawn on top (error reports, markers, the armature, the
//! bounding sphere). Under wgpu the picture is the new renderer's
//! (`next::host::object_view`), and the overlays draw over it the same.

use crate::app::ui_kit::style::foundation_input_edge;
use crate::app::{
    model_preview::{common::camera::{MAX_PREVIEW_SCALE, PreviewCamera, min_preview_scale, preview_center_radius, unrotate_view_vector}, data::ModelPreviewData, state::ModelPreviewState, animation::{armature_node_matrices, armature_node_positions, pose_beneath}, frame::{build_frame, preview_clock}, renderer::{model_gl_failure, paint_model_gl, preview_background}},
    ui_kit::wheel::viewport_wheel_zoom,
};
use eframe::egui;
use eframe::egui::{Align2, Color32, FontId, Sense, Stroke, Ui, Vec2};
use std::sync::Arc;

mod bounds;
pub(in crate::app) use bounds::BoundingSphere;
pub(in crate::app::model_preview) use bounds::*;
mod errors;
pub(in crate::app::model_preview) use errors::*;
mod inspect;
mod markers;
mod pose_gizmo;
pub(in crate::app::model_preview) use markers::*;
mod screen;
pub(in crate::app::model_preview) use screen::*;
#[cfg(test)]
mod tests;

pub(in crate::app::model_preview) fn draw_model_viewport(
    ui: &mut Ui,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    desired_size: Vec2,
) {
    let (rect, response) = ui.allocate_exact_size(desired_size, Sense::click_and_drag());
    crate::app::ui_kit::autoscroll::reserve_middle_drag(ui, &response);
    let painter = ui.painter_at(rect);

    let camera_settling = handle_camera_input(ui, &response, data, state, rect);

    follow_snapshot(ui.ctx(), state);
    let time = preview_clock(ui);
    // Shared by this pass's paint and the snapshot source it leaves.
    let frame = Arc::new(crate::app::model_preview::frame::ModelGpuFrame {
        // Which models are on screen, so none loses its GPU slot.
        ui_frame: ui.ctx().cumulative_frame_nr(),
        ..build_frame(
            data,
            state,
            rect,
            time,
            state.background.color(preview_background(ui.visuals())),
            &[],
        )
    });
    // The overlays below draw over the same view and pose.
    let camera = PreviewCamera::new(data, state, rect);
    let bones = frame.bones.clone();
    let skinning_rows = bones.as_deref().map(Vec::as_slice);
    // What runs on outside the frame, as a game keeps it.
    let running = super::load::rules(data.preview.game)
        .runs_on
        .is_some_and(|runs_on| runs_on(data, state, time));
    if frame.moves() || running {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }
    // A snapshot asked for: the frame on screen, which the last pass drew,
    // drawn before this pass's frame so nothing has moved on.
    let snapshot = ask_snapshot(ui.ctx(), state, frame.geometry_id, frame.textures_id);
    let shown = Arc::clone(&frame);
    // Inspect mode: the face under the pointer, while nothing is held.
    let posing = state.pose.on && !data.preview.nodes.is_empty();
    let inspected =
        inspect::pick_inspected(ui, &response, data, posing, &frame, &camera, camera_settling);
    // Under wgpu the new renderer draws the picture (`next::host::object_view`);
    // the overlays below draw over it as over the GL picture.
    #[cfg(feature = "wgpu-preview")]
    let owner = state.gpu_owner.token(ui.ctx());
    #[cfg(not(feature = "wgpu-preview"))]
    let owner: Option<u64> = None;
    let failure = match paint_on_wgpu(ui, rect, response.id, owner, data, &frame, snapshot.as_ref()) {
        Some(failure) => failure,
        None => {
            let repaint = ui.ctx().clone();
            let frame = Arc::clone(&frame);
            painter.add(egui::PaintCallback {
                rect,
                callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                    if let Some(request) = &snapshot {
                        super::renderer::paint_snapshot(painter, request);
                    }
                    paint_model_gl(&info, painter, &frame);
                    // A flare's occlusion comes back a frame late, as the games read
                    // it: the pane paints on demand, so it asks for the frame that
                    // brings the result in, until the result settles.
                    if super::gl::occlusion::take_owed() {
                        repaint.request_repaint_after(std::time::Duration::from_millis(16));
                    }
                })),
            });
            model_gl_failure(data.geometry_id).map(|message| format!("Drawing this crashed: {message}"))
        }
    };
    painter.rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0_f32, foundation_input_edge()),
        egui::StrokeKind::Middle,
    );
    if let Some(note) = &failure {
        let color = ui.visuals().error_fg_color;
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            note,
            FontId::proportional(12.0),
            color,
        );
    }

    // The helpers, from here on: kept with the frame for a snapshot.
    let helpers_from = ui.ctx().graphics(|graphics| graphics.get(painter.layer_id()).map_or(0, |list| list.next_idx().0));
    if state.show_errors {
        draw_model_errors(
            ui,
            &painter,
            &response,
            &camera,
            &data.preview.errors,
            state,
            skinning_rows,
        );
    }

    if state.show_bounding_sphere
        && let Some(sphere) = state.bounding_sphere
    {
        let root = armature_node_matrices(data, state).into_iter().next();
        draw_bounding_sphere(&painter, &camera, sphere.about_root(root.as_ref()));
    }

    let view = OverlayView { painter: &painter, response: &response, camera: &camera, rows: skinning_rows };
    if state.show_armature || state.pose.on {
        draw_armature_and_gizmo(ui, &view, data, state, camera_settling);
    }
    if state.show_markers {
        draw_markers(ui, &view, data, state);
    }
    // A frame whose drawing crashed is not kept, so the camera stays off: a
    // snapshot would only run the crashing paint again, three times over.
    if failure.is_none() {
        keep_snapshot_source(ui, state, shown, rect, painter.layer_id(), helpers_from);
    } else {
        state.snapshot_source = None;
    }
    // After the helpers kept for a snapshot: a snapshot leaves it out.
    if let Some(face) = &inspected {
        inspect::draw_inspected(ui, &painter, data, face, rect);
    }
}

/// Under wgpu, `frame` painted into `rect` by the new renderer as view `view`
/// (`next::host::object_view`), with the tab's kit as the panel said it:
/// what went wrong, if anything. `None` under GL, which paints the GL
/// callback instead. `requested`, the snapshot asked for, is drawn by
/// SW-2's `host::snapshot` through the view's draws.
#[cfg(feature = "wgpu-preview")]
fn paint_on_wgpu(
    ui: &Ui,
    rect: egui::Rect,
    view: egui::Id,
    owner: Option<u64>,
    data: &ModelPreviewData,
    frame: &Arc<super::frame::ModelGpuFrame>,
    requested: Option<&Arc<super::snapshot::SnapshotRequest>>,
) -> Option<Option<String>> {
    use super::next::host::object_view;
    if !super::next::host::active(ui.ctx()) {
        return None;
    }
    let source = object_view::preview_source(ui.ctx(), &data.source_key).map(|source| source.source());
    // A snapshot asked for: SW-2's `host::snapshot` draws it in the paint
    // callback, before the view's frame, with the view's own draws.
    let snapshot = requested.cloned().map(|request| {
        use super::next::gpu::Gpu;
        use super::next::host::snapshot::{SnapshotDraw, SnapshotDrawn, font_atlas, paint_snapshot};
        let font = font_atlas(ui.ctx());
        Arc::new(move |cx: &mut object_view::SnapshotCx<'_>| {
            let (draws, caches) = (cx.draws, &mut *cx.caches);
            paint_snapshot(cx.gpu, &request, Some(&font), &mut |gpu: &Gpu, draw: &SnapshotDraw<'_>, encoder: &mut wgpu::CommandEncoder| {
                let mut stats = object_view::draw_with_frame(gpu, draws, draw.frame, caches, encoder, draw.targets);
                // A tile's size the view has not drawn at builds its size's
                // shaders first: the snapshot waits for them and draws again,
                // rather than leave out what waited (as GL drew it whole).
                for _ in 0..8 {
                    if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                        break;
                    }
                    caches.pipelines.wait_idle();
                    stats = object_view::draw_with_frame(gpu, draws, draw.frame, caches, encoder, draw.targets);
                }
                // The frames' composites are at the default settings, whose
                // zoom is 1: a tile leaves nothing out.
                Ok(SnapshotDrawn { stats, view_scale_left: 1.0 })
            });
        }) as object_view::SnapshotHook
    });
    let report = object_view::draw_object_view(ui, rect, frame, object_view::ObjectViewInput { view, source, snapshot, owner });
    if !report.drawing && report.building {
        crate::app::shell::loading::paint_loading_rings(ui, rect);
    }
    let context = super::next::host::state::host(ui.ctx()).map(|host| host.context());
    Some(report.failure_text().map(|message| wgpu_failure_note(&message, context.as_deref())))
}

/// What the viewport says when the new renderer could not draw the model:
/// GL's `model_gl_failure` said what crashed; this says what failed and on
/// which adapter and backend.
#[cfg(feature = "wgpu-preview")]
fn wgpu_failure_note(message: &str, context: Option<&str>) -> String {
    match context {
        Some(context) => format!("The new renderer could not draw this on {context}: {message}"),
        None => format!("The new renderer could not draw this: {message}"),
    }
}

/// Under GL: nothing; the GL callback paints.
#[cfg(not(feature = "wgpu-preview"))]
fn paint_on_wgpu(
    _ui: &Ui,
    _rect: egui::Rect,
    _view: egui::Id,
    _owner: Option<u64>,
    _data: &ModelPreviewData,
    _frame: &Arc<super::frame::ModelGpuFrame>,
    _snapshot: Option<&Arc<super::snapshot::SnapshotRequest>>,
) -> Option<Option<String>> {
    None
}

/// What the viewport's overlays draw over and read the pointer from: its
/// painter and response, and the frame's camera and skinning rows.
struct OverlayView<'a> {
    painter: &'a egui::Painter,
    response: &'a egui::Response,
    camera: &'a PreviewCamera,
    rows: Option<&'a [[f32; 4]]>,
}

/// The armature (while shown) and, posing, the selected joint's gizmo, and
/// the name of the joint under the pointer.
fn draw_armature_and_gizmo(
    ui: &Ui,
    view: &OverlayView<'_>,
    data: &ModelPreviewData,
    state: &ModelPreviewState,
    camera_settling: bool,
) {
    let positions = armature_node_positions(data, state);
    let projected = positions
        .iter()
        .map(|&position| {
            let projected = view.camera.project(position);
            projected.in_front.then_some(projected.pos)
        })
        .collect::<Vec<_>>();
    let hover_pos = view
        .response
        .hovered()
        .then(|| ui.input(|i| i.pointer.hover_pos()))
        .flatten();
    let mut hovered: Option<(usize, egui::Pos2, f32)> = None;
    // Posing with the Armature toggle off, the joints are hidden but the
    // selected joint's gizmo stays, and a press can still take a joint.
    let joints_shown = state.show_armature;
    if joints_shown {
        for (index, node) in data.preview.nodes.iter().enumerate() {
            let Some(&Some(joint)) = projected.get(index) else {
                continue;
            };
            // The bone only where its parent projects; the joint is drawn
            // and hovered whatever its parent, as a press can still take it.
            if let Some(&Some(parent)) = usize::try_from(node.parent)
                .ok()
                .and_then(|parent| projected.get(parent))
            {
                view.painter.line_segment(
                    [parent, joint],
                    Stroke::new(3.5_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 180)),
                );
                view.painter.line_segment([parent, joint], Stroke::new(1.5_f32, ARMATURE_COLOR));
            }
            // Posing, joints are bigger targets, the ones selected marked,
            // the active one, which carries the gizmo, larger.
            let picked = state.pose.on && state.pose.is_selected(index);
            let active = state.pose.on && state.pose.selected == Some(index);
            if state.pose.on && state.pose.pins.contains_key(&index) {
                view.painter.circle_stroke(joint, 7.0, Stroke::new(2.0_f32, PIN_COLOR));
            }
            let radius = if active { 5.5 } else if state.pose.on { 4.0 } else { 2.5 };
            view.painter.circle_filled(joint, radius, if picked { ARMATURE_COLOR } else { Color32::WHITE });
            view.painter.circle_stroke(joint, radius, Stroke::new(1.0_f32, Color32::BLACK));
            if let Some(distance) = hover_pos.map(|pos| screen_edge_length(pos, joint))
                && distance <= 6.0
                && hovered.is_none_or(|(_, _, closest)| distance < closest)
            {
                hovered = Some((index, joint, distance));
            }
        }
    }
    // The selected joint's move gizmo, but while it twists.
    let twisting = state.pose.dragging.is_some_and(|drag| drag.twist);
    // A move under way keeps to the axes it began with; otherwise the
    // gizmo runs along the active joint's axes as they now are.
    let drawn_axes = match state.pose.dragging {
        Some(drag) if drag.lock.is_some() => drag.axes,
        _ => state.pose.selected.map_or(super::pose::GLOBAL_AXES, |joint| gizmo_axes(data, state, joint)),
    };
    if state.pose.on
        && !twisting
        && let Some(gizmo) = state
            .pose
            .selected
            .and_then(|joint| positions.get(joint))
            .and_then(|&joint| pose_gizmo::PoseGizmo::at(view.camera, joint, &drawn_axes))
    {
        match state.pose.gizmo {
            super::pose::GizmoMode::Move => {
                let lit = match state.pose.dragging {
                    Some(drag) => drag.lock,
                    None => hover_pos.and_then(|pos| gizmo.hit(pos)),
                };
                gizmo.draw(view.painter, lit);
            }
            super::pose::GizmoMode::Rotate => {
                if let Some(rings) = state
                    .pose
                    .selected
                    .and_then(|joint| positions.get(joint))
                    .and_then(|&joint| pose_gizmo::PoseRings::at(view.camera, joint, &drawn_axes))
                {
                    let lit = match state.pose.dragging {
                        Some(drag) => drag.ring.map(|ring| ring.axis),
                        None => hover_pos.and_then(|pos| rings.hit(pos)).map(|hit| hit.axis),
                    };
                    rings.draw(view.painter, lit);
                }
            }
            super::pose::GizmoMode::Scale => {
                if let Some(joint) = state.pose.selected
                    && let Some(circle) = positions.get(joint).and_then(|&at| pose_gizmo::PoseScale::at(view.camera, at))
                {
                    let lit = match state.pose.dragging {
                        Some(drag) => drag.scale.is_some(),
                        None => hover_pos.is_some_and(|pos| circle.hit(pos)),
                    };
                    circle.draw(view.painter, lit, state.pose.scale_of(joint));
                }
            }
        }
    }
    // The joint under the pointer names itself, but while a joint is
    // posed or the camera moves.
    if let Some((index, position, _)) = hovered
        && state.pose.dragging.is_none()
        && !camera_settling
        && let Some(node) = data.preview.nodes.get(index)
    {
        draw_preview_hover_label(
            view.painter,
            position + Vec2::new(7.0, -7.0),
            &node.name,
            ARMATURE_COLOR,
        );
    }
}

/// The markers the name filter keeps, where the pose puts them, dimmed when
/// the selection doesn't show them, the one under the pointer named.
fn draw_markers(ui: &Ui, view: &OverlayView<'_>, data: &ModelPreviewData, state: &ModelPreviewState) {
    let hover_pos = if view.response.hovered() {
        ui.input(|i| i.pointer.hover_pos())
    } else {
        None
    };
    let marker_filter = state.marker_filter.trim();
    for marker in &data.preview.markers {
        // Name filter (case-insensitive substring; empty = show all),
        // without lowercasing every name every frame.
        if !crate::app::browser::contains_ignore_ascii_case(&marker.name, marker_filter) {
            continue;
        }
        let (position, axes) = animated_marker_transform(marker, view.rows);
        let projected = view.camera.project(position);
        if !projected.in_front {
            continue;
        }
        let axis_deltas = marker_axis_screen_deltas(view.camera, axes);
        let dimmed = !marker_shown(marker, &state.region_selections);
        draw_marker_axes(view.painter, projected.pos, axis_deltas, dimmed);
        if hover_pos.is_some_and(|pos| marker_axes_hovered(pos, projected.pos, axis_deltas)) {
            draw_preview_hover_label(
                view.painter,
                projected.pos + Vec2::new(7.0, -7.0),
                &marker.name,
                MARKER_TOOLTIP_COLOR,
            );
        }
    }
}

/// The viewport's camera input this pass: orbit, pan (the middle button, or
/// Shift with the primary) and zoom toward the pointer, unless a pose drag
/// takes the pointer first. Whether the camera is still settling.
fn handle_camera_input(
    ui: &mut Ui,
    response: &egui::Response,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    rect: egui::Rect,
) -> bool {
    // Pixels → world units at the current zoom, for the pan and zoom-to-cursor
    // math below. Uses the same bounds-derived fit as `PreviewCamera`.
    let (_, radius) = preview_center_radius(&data.preview);
    let fit = rect.width().min(rect.height()) / (radius * 2.2).max(0.001);
    let world_per_pixel = 1.0 / (fit * state.scale).max(0.0001);

    // Panning moves the world-space orbit point, not a screen offset: the
    // camera then orbits and zooms around whatever the user framed, which is
    // what makes a corner of a BSP inspectable. Screen-space panning kept the
    // orbit pivot at the model's center, so orbiting a panned view swung the
    // framed geometry away.
    let pan_world = |state: &mut ModelPreviewState, delta: Vec2| {
        let moved = unrotate_view_vector(
            state.yaw,
            state.pitch,
            [-delta.x * world_per_pixel, 0.0, delta.y * world_per_pixel],
        );
        state.focus[0] += moved[0];
        state.focus[1] += moved[1];
        state.focus[2] += moved[2];
    };
    state.pose.follow(&data.preview.nodes);
    let wheel = viewport_wheel_zoom(ui, response);
    let posing = state.pose.on && pose_drag(ui, response, data, state, rect, wheel);
    if response.dragged_by(egui::PointerButton::Middle) {
        pan_world(state, response.drag_delta());
    } else if response.dragged_by(egui::PointerButton::Primary) && !posing {
        let delta = response.drag_delta();
        if ui.input(|i| i.modifiers.shift) {
            pan_world(state, delta);
        } else {
            state.yaw += delta.x * 0.01;
            state.pitch = (state.pitch + delta.y * 0.01).clamp(-1.45, 1.45);
        }
    }
    let camera_moving = !posing && (response.dragged() || wheel.is_some());
    let camera_settling = camera_settling(ui, response.id, camera_moving);
    if let Some(scroll) = wheel.filter(|_| !posing) {
        let least = min_preview_scale(&data.preview);
        let old_scale = state.scale.clamp(least, MAX_PREVIEW_SCALE);
        let new_scale = (old_scale * (scroll / 450.0).exp()).clamp(least, MAX_PREVIEW_SCALE);
        // Zoom toward the cursor: shift the orbit point so the geometry
        // under the pointer stays put. Without this, zooming into a BSP
        // always dives at its center and the doorway drifts offscreen.
        if let Some(pointer) = ui.input(|i| i.pointer.hover_pos()) {
            let towards = pointer - rect.center();
            let factor = 1.0 / (fit * old_scale) - 1.0 / (fit * new_scale);
            let moved = unrotate_view_vector(
                state.yaw,
                state.pitch,
                [towards.x * factor, 0.0, -towards.y * factor],
            );
            state.focus[0] += moved[0];
            state.focus[1] += moved[1];
            state.focus[2] += moved[2];
        }
        state.scale = new_scale;
    }
    camera_settling
}

/// A gizmo handle a press takes.
enum Handle {
    Move(super::pose::Lock),
    /// A ring, and its radius on screen.
    Ring(pose_gizmo::RingHit, f32),
    /// The scale circle, and the joint on screen.
    Scale(egui::Pos2),
}

/// The gizmo's axes on `joint`: the model's, or, with Local on, the
/// joint's own as it is posed.
fn gizmo_axes(data: &ModelPreviewData, state: &ModelPreviewState, joint: usize) -> super::pose::Axes {
    if !state.pose.local {
        return super::pose::GLOBAL_AXES;
    }
    armature_node_matrices(data, state)
        .get(joint)
        .map_or(super::pose::GLOBAL_AXES, super::pose::axes_of)
}

/// The handle of `mode`'s gizmo about `joint`, along `axes`, under
/// `pointer`.
fn gizmo_handle(
    camera: &PreviewCamera,
    mode: super::pose::GizmoMode,
    joint: [f32; 3],
    axes: &super::pose::Axes,
    pointer: egui::Pos2,
) -> Option<Handle> {
    match mode {
        super::pose::GizmoMode::Move => pose_gizmo::PoseGizmo::at(camera, joint, axes)?.hit(pointer).map(Handle::Move),
        super::pose::GizmoMode::Rotate => pose_gizmo::PoseRings::at(camera, joint, axes)?
            .hit(pointer)
            .map(|hit| Handle::Ring(hit, pose_gizmo::RING)),
        super::pose::GizmoMode::Scale => {
            let circle = pose_gizmo::PoseScale::at(camera, joint)?;
            circle.hit(pointer).then_some(Handle::Scale(circle.centre))
        }
    }
}

/// How long after the camera last moved the joints' names stay hidden, so
/// a zoom's separate wheel ticks don't flash a name between them.
const CAMERA_SETTLE_SECONDS: f64 = 0.25;

/// Whether the viewport's camera is moving (`moving`: orbiting, panning or
/// zooming this pass) or moved within [`CAMERA_SETTLE_SECONDS`], the
/// joint under the pointer then left unnamed: a name flicking past each
/// joint the view sweeps over is noise.
fn camera_settling(ui: &Ui, viewport: egui::Id, moving: bool) -> bool {
    let id = viewport.with("camera_moved_at");
    let now = ui.input(|i| i.time);
    if moving {
        ui.ctx().data_mut(|data| data.insert_temp(id, now));
        return true;
    }
    let Some(moved_at) = ui.ctx().data(|data| data.get_temp::<f64>(id)) else {
        return false;
    };
    let left = CAMERA_SETTLE_SECONDS - (now - moved_at);
    if left > 0.0 {
        // Name it once the camera has settled, though nothing else moves.
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
        return true;
    }
    false
}

/// The most nodes any joint has above it: the longest chain a drag can
/// turn.
pub(super) fn deepest_chain(nodes: &[crate::app::model_preview::data::RenderModelPreviewNode]) -> usize {
    (0..nodes.len())
        .map(|joint| super::pose::chain_above(nodes, joint, nodes.len()).len())
        .max()
        .unwrap_or(0)
}

/// A pinned joint's ring.
const PIN_COLOR: Color32 = Color32::from_rgb(255, 140, 40);

/// How near a joint, in points, a press must land to pick it while posing.
const POSE_PICK_DISTANCE: f32 = 8.0;

/// Pose mode's input. A drag started on a joint carries it across the plane
/// through it facing the camera, turning the chain above it (`]` or the
/// wheel up lengthening it meanwhile, `[` or the wheel down shortening
/// it, for a trackpad as for a mouse); on the root it moves the
/// whole skeleton; with Alt held it twists the joint about its bone. A
/// double-click on a joint pins or unpins it, and every drag ends by holding
/// the pins. Whether a pose drag is under way, which the orbit and zoom then
/// leave alone.
fn pose_drag(
    ui: &egui::Ui,
    response: &egui::Response,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    rect: egui::Rect,
    wheel: Option<f32>,
) -> bool {
    begin_pose_drag(ui, response, data, state, rect);
    apply_pose_drag(ui, response, data, state, rect, wheel)
}

/// A pose drag's presses: a click selects (with Shift, adds or takes out),
/// a double-click pins or selects below, and a drag's start takes the
/// gizmo's handle under it, or the joint.
fn begin_pose_drag(
    ui: &egui::Ui,
    response: &egui::Response,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    rect: egui::Rect,
) {
    use super::pose::{PoseDrag, RingGrab, ScaleGrab};
    let joint_at = |state: &ModelPreviewState, pointer: egui::Pos2| {
        let camera = PreviewCamera::new(data, state, rect);
        armature_node_positions(data, state)
            .iter()
            .enumerate()
            .filter_map(|(index, &position)| {
                let projected = camera.project(position);
                projected.in_front.then(|| (index, screen_edge_length(pointer, projected.pos)))
            })
            .filter(|&(_, distance)| distance <= POSE_PICK_DISTANCE)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    };
    let shift = ui.input(|i| i.modifiers.shift);
    // A click on a joint selects it alone, putting the gizmo on it; with
    // Shift, adds it to the selection or takes it out. A click anywhere
    // else (but the gizmo's own handles) lets the selection go.
    if response.clicked()
        && let Some(pointer) = ui.input(|i| i.pointer.interact_pos())
    {
        let on_handle = state.pose.selected.is_some_and(|joint| {
            let camera = PreviewCamera::new(data, state, rect);
            armature_node_positions(data, state)
                .get(joint)
                .is_some_and(|&at| gizmo_handle(&camera, state.pose.gizmo, at, &gizmo_axes(data, state, joint), pointer).is_some())
        });
        if !on_handle {
            match (joint_at(state, pointer), shift) {
                (Some(joint), true) => state.pose.toggle_selected(joint),
                (None, true) => {}
                (joint, false) => state.pose.select_only(joint),
            }
        }
    }
    // A double-click on a joint pins or unpins it; with Shift, selects it
    // and everything below it. Taken after the two clicks it is made of.
    if response.double_clicked()
        && let Some(pointer) = ui.input(|i| i.pointer.interact_pos())
        && let Some(joint) = joint_at(state, pointer)
    {
        state.pose.follow(&data.preview.nodes);
        if shift {
            state.pose.select_below(&data.preview.nodes, joint);
        } else {
            let at = armature_node_positions(data, state)[joint];
            state.pose.toggle_pin(joint, at);
            state.pose.select_only(Some(joint));
        }
    }
    if response.drag_started_by(egui::PointerButton::Primary) {
        let pointer = ui.input(|i| i.pointer.press_origin());
        let alt = ui.input(|i| i.modifiers.alt);
        let positions = armature_node_positions(data, state);
        // The selected joint's gizmo first: a handle locks the drag.
        let camera = PreviewCamera::new(data, state, rect);
        let handle = state
            .pose
            .selected
            .filter(|_| !alt)
            .and_then(|joint| {
                let axes = gizmo_axes(data, state, joint);
                Some((joint, gizmo_handle(&camera, state.pose.gizmo, *positions.get(joint)?, &axes, pointer?)?))
            });
        let axes = state.pose.selected.map_or(super::pose::GLOBAL_AXES, |joint| gizmo_axes(data, state, joint));
        state.pose.dragging = match handle {
            Some((joint, Handle::Move(lock))) => Some(PoseDrag {
                // Where on the line or plane the press took the handle.
                grabbed: pointer
                    .and_then(|pointer| {
                        pose_gizmo::locked_target(&camera, lock, positions[joint], pointer, &axes)
                    })
                    .map_or([0.0; 3], |at| std::array::from_fn(|axis| at[axis] - positions[joint][axis])),
                joint,
                twist: false,
                lock: Some(lock),
                anchor: positions[joint],
                held: positions[joint],
                ring: None,
                scale: None,
                axes,
            }),
            Some((joint, Handle::Ring(hit, radius))) => Some(PoseDrag {
                joint,
                twist: false,
                lock: None,
                anchor: positions[joint],
                held: positions[joint],
                ring: pointer.map(|pointer| RingGrab {
                    axis: hit.axis,
                    press: [pointer.x, pointer.y],
                    tangent: [hit.tangent.x, hit.tangent.y],
                    radius,
                    turned: 0.0,
                }),
                scale: None,
                axes,
                grabbed: [0.0; 3],
            }),
            Some((joint, Handle::Scale(centre))) => Some({
                // Every selected joint scales from where it stood at the press.
                state.pose.press_scales(&state.pose.joints());
                PoseDrag {
                    joint,
                    twist: false,
                    lock: None,
                    anchor: positions[joint],
                    held: positions[joint],
                    ring: None,
                    scale: pointer.map(|pointer| ScaleGrab {
                        centre: [centre.x, centre.y],
                        press: (pointer - centre).length(),
                    }),
                    axes,
                    grabbed: [0.0; 3],
                }
            }),
            None => pointer.and_then(|pointer| joint_at(state, pointer)).map(|joint| {
                // A drag on a selected joint takes the selection with it.
                if state.pose.is_selected(joint) {
                    state.pose.activate(joint);
                } else {
                    state.pose.select_only(Some(joint));
                }
                PoseDrag { joint, twist: alt, lock: None, anchor: positions[joint], held: positions[joint], ring: None, scale: None, axes, grabbed: [0.0; 3] }
            }),
        };
    }
}

/// A pose drag under way, this pass: the held joint (and the selection with
/// it) scaled, turned, twisted or moved, the pins held after. Whether one is
/// under way.
fn apply_pose_drag(
    ui: &egui::Ui,
    response: &egui::Response,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    rect: egui::Rect,
    wheel: Option<f32>,
) -> bool {
    use super::pose::{chain_above, hold_pins, moved_with, reach, reach_held, resolve_limits, rotate, twist};
    if !response.dragged_by(egui::PointerButton::Primary) {
        state.pose.dragging = None;
        state.pose.scales_at_press.clear();
        return false;
    }
    let Some(drag) = state.pose.dragging else {
        return false;
    };
    let nodes = &data.preview.nodes;
    let limits = if state.pose.limits {
        resolve_limits(nodes, &data.preview.joint_limits)
    } else {
        Vec::new()
    };
    let base = pose_beneath(data, state);
    if base.is_empty() {
        return true;
    }
    // The gizmo's scale, turn and twist take every selected joint, each
    // about its own origin, nested ones adding up (a hand's finger joints
    // curl together).
    let joints = state.pose.joints();
    if let Some(grab) = drag.scale {
        if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
            state.pose.scale_from_press(&joints, grab.factor([pointer.x, pointer.y]));
        }
    } else if let Some(ring) = drag.ring {
        if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
            let angle = ring.angle([pointer.x, pointer.y]);
            // With Local on, each joint turns about that axis of its own.
            for &joint in &joints {
                let along = gizmo_axes(data, state, joint)[ring.axis.min(2)];
                rotate(nodes, &base, &mut state.pose, joint, along, angle - ring.turned, &limits);
            }
            if let Some(grab) = state.pose.dragging.as_mut().and_then(|drag| drag.ring.as_mut()) {
                grab.turned = angle;
            }
        }
    } else if drag.twist {
        // A point across is a hundredth of a radian.
        let angle = response.drag_delta().x * 0.01;
        for &joint in &joints {
            twist(nodes, &base, &mut state.pose, joint, angle, &limits);
        }
    } else {
        // `]`, `[` or the wheel lengthen or shorten the chain a node at a
        // time, up to the deepest chain the skeleton has.
        let most = deepest_chain(nodes);
        let (longer, shorter) = ui.ctx().input_mut(|input| {
            (
                input.consume_key(egui::Modifiers::NONE, egui::Key::CloseBracket),
                input.consume_key(egui::Modifiers::NONE, egui::Key::OpenBracket),
            )
        });
        for more in [wheel.map(|scrolled| scrolled > 0.0), longer.then_some(true), shorter.then_some(false)]
            .into_iter()
            .flatten()
        {
            state.pose.step_chain(more, most);
        }
        let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) else {
            return true;
        };
        let camera = PreviewCamera::new(data, state, rect);
        let matrices = armature_node_matrices(data, state);
        let Some(joint) = matrices.get(drag.joint).map(|matrix| matrix.translation()) else {
            return true;
        };
        let target = match drag.lock {
            Some(lock) => {
                // Edge on, or past the horizon, the line or plane picks
                // nothing: the joint waits.
                let Some(target) =
                    pose_gizmo::locked_target(&camera, lock, drag.anchor, pointer, &drag.axes)
                else {
                    return true;
                };
                std::array::from_fn(|axis| target[axis] - drag.grabbed[axis])
            }
            None => camera.unproject_beside(pointer, joint),
        };
        // The others the move takes along, as they stand before it.
        let others: Vec<(usize, [f32; 3])> = {
            let positions = armature_node_positions(data, state);
            moved_with(nodes, &joints, drag.joint)
                .into_iter()
                .filter_map(|joint| Some((joint, *positions.get(joint)?)))
                .collect()
        };
        let chain = chain_above(nodes, drag.joint, state.pose.chain);
        if chain.is_empty() {
            // The root: the whole skeleton moves with it.
            for axis in 0..3 {
                state.pose.offset[axis] += target[axis] - joint[axis];
            }
        } else {
            if drag.lock.is_some() {
                let held = reach_held(nodes, &base, &mut state.pose, drag.joint, &chain, (drag.held, target), &limits);
                if let Some(dragging) = state.pose.dragging.as_mut() {
                    dragging.held = held;
                }
            } else {
                reach(nodes, &base, &mut state.pose, drag.joint, &chain, target, &limits);
            }
        }
        // The others move as far as the dragged joint did, each through its
        // own chain; moving the root moved them all already.
        if !chain.is_empty() {
            let reached = armature_node_positions(data, state)[drag.joint];
            let delta: [f32; 3] = std::array::from_fn(|axis| reached[axis] - joint[axis]);
            for &(other, from) in &others {
                let chain = chain_above(nodes, other, state.pose.chain);
                if !chain.is_empty() {
                    let target = std::array::from_fn(|axis| from[axis] + delta[axis]);
                    reach(nodes, &base, &mut state.pose, other, &chain, target, &limits);
                }
            }
        }
        // A pinned joint moved is pinned where it is moved to.
        let positions = armature_node_positions(data, state);
        for moved in std::iter::once(drag.joint).chain(others.iter().map(|&(other, _)| other)) {
            if state.pose.pins.contains_key(&moved) {
                state.pose.pins.insert(moved, positions[moved]);
            }
        }
    }
    hold_pins(nodes, &base, &mut state.pose, Some(drag.joint), &limits);
    true
}

/// Keep what this pass drew, the frame and the helpers painted over it from
/// `helpers_from` on, moved to the viewport's corner: what a snapshot asked
/// for next pass draws, as it is on screen then.
fn keep_snapshot_source(
    ui: &Ui,
    state: &mut ModelPreviewState,
    frame: Arc<super::frame::ModelGpuFrame>,
    rect: egui::Rect,
    layer: egui::LayerId,
    helpers_from: usize,
) {
    let offset = -rect.min.to_vec2();
    let helpers = ui.ctx().graphics(|graphics| {
        graphics.get(layer).map_or_else(Vec::new, |list| {
            list.all_entries()
                .skip(helpers_from)
                .map(|clipped| {
                    let mut clipped = clipped.clone();
                    clipped.shape.translate(offset);
                    clipped.clip_rect = clipped.clip_rect.translate(offset);
                    clipped
                })
                .collect()
        })
    });
    state.snapshot_source = Some(super::snapshot::SnapshotSource {
        frame,
        points: rect.size(),
        pixels_per_point: ui.ctx().pixels_per_point(),
        helpers,
    });
}

/// A snapshot asked for this pass, made into its request from the frame the
/// last pass drew, at the snapshot's scale.
///
/// A source drawn from other geometry or textures than this pass's frame (a
/// reload landed since) is the previous model's: the request waits a pass for
/// this frame to become the source rather than copy what no longer shows.
fn ask_snapshot(
    ctx: &egui::Context,
    state: &mut ModelPreviewState,
    geometry_id: u64,
    textures_id: u64,
) -> Option<Arc<super::snapshot::SnapshotRequest>> {
    use super::snapshot::SnapshotPhase;
    // Asked for in a pass egui discarded: its callback never ran, so it goes
    // with this pass's too, or the phase would wait on it forever.
    if let SnapshotPhase::Drawing(request) = &state.snapshot {
        return (!request.painted()).then(|| Arc::clone(request));
    }
    if !matches!(state.snapshot, SnapshotPhase::Asked) {
        return None;
    }
    let Some(source) = &state.snapshot_source else {
        state.snapshot = SnapshotPhase::Idle;
        state.snapshot_message = Some(crate::app::status::Status::warning("The preview has drawn nothing to copy yet"));
        return None;
    };
    if !source.shows(geometry_id, textures_id) {
        ctx.request_repaint();
        return None;
    }
    let request = source.request(ctx, state.snapshot_scale);
    state.snapshot = SnapshotPhase::Drawing(Arc::clone(&request));
    ctx.request_repaint();
    Some(request)
}

/// Move a snapshot on: once drawn, its image to the clipboard; once copied,
/// what happened for the status bar.
fn follow_snapshot(ctx: &egui::Context, state: &mut ModelPreviewState) {
    use super::snapshot::SnapshotPhase;
    match &state.snapshot {
        SnapshotPhase::Drawing(request) => match request.take_result() {
            Some(Ok(image)) => {
                let notes = request.take_notes();
                state.snapshot = SnapshotPhase::Copying(super::snapshot::copy_to_clipboard(image, notes, ctx));
            }
            Some(Err(error)) => {
                state.snapshot_message = Some(crate::app::status::Status::error(format!("Could not snapshot the preview: {error}")));
                state.snapshot = SnapshotPhase::Idle;
            }
            None => ctx.request_repaint(),
        },
        SnapshotPhase::Copying(done) => {
            let message = done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
            if let Some(message) = message {
                state.snapshot_message = Some(message);
                state.snapshot = SnapshotPhase::Idle;
            }
        }
        SnapshotPhase::Idle | SnapshotPhase::Asked | SnapshotPhase::Confirming(_) => {}
    }
}
