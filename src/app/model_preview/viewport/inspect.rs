//! Inspect mode: the face under the pointer, outlined, and what it belongs
//! to in a box in the viewport's bottom-left corner, as the bitmap preview
//! names the pixel under it.

use blam_sim::models::models::LoadedRenderModel;
use crate::app::model_preview::data::ModelPreviewData;
use blam_render::render::render::ModelGpuFrame;
use crate::app::model_preview::viewport::camera::PreviewCamera;
use blam_sim::models::models::{BatchOutline, RenderModelLayer};
use crate::app::ui_kit::style::{foundation_group_bg, foundation_group_edge, text_dark};
use crate::app::model_preview::load::derived::{COLLISION_COLOR, PHYSICS_COLOR};
use crate::app::model_preview::animation::skin_point;
use crate::app::ui_kit::tag_icons::{MATERIAL_EFFECTS_ICON, tag_icon, tag_icon_image};
use crate::core::game::GameId;
use eframe::egui;
use eframe::egui::{Color32, Pos2, Stroke, Ui};

/// A render face's outline: the render model icon's green.
const RENDER_FACE_COLOR: [u8; 3] = [80, 230, 90];

/// A face under the pointer: the batch it is drawn in, and its corners on
/// screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct InspectedFace {
    pub(in crate::app::model_preview) batch: usize,
    pub(in crate::app::model_preview) corners: [Pos2; 3],
}

/// The nearest face of `batches` under `pointer`, or `None` where the
/// pointer is over none: render, collision and physics alike, whichever is
/// nearest the camera. With `cull_backs`, the render model's faces turned
/// away are passed over, as the picture leaves them out; collision and
/// physics draw both sides, so theirs never are, and nor are the batches in
/// `two_sided`, whose materials draw both sides. A physics model's outline
/// (index pairs, not faces) is never picked.
///
/// Faces are picked whole: a face cut out by its material's alpha (CE base
/// map alpha, MCC A8 masks) is still picked where the picture shows what is
/// behind it, and so is a face the render mode draws as lines or points.
#[cfg(test)]
fn face_under(
    preview: &LoadedRenderModel,
    batches: &[usize],
    camera: &PreviewCamera,
    rows: Option<&[[f32; 4]]>,
    pointer: Pos2,
    cull_backs: bool,
    two_sided: &[usize],
) -> Option<InspectedFace> {
    // Against the mesh placed once, with the same limits: alpha cut-outs and
    // faces drawn as lines or points are picked whole.
    let batches = [batches, &[]];
    let two_sided = |batch: usize| two_sided.contains(&batch);
    let placed = PlacedMesh::new(preview, batches, camera, rows);
    face_hit_under_placed(preview, &placed, batches, camera, pointer, cull_backs, &two_sided)
        .and_then(|(batch, face)| projected_face(preview, camera, rows, batch, face))
}

/// The mesh in view space for one view and pose: every vertex placed once, and
/// each batch's bounds there. A pointer moving over a still view picks against
/// this rather than placing the mesh again, and passes over every batch whose
/// bounds its ray misses.
struct PlacedMesh {
    positions: Vec<[f32; 3]>,
    /// By batch index; `None` for a batch not drawn or with no faces.
    bounds: Vec<Option<([f32; 3], [f32; 3])>>,
}

impl PlacedMesh {
    fn new(preview: &LoadedRenderModel, batches: Batches<'_>, camera: &PreviewCamera, rows: Option<&[[f32; 4]]>) -> Self {
        let view = camera.view_transform();
        let positions: Vec<[f32; 3]> = preview
            .vertices
            .iter()
            .map(|vertex| view.apply(skin_point(vertex.position, vertex.node_indices, vertex.node_weights, rows)))
            .collect();
        let mut bounds = vec![None; preview.batches.len()];
        for batch_index in batch_indices(batches) {
            let Some(batch) = preview.batches.get(batch_index) else {
                continue;
            };
            let start = batch.index_start as usize;
            let end = (start + batch.index_count as usize).min(preview.indices.len());
            let corners = preview.indices.get(start..end).unwrap_or_default().iter().filter_map(|&index| positions.get(index as usize));
            bounds[batch_index] = corners.fold(None, |found: Option<([f32; 3], [f32; 3])>, point| {
                let (low, high) = found.unwrap_or((*point, *point));
                Some((std::array::from_fn(|axis| low[axis].min(point[axis])), std::array::from_fn(|axis| high[axis].max(point[axis]))))
            });
        }
        Self { positions, bounds }
    }
}

/// Whether the line `origin + direction * t`, for `t` at least `near`, passes
/// through the box `low..high` (the slab test).
fn line_meets_box(origin: [f32; 3], direction: [f32; 3], near: f32, (low, high): ([f32; 3], [f32; 3])) -> bool {
    let (mut enter, mut leave) = (near, f32::INFINITY);
    for axis in 0..3 {
        if direction[axis].abs() <= f32::EPSILON {
            if origin[axis] < low[axis] || origin[axis] > high[axis] {
                return false;
            }
            continue;
        }
        let a = (low[axis] - origin[axis]) / direction[axis];
        let b = (high[axis] - origin[axis]) / direction[axis];
        enter = enter.max(a.min(b));
        leave = leave.min(a.max(b));
        if enter > leave {
            return false;
        }
    }
    true
}

/// The nearest face under the pointer, as its batch and vertex indices:
/// what a pick caches, so the outline can be placed again as the pose moves.
fn face_hit_under_placed(
    preview: &LoadedRenderModel,
    placed: &PlacedMesh,
    batches: Batches<'_>,
    camera: &PreviewCamera,
    pointer: Pos2,
    cull_backs: bool,
    two_sided: &dyn Fn(usize) -> bool,
) -> Option<(usize, [u32; 3])> {
    // A ray from the pointer into the view, tested against each face in view
    // space. Projecting the corners and testing on screen dropped every face
    // with a corner behind the eye -- the big floors and walls under the pointer
    // in a close-up -- where the GPU clips and draws them; a ray hit is clipped
    // at the near plane the same way.
    let (origin, direction, near) = camera.pointer_ray(pointer);
    let place = |index: u32| placed.positions.get(index as usize).copied();
    let mut nearest: Option<(f32, usize, [u32; 3])> = None;
    for batch_index in batch_indices(batches) {
        let Some(batch) = preview.batches.get(batch_index) else {
            continue;
        };
        if batch.outline == BatchOutline::Lines {
            continue;
        }
        let Some(Some(bounds)) = placed.bounds.get(batch_index) else {
            continue;
        };
        if !line_meets_box(origin, direction, near, *bounds) {
            continue;
        }
        let cull = cull_backs && !is_overlay(batch.layer) && !two_sided(batch_index);
        let start = batch.index_start as usize;
        let end = (start + batch.index_count as usize).min(preview.indices.len());
        let Some(indices) = preview.indices.get(start..end) else {
            continue;
        };
        for face in indices.as_chunks::<3>().0 {
            let (Some(a), Some(b), Some(c)) = (place(face[0]), place(face[1]), place(face[2])) else {
                continue;
            };
            let Some((depth, front)) = ray_hit(origin, direction, a, b, c) else {
                continue;
            };
            if depth < near || (cull && !front) {
                continue;
            }
            if nearest.is_none_or(|(closest, ..)| depth < closest) {
                nearest = Some((depth, batch_index, *face));
            }
        }
    }
    nearest.map(|(_, batch, face)| (batch, face))
}

/// A face's corners on screen as the pose places them now. The outline joins
/// them; a corner behind the eye lands where `project` clamps it, so the
/// outline is then approximate, the pick is not.
fn projected_face(
    preview: &LoadedRenderModel,
    camera: &PreviewCamera,
    rows: Option<&[[f32; 4]]>,
    batch: usize,
    face: [u32; 3],
) -> Option<InspectedFace> {
    let corner = |index: u32| {
        let vertex = preview.vertices.get(index as usize)?;
        Some(camera.project(skin_point(vertex.position, vertex.node_indices, vertex.node_weights, rows)).pos)
    };
    Some(InspectedFace { batch, corners: [corner(face[0])?, corner(face[1])?, corner(face[2])?] })
}

/// Where the line `origin + direction * t` meets the triangle `a b c`, as
/// `(t, front)`, or `None` if it misses (Möller–Trumbore). `front` is whether
/// the triangle faces the eye as the picture's front faces do: counter-clockwise
/// on screen with y up, which is a positive determinant here.
fn ray_hit(origin: [f32; 3], direction: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> Option<(f32, bool)> {
    use blam_tags::math::real_math::cross;
    use blam_tags::math::real_math::dot;
    use blam_tags::math::real_math::minus as sub;
    let (e1, e2) = (sub(b, a), sub(c, a));
    let p = cross(direction, e2);
    let determinant = dot(e1, p);
    if determinant.abs() <= f32::EPSILON {
        return None;
    }
    let inverse = 1.0 / determinant;
    let s = sub(origin, a);
    let u = dot(s, p) * inverse;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(direction, q) * inverse;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some((dot(e2, q) * inverse, determinant > 0.0))
}

/// What a pick was made against: the mesh, the batches drawn, the view,
/// the pose (hashed) and the pointer, to the whole point (a sub-point move
/// finds the same face). The same again finds the same face.
///
/// The batch lists are kept as hashes: a scenario draws thousands of
/// batches, and copying both lists into the key every hovered frame, then
/// cloning the last key to compare it, allocated on every frame the pointer
/// rested on the model.
#[derive(Clone, Copy, PartialEq)]
struct PickKey {
    mesh: u64,
    batches: u64,
    view: [u32; 12],
    perspective: bool,
    cull_backs: bool,
    /// The batches whose materials draw both sides, which change with the
    /// resolved textures and Game Shaders.
    two_sided: u64,
    pointer: [i32; 2],
    pose: u64,
}

impl PickKey {
    /// Everything the placed mesh depends on: all but the pointer and culling.
    fn placement(&self) -> (u64, u64, [u32; 12], bool, u64) {
        (self.mesh, self.batches, self.view, self.perspective, self.pose)
    }
}

/// The placed mesh of the last pick, and the key it was placed for.
#[derive(Clone)]
struct LastPlacement {
    key: PickKey,
    counts: (usize, usize),
    placed: std::sync::Arc<PlacedMesh>,
}

/// The last pick, its key, and when it was made. The face is kept as its
/// batch and vertices, not its corners: reused under a moving pose, it is
/// projected again each frame, or its outline trailed the face.
#[derive(Clone, Copy)]
struct LastPick {
    key: PickKey,
    face: Option<(usize, [u32; 3])>,
    at: f64,
}

/// The batches a pick looks at, as two lists read one after the other (the
/// frame's visible and overlay batches), so neither is joined into a new list
/// every hovered frame.
pub(in crate::app::model_preview) type Batches<'a> = [&'a [usize]; 2];

fn batch_indices(batches: Batches<'_>) -> impl Iterator<Item = usize> + '_ {
    batches.into_iter().flatten().copied()
}

/// What a face pick looks at: the mesh and the `batches` of it shown, the
/// camera and the pose's skinning `rows`, the pointer, and whether faces seen
/// from behind are passed over (`cull_backs`) but for the batches
/// `two_sided` holds true for.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct FacePick<'a> {
    pub(in crate::app::model_preview) preview: &'a LoadedRenderModel,
    pub(in crate::app::model_preview) batches: Batches<'a>,
    pub(in crate::app::model_preview) camera: &'a PreviewCamera,
    pub(in crate::app::model_preview) rows: Option<&'a [[f32; 4]]>,
    pub(in crate::app::model_preview) pointer: Pos2,
    pub(in crate::app::model_preview) cull_backs: bool,
    pub(in crate::app::model_preview) two_sided: &'a dyn Fn(usize) -> bool,
}

/// How often a moving pose is picked again while the pointer and view stay
/// put: an animation repaints every frame, but its outline needs no more.
const POSE_REPICK_SECONDS: f64 = 0.1;

/// The face under the pointer ([`face_hit_under_placed`], projected), made again only when something it depends on changed:
/// a still pointer over a still model costs nothing, and a playing
/// animation repicks a few times a second rather than every frame.
pub(in crate::app::model_preview) fn face_under_cached(
    ui: &Ui,
    id: egui::Id,
    mesh: u64,
    pick: FacePick<'_>,
) -> Option<InspectedFace> {
    let FacePick {
        preview,
        batches,
        camera,
        rows,
        pointer,
        cull_backs,
        two_sided,
    } = pick;
    use std::hash::{Hash, Hasher};
    let mut pose = std::collections::hash_map::DefaultHasher::new();
    for row in rows.unwrap_or_default() {
        row.map(f32::to_bits).hash(&mut pose);
    }
    // Hashed as they are read, so neither list is copied or joined.
    let list_hash = |keep: &dyn Fn(usize) -> bool| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for batch in batch_indices(batches).filter(|&batch| keep(batch)) {
            batch.hash(&mut hasher);
        }
        hasher.finish()
    };
    let rect = camera.rect();
    let key = PickKey {
        mesh,
        batches: list_hash(&|_| true),
        view: [
            rect.min.x, rect.min.y, rect.max.x, rect.max.y,
            camera.center[0], camera.center[1], camera.center[2],
            camera.radius, camera.depth_radius, camera.yaw, camera.pitch, camera.scale,
        ]
        .map(f32::to_bits),
        perspective: camera.perspective,
        cull_backs,
        two_sided: list_hash(two_sided),
        pointer: [pointer.x.round() as i32, pointer.y.round() as i32],
        pose: pose.finish(),
    };
    let now = ui.input(|input| input.time);
    let last: Option<LastPick> = ui.data(|data| data.get_temp(id));
    if let Some(last) = &last {
        let only_posed = PickKey { pose: key.pose, ..last.key } == key;
        if last.key == key || (only_posed && now - last.at < POSE_REPICK_SECONDS) {
            return last.face.and_then(|(batch, face)| projected_face(preview, camera, rows, batch, face));
        }
    }
    // The mesh is placed again only when the view, pose or batches moved; a
    // pointer moving over a still view reuses it.
    let placement_id = id.with("placed");
    // The counts too: a mesh id names its geometry, but a guard this cheap
    // keeps a reused id from picking against another mesh's placement.
    let counts = (preview.vertices.len(), preview.indices.len());
    let reused = ui
        .data(|data| data.get_temp::<LastPlacement>(placement_id))
        .filter(|last| last.key.placement() == key.placement() && last.counts == counts)
        .map(|last| last.placed);
    let placed = reused.unwrap_or_else(|| {
        let placed = std::sync::Arc::new(PlacedMesh::new(preview, batches, camera, rows));
        ui.data_mut(|data| data.insert_temp(placement_id, LastPlacement { key, counts, placed: placed.clone() }));
        placed
    });
    let face = face_hit_under_placed(preview, &placed, batches, camera, pointer, cull_backs, two_sided);
    ui.data_mut(|data| data.insert_temp(id, LastPick { key, face, at: now }));
    face.and_then(|(batch, face)| projected_face(preview, camera, rows, batch, face))
}

/// Inspect mode's pick this pass: the face of `frame` under the pointer,
/// render, collision or physics, whichever is nearest, as the frame poses
/// it; `None` while posing a
/// skeleton, while the pointer is off the viewport or held down, or while the
/// camera settles.
pub(in crate::app::model_preview) fn pick_inspected(
    ui: &Ui,
    response: &egui::Response,
    data: &ModelPreviewData,
    posing: bool,
    frame: &ModelGpuFrame,
    camera: &PreviewCamera,
    camera_settling: bool,
) -> Option<InspectedFace> {
    let inspecting = !posing && response.hovered() && !camera_settling && !ui.input(|i| i.pointer.any_down());
    let pointer = inspecting.then(|| ui.input(|i| i.pointer.hover_pos())).flatten()?;
    // Posed as the frame draws it.
    let rows = frame.bones.as_deref().map(Vec::as_slice);
    // Faces the picture draws from both sides are picked from both.
    let two_sided = |batch: usize| !frame.batch_culls_back(batch);
    let pick = FacePick {
        preview: &frame.preview,
        batches: [&frame.visible_batches, &frame.overlay_batches],
        camera,
        rows,
        pointer,
        cull_backs: !frame.show_backfaces,
        two_sided: &two_sided,
    };
    face_under_cached(ui, response.id.with("inspect"), data.mesh_id, pick)
}

/// The inspected face drawn over the viewport `rect`: its outline, and the
/// box naming what it belongs to.
pub(in crate::app::model_preview) fn draw_inspected(
    ui: &mut Ui,
    painter: &egui::Painter,
    data: &ModelPreviewData,
    face: &InspectedFace,
    rect: egui::Rect,
) {
    draw_face_outline(painter, &data.model, face);
    draw_face_details(ui, data, face, rect);
}

/// The hovered face's outline in its layer's colour (the render model's
/// green, collision's pink, physics' red), over a dark one so it reads on
/// any surface.
pub(in crate::app::model_preview) fn draw_face_outline(
    painter: &egui::Painter,
    preview: &LoadedRenderModel,
    face: &InspectedFace,
) {
    let [r, g, b] = match preview.batches.get(face.batch).map(|batch| batch.layer) {
        Some(RenderModelLayer::Collision) => COLLISION_COLOR,
        Some(RenderModelLayer::Physics) => PHYSICS_COLOR,
        _ => RENDER_FACE_COLOR,
    };
    let closed = vec![face.corners[0], face.corners[1], face.corners[2], face.corners[0]];
    painter.line(closed.clone(), Stroke::new(3.5_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 170)));
    painter.line(closed, Stroke::new(1.75_f32, Color32::from_rgb(r, g, b)));
}

/// Collision and physics: drawn see-through over the model, both sides.
fn is_overlay(layer: RenderModelLayer) -> bool {
    matches!(layer, RenderModelLayer::Collision | RenderModelLayer::Physics)
}

/// What the box's second line names.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app::model_preview) enum FaceMaterial<'a> {
    /// A render face's shader: its file name, and its group.
    Shader(&'a str, u32),
    /// A collision face's material, by name.
    Collision(&'a str),
}

/// What the box says of a face: the layer it is in, its permutation and
/// region (a physics model has neither of its own), and its shader or
/// collision material. `None` for a batch not in the preview.
pub(in crate::app::model_preview) fn face_details<'a>(
    preview: &'a LoadedRenderModel,
    face: &InspectedFace,
) -> Option<(RenderModelLayer, String, Option<FaceMaterial<'a>>)> {
    let batch = preview.batches.get(face.batch)?;
    if batch.layer == RenderModelLayer::Physics {
        return Some((batch.layer, "Physics Model".to_owned(), None));
    }
    let part = [batch.permutation_name.as_str(), batch.region_name.as_str()]
        .into_iter()
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let material = preview.materials.get(usize::from(batch.material_index)).and_then(|material| {
        if !material.surface.is_empty() {
            Some(FaceMaterial::Collision(&material.surface))
        } else if !material.shader_path.is_empty() {
            let name = material.shader_path.rsplit('\\').next().unwrap_or(&material.shader_path);
            Some(FaceMaterial::Shader(name, material.shader_group))
        } else {
            None
        }
    });
    Some((batch.layer, part, material))
}

/// The box in the viewport's bottom-left corner naming the hovered face: its
/// model's icon (render, collision or physics) by its permutation and
/// region, then its shader's icon by its name, or for collision, the
/// material effects icon by its collision material.
pub(in crate::app::model_preview) fn draw_face_details(
    ui: &mut Ui,
    data: &ModelPreviewData,
    face: &InspectedFace,
    viewport: egui::Rect,
) {
    let Some((layer, part, material)) = face_details(&data.model, face) else {
        return;
    };
    let game = data.model.game;
    let model_group = u32::from_be_bytes(match layer {
        RenderModelLayer::Collision => *b"coll",
        RenderModelLayer::Physics => *b"phmo",
        _ if game == Some(GameId::HaloCe) => *b"mod2",
        _ => *b"mode",
    });
    let mut lines = vec![(tag_icon(Some(model_group), game), part)];
    match material {
        Some(FaceMaterial::Shader(name, group)) => lines.push((tag_icon(Some(group), game), name.to_owned())),
        Some(FaceMaterial::Collision(name)) => lines.push((MATERIAL_EFFECTS_ICON, name.to_owned())),
        None => {}
    }
    let font = egui::FontId::proportional(12.0);
    let galleys = lines
        .into_iter()
        .map(|(icon, text)| (icon, ui.painter().layout_no_wrap(text, font.clone(), text_dark())))
        .collect::<Vec<_>>();
    let (pad, icon, gap, row) = (6.0, 14.0, 6.0, 18.0);
    let text_width = galleys.iter().map(|(_, galley)| galley.size().x).fold(0.0, f32::max);
    let size = egui::vec2(pad + icon + gap + text_width + pad, pad * 2.0 + row * galleys.len() as f32);
    let rect = egui::Rect::from_min_size(egui::pos2(viewport.left() + 8.0, viewport.bottom() - 8.0 - size.y), size);
    // Cut off at the viewport's edge in a very narrow card.
    let mut clipped = ui.new_child(egui::UiBuilder::new().max_rect(viewport));
    clipped.set_clip_rect(viewport.intersect(clipped.clip_rect()));
    let painter = clipped.painter().clone();
    painter.rect(rect, 5.0, foundation_group_bg(), Stroke::new(1.0_f32, foundation_group_edge()), egui::StrokeKind::Inside);
    for (line, (line_icon, galley)) in galleys.into_iter().enumerate() {
        let center_y = rect.top() + pad + row * (line as f32 + 0.5);
        let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + pad + icon * 0.5, center_y), egui::Vec2::splat(icon));
        tag_icon_image(clipped.ctx(), line_icon, icon)
            .fit_to_exact_size(icon_rect.size())
            .paint_at(&clipped, icon_rect);
        painter.galley(egui::pos2(icon_rect.right() + gap, center_y - galley.size().y * 0.5), galley, text_dark());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::models::models::{RenderModelBatch, RenderModelMaterial, RenderModelVertex};

    fn vertex(position: [f32; 3]) -> RenderModelVertex {
        RenderModelVertex { position, ..Default::default() }
    }

    /// A pick of batches 0 and 1, both sides of every face.
    fn test_pick<'a>(
        preview: &'a LoadedRenderModel,
        camera: &'a PreviewCamera,
        rows: Option<&'a [[f32; 4]]>,
        pointer: Pos2,
    ) -> FacePick<'a> {
        FacePick { preview, batches: [&[0, 1], &[]], camera, rows, pointer, cull_backs: false, two_sided: &|_| false }
    }

    /// Two squares facing the camera, one behind the other, each its own
    /// batch: the pointer over both finds the nearer.
    fn two_squares() -> LoadedRenderModel {
        // The preview's camera looks along +y; x runs right and z up.
        let square = |y: f32| {
            [
                vertex([-1.0, y, -1.0]),
                vertex([1.0, y, -1.0]),
                vertex([1.0, y, 1.0]),
                vertex([-1.0, y, 1.0]),
            ]
        };
        let mut vertices = square(1.0).to_vec();
        vertices.extend(square(-1.0));
        let quad = |base: u32| [base, base + 1, base + 2, base, base + 2, base + 3];
        let mut indices = quad(0).to_vec();
        indices.extend(quad(4));
        let batch = |start: u32, permutation: &str, material_index: u16| RenderModelBatch {
            region_name: "helmet".into(),
            permutation_name: permutation.into(),
            material_index,
            index_start: start,
            index_count: 6,
            ..Default::default()
        };
        let material = |path: &str| RenderModelMaterial {
            shader_path: path.into(),
            shader_group: u32::from_be_bytes(*b"rmsh"),
            ..Default::default()
        };
        LoadedRenderModel {
            vertices,
            indices,
            batches: vec![batch(0, "far", 0), batch(6, "near", 1)],
            materials: vec![material("objects\\far"), material("objects\\characters\\masterchief\\shaders\\masterchief")],
            bounds_min: [-1.0; 3],
            bounds_max: [1.0; 3],
            ..Default::default()
        }
    }

    fn camera(perspective: bool) -> PreviewCamera {
        PreviewCamera(blam_sim::camera::orbiting_camera::OrbitingCamera {
            viewport: crate::app::model_preview::viewport::camera::viewport_of(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 200.0))),
            center: [0.0; 3],
            radius: 3.0,
            depth_radius: 4.0,
            yaw: 0.0,
            pitch: 0.0,
            scale: 1.0,
            perspective,
        })
    }

    #[test]
    fn the_nearest_face_under_the_pointer_is_found() {
        let preview = two_squares();
        for perspective in [false, true] {
            let camera = camera(perspective);
            let face = face_under(&preview, &[0, 1], &camera, None, egui::pos2(100.0, 100.0), false, &[])
                .expect("a face under the middle");
            assert_eq!(face.batch, 1, "perspective {perspective}");
            // Off the squares, nothing.
            assert_eq!(face_under(&preview, &[0, 1], &camera, None, egui::pos2(2.0, 2.0), false, &[]), None);
            // The far square alone, when it is all there is.
            let far = face_under(&preview, &[0], &camera, None, egui::pos2(100.0, 100.0), false, &[]);
            assert_eq!(far.map(|face| face.batch), Some(0));
        }
    }

    #[test]
    fn a_pick_is_kept_until_what_it_was_made_against_changes() {
        let preview = two_squares();
        // Nothing to pick in this one: a pick that comes back anyway was kept.
        let mut empty = two_squares();
        empty.indices.clear();
        let camera = camera(false);
        let context = egui::Context::default();
        let id = egui::Id::NULL.with("inspect");
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let moved = [[1.0, 0.0, 0.0, 0.5], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let pick = |time: f64, preview: &LoadedRenderModel, rows: &[[f32; 4]], pointer: Pos2| {
            let mut found = None;
            let input = egui::RawInput { time: Some(time), ..Default::default() };
            let mut output = context.run_ui(input, |ui| {
                found = face_under_cached(ui, id, 1, test_pick(preview, &camera, Some(rows), pointer));
            });
            output.textures_delta.clear();
            found.map(|face| face.batch)
        };
        let middle = egui::pos2(100.0, 100.0);
        assert_eq!(pick(1.0, &preview, &identity, middle), Some(1));
        // The same pointer, view and pose: the last pick stands.
        assert_eq!(pick(1.02, &empty, &identity, middle), Some(1));
        // A pose moving under a still pointer is picked again only now and then.
        assert_eq!(pick(1.05, &empty, &moved, middle), Some(1));
        assert_eq!(pick(1.2, &empty, &moved, middle), None);
        // The pointer moved: picked again at once.
        assert_eq!(pick(1.21, &preview, &moved, egui::pos2(101.0, 100.0)), Some(1));
        assert_eq!(pick(1.22, &empty, &moved, middle), None);
        // A move of less than a point finds the same face.
        assert_eq!(pick(1.23, &preview, &moved, egui::pos2(102.0, 100.0)), Some(1));
        assert_eq!(pick(1.24, &empty, &moved, egui::pos2(102.3, 99.8)), Some(1));
    }

    /// A pointer moving over a still view picks against the mesh as it was
    /// placed for that view: the vertices are not placed again. Moved away
    /// under the same mesh id, they are still found where they were placed.
    #[test]
    fn a_pointer_move_reuses_the_placed_mesh() {
        let preview = two_squares();
        let mut gone = two_squares();
        gone.vertices.iter_mut().for_each(|vertex| vertex.position[0] += 1000.0);
        let camera = camera(false);
        let context = egui::Context::default();
        let id = egui::Id::NULL.with("inspect");
        let pick = |time: f64, preview: &LoadedRenderModel, pointer: Pos2| {
            let mut found = None;
            let input = egui::RawInput { time: Some(time), ..Default::default() };
            let mut output = context.run_ui(input, |ui| {
                found = face_under_cached(ui, id, 1, test_pick(preview, &camera, None, pointer));
            });
            output.textures_delta.clear();
            found.map(|face| face.batch)
        };
        assert_eq!(pick(1.0, &preview, egui::pos2(100.0, 100.0)), Some(1));
        assert_eq!(pick(1.1, &gone, egui::pos2(101.0, 100.0)), Some(1), "the mesh was placed again");
        // The premise: placed afresh, the moved vertices are nowhere near.
        assert_eq!(face_under(&gone, &[0, 1], &camera, None, egui::pos2(101.0, 100.0), false, &[]), None);
    }

    /// The slab test: a box ahead on the line is met, one beside it is not, and
    /// one wholly nearer than the near plane is not.
    #[test]
    fn a_line_meets_only_the_boxes_it_passes_through() {
        let (origin, direction) = ([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let ahead = ([-1.0, 5.0, -1.0], [1.0, 6.0, 1.0]);
        let beside = ([2.0, 5.0, -1.0], [3.0, 6.0, 1.0]);
        let behind = ([-1.0, -6.0, -1.0], [1.0, -5.0, 1.0]);
        assert!(line_meets_box(origin, direction, f32::NEG_INFINITY, ahead));
        assert!(!line_meets_box(origin, direction, f32::NEG_INFINITY, beside));
        assert!(line_meets_box(origin, direction, f32::NEG_INFINITY, behind));
        assert!(!line_meets_box(origin, direction, 0.0, behind));
        // Slanted, as a perspective ray is.
        assert!(line_meets_box(origin, [0.5, 1.0, 0.0], 0.0, ([2.0, 5.0, -1.0], [3.0, 6.0, 1.0])));
    }

    /// Culling passes over the render model's faces turned away, as the picture
    /// leaves them out, and keeps those facing the camera; without it both are
    /// candidates. The near square faces the camera; wound the other way it
    /// faces away. (The test this replaces compared culling with itself and
    /// could not fail.)
    #[test]
    fn culled_faces_are_passed_over() {
        let facing = two_squares();
        let mut away = two_squares();
        for face in away.indices.as_chunks_mut::<3>().0 {
            face.swap(1, 2);
        }
        let pointer = egui::pos2(100.0, 100.0);
        for perspective in [false, true] {
            let camera = camera(perspective);
            let pick = |preview: &LoadedRenderModel, cull| face_under(preview, &[1], &camera, None, pointer, cull, &[]);
            assert!(pick(&facing, true).is_some(), "a face towards the camera was culled ({perspective})");
            assert!(pick(&away, true).is_none(), "a face turned away was picked with culling on ({perspective})");
            assert!(pick(&away, false).is_some(), "a face turned away was missed with culling off ({perspective})");
        }
    }

    /// A face turned away whose material draws both sides is picked, as the
    /// picture draws it, with culling on: hovering the back of a leaf names the
    /// leaf, not what is behind it.
    #[test]
    fn a_two_sided_materials_back_is_picked_with_culling_on() {
        let mut away = two_squares();
        for face in away.indices.as_chunks_mut::<3>().0 {
            face.swap(1, 2);
        }
        let camera = camera(false);
        let pointer = egui::pos2(100.0, 100.0);
        let culled = face_under(&away, &[0, 1], &camera, None, pointer, true, &[]);
        assert_eq!(culled, None, "the premise: both squares are turned away and culled");
        let face = face_under(&away, &[0, 1], &camera, None, pointer, true, &[1]);
        assert_eq!(face.map(|face| face.batch), Some(1), "the two-sided batch's back was passed over");
    }

    /// A face reaching behind the eye -- a floor under the pointer in a close-up
    /// -- is clipped at the near plane, as the GPU clips it, and picked where it
    /// shows. Projecting its corners first threw the whole face away.
    #[test]
    fn a_face_reaching_behind_the_eye_is_picked_where_it_shows() {
        let camera = camera(true);
        let behind = -camera.eye_distance() * 4.0;
        let preview = LoadedRenderModel {
            vertices: vec![vertex([-5.0, 2.0, -0.5]), vertex([5.0, 2.0, -0.5]), vertex([0.0, behind, -0.5])],
            indices: vec![0, 1, 2],
            batches: vec![RenderModelBatch { index_count: 3, ..Default::default() }],
            materials: vec![RenderModelMaterial::default()],
            bounds_min: [-1.0; 3],
            bounds_max: [1.0; 3],
            ..Default::default()
        };
        assert!(
            !camera.project_with_depth(preview.vertices[2].position).0.in_front,
            "the third corner is not behind the eye, so this tests nothing"
        );
        // Below the middle of the view, on the floor in front of the camera.
        let face = face_under(&preview, &[0], &camera, None, egui::pos2(100.0, 140.0), false, &[]);
        assert_eq!(face.map(|face| face.batch), Some(0), "the floor under the pointer was not picked");
    }

    #[test]
    fn collision_on_top_is_picked_and_drawn_both_sides() {
        let mut preview = two_squares();
        // The near square is collision now: nearer than the render one, it
        // wins, and culling never passes it over.
        preview.batches[1].layer = RenderModelLayer::Collision;
        let camera = camera(false);
        let pointer = egui::pos2(100.0, 100.0);
        for cull in [false, true] {
            let face = face_under(&preview, &[0, 1], &camera, None, pointer, cull, &[]);
            assert_eq!(face.map(|face| face.batch), Some(1), "cull {cull}");
        }
        // A physics outline's index pairs are never faces.
        preview.batches[1].layer = RenderModelLayer::Physics;
        preview.batches[1].outline = BatchOutline::Lines;
        let face = face_under(&preview, &[0, 1], &camera, None, pointer, false, &[]);
        assert_eq!(face.map(|face| face.batch), Some(0));
    }

    #[test]
    fn the_details_name_the_part_and_its_shader() {
        let preview = two_squares();
        let face = InspectedFace { batch: 1, corners: [Pos2::ZERO; 3] };
        let (layer, part, shader) = face_details(&preview, &face).expect("details");
        assert_eq!(layer, RenderModelLayer::Render);
        assert_eq!(part, "near helmet");
        assert_eq!(shader, Some(FaceMaterial::Shader("masterchief", u32::from_be_bytes(*b"rmsh"))));
        // A collision face names its material, not a shader.
        let mut preview = preview;
        preview.materials[1].surface = "cyborg_armor".to_owned();
        let (_, _, material) = face_details(&preview, &face).expect("details");
        assert_eq!(material, Some(FaceMaterial::Collision("cyborg_armor")));
    }
}
