//! Inspect mode: the face under the pointer, outlined, and what it belongs
//! to in a box in the viewport's bottom-left corner, as the bitmap preview
//! names the pixel under it.

use super::super::{BatchOutline, ModelPreviewData, ModelPreviewLayer, PreviewCamera, RenderModelPreview};
use crate::app::ui_kit::style::{foundation_group_bg, foundation_group_edge, text_dark};
use super::super::load::derived::{COLLISION_COLOR, PHYSICS_COLOR};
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

/// A vertex as the vertex shader places it: skinned by `rows` (three rows
/// of an affine matrix per node) by its weights over their sum, or where
/// the tag put it while nothing animates.
fn skinned_position(position: [f32; 3], indices: [f32; 4], weights: [f32; 4], rows: Option<&[[f32; 4]]>) -> [f32; 3] {
    let Some(rows) = rows else {
        return position;
    };
    let total: f32 = weights.iter().sum();
    if total <= 0.0001 {
        return position;
    }
    let mut result = [0.0; 3];
    for (&index, &weight) in indices.iter().zip(&weights) {
        if weight <= 0.0 {
            continue;
        }
        let start = (index + 0.5) as usize * 3;
        let Some(matrix) = rows.get(start..start + 3) else {
            continue;
        };
        for axis in 0..3 {
            result[axis] += weight
                * (matrix[axis][0] * position[0]
                    + matrix[axis][1] * position[1]
                    + matrix[axis][2] * position[2]
                    + matrix[axis][3]);
        }
    }
    result.map(|axis| axis / total)
}

/// The nearest face of `batches` under `pointer`, or `None` where the
/// pointer is over none: render, collision and physics alike, whichever is
/// nearest the camera. With `cull_backs`, the render model's faces turned
/// away are passed over, as the picture leaves them out; collision and
/// physics draw both sides, so theirs never are. A physics model's outline
/// (index pairs, not faces) is never picked.
pub(in crate::app::model_preview) fn face_under(
    preview: &RenderModelPreview,
    batches: &[usize],
    camera: &PreviewCamera,
    rows: Option<&[[f32; 4]]>,
    pointer: Pos2,
    cull_backs: bool,
) -> Option<InspectedFace> {
    // Each vertex placed once, the first time a face needs it: its spot on
    // screen, and its depth and 1/w to find how near a point of a face is.
    let mut placed: Vec<Option<Option<(Pos2, f32, f32)>>> = vec![None; preview.vertices.len()];
    let mut place = |index: u32| -> Option<(Pos2, f32, f32)> {
        let slot = placed.get_mut(index as usize)?;
        *slot.get_or_insert_with(|| {
            let vertex = &preview.vertices[index as usize];
            let point = skinned_position(vertex.position, vertex.node_indices, vertex.node_weights, rows);
            let (projected, depth, w) = camera.project_with_depth(point);
            projected.in_front.then_some((projected.pos, depth, 1.0 / w))
        })
    };
    let mut nearest: Option<(f32, InspectedFace)> = None;
    for &batch_index in batches {
        let Some(batch) = preview.batches.get(batch_index) else {
            continue;
        };
        if batch.outline == BatchOutline::Lines {
            continue;
        }
        let cull = cull_backs && !is_overlay(batch.layer);
        let start = batch.index_start as usize;
        let end = (start + batch.index_count as usize).min(preview.indices.len());
        let Some(indices) = preview.indices.get(start..end) else {
            continue;
        };
        for face in indices.as_chunks::<3>().0 {
            let (Some(a), Some(b), Some(c)) = (place(face[0]), place(face[1]), place(face[2])) else {
                continue;
            };
            // Twice the signed area on screen, y down: the picture's front
            // faces wind counterclockwise with y up, so negative here.
            let area = (b.0.x - a.0.x) * (c.0.y - a.0.y) - (c.0.x - a.0.x) * (b.0.y - a.0.y);
            if area.abs() <= f32::EPSILON || (cull && area > 0.0) {
                continue;
            }
            let Some([wa, wb, wc]) = barycentric(pointer, a.0, b.0, c.0, area) else {
                continue;
            };
            // Depth over w is even across the screen, as is 1/w.
            let inverse_w = wa * a.2 + wb * b.2 + wc * c.2;
            let depth = (wa * a.1 * a.2 + wb * b.1 * b.2 + wc * c.1 * c.2) / inverse_w;
            if nearest.is_none_or(|(closest, _)| depth < closest) {
                nearest = Some((depth, InspectedFace { batch: batch_index, corners: [a.0, b.0, c.0] }));
            }
        }
    }
    nearest.map(|(_, face)| face)
}

/// What a pick was made against: the mesh, the batches drawn, the view,
/// the pose (hashed) and the pointer. The same again finds the same face.
#[derive(Clone, PartialEq)]
struct PickKey {
    mesh: u64,
    batches: Vec<usize>,
    view: [u32; 12],
    perspective: bool,
    cull_backs: bool,
    pointer: Pos2,
    pose: u64,
}

/// The last pick, its key, and when it was made.
#[derive(Clone)]
struct LastPick {
    key: PickKey,
    face: Option<InspectedFace>,
    at: f64,
}

/// How often a moving pose is picked again while the pointer and view stay
/// put: an animation repaints every frame, but its outline needs no more.
const POSE_REPICK_SECONDS: f64 = 0.1;

/// [`face_under`], made again only when something it depends on changed:
/// a still pointer over a still model costs nothing, and a playing
/// animation repicks a few times a second rather than every frame.
#[allow(clippy::too_many_arguments)]
pub(in crate::app::model_preview) fn face_under_cached(
    ui: &Ui,
    id: egui::Id,
    mesh: u64,
    preview: &RenderModelPreview,
    batches: &[usize],
    camera: &PreviewCamera,
    rows: Option<&[[f32; 4]]>,
    pointer: Pos2,
    cull_backs: bool,
) -> Option<InspectedFace> {
    use std::hash::{Hash, Hasher};
    let mut pose = std::collections::hash_map::DefaultHasher::new();
    for row in rows.unwrap_or_default() {
        row.map(f32::to_bits).hash(&mut pose);
    }
    let rect = camera.rect;
    let key = PickKey {
        mesh,
        batches: batches.to_vec(),
        view: [
            rect.min.x, rect.min.y, rect.max.x, rect.max.y,
            camera.center[0], camera.center[1], camera.center[2],
            camera.radius, camera.depth_radius, camera.yaw, camera.pitch, camera.scale,
        ]
        .map(f32::to_bits),
        perspective: camera.perspective,
        cull_backs,
        pointer,
        pose: pose.finish(),
    };
    let now = ui.input(|input| input.time);
    let last: Option<LastPick> = ui.data(|data| data.get_temp(id));
    if let Some(last) = &last {
        let only_posed = PickKey { pose: key.pose, ..last.key.clone() } == key;
        if last.key == key || (only_posed && now - last.at < POSE_REPICK_SECONDS) {
            return last.face;
        }
    }
    let face = face_under(preview, batches, camera, rows, pointer, cull_backs);
    ui.data_mut(|data| data.insert_temp(id, LastPick { key, face, at: now }));
    face
}

/// `point`'s weights over the corners of the triangle `a b c`, twice whose
/// signed area is `area`, or `None` outside it.
fn barycentric(point: Pos2, a: Pos2, b: Pos2, c: Pos2, area: f32) -> Option<[f32; 3]> {
    let edge = |from: Pos2, to: Pos2| (to.x - from.x) * (point.y - from.y) - (point.x - from.x) * (to.y - from.y);
    let wa = edge(b, c) / area;
    let wb = edge(c, a) / area;
    let wc = edge(a, b) / area;
    (wa >= 0.0 && wb >= 0.0 && wc >= 0.0).then_some([wa, wb, wc])
}

/// The hovered face's outline in its layer's colour (the render model's
/// green, collision's pink, physics' red), over a dark one so it reads on
/// any surface.
pub(in crate::app::model_preview) fn draw_face_outline(
    painter: &egui::Painter,
    preview: &RenderModelPreview,
    face: &InspectedFace,
) {
    let [r, g, b] = match preview.batches.get(face.batch).map(|batch| batch.layer) {
        Some(ModelPreviewLayer::Collision) => COLLISION_COLOR,
        Some(ModelPreviewLayer::Physics) => PHYSICS_COLOR,
        _ => RENDER_FACE_COLOR,
    };
    let closed = vec![face.corners[0], face.corners[1], face.corners[2], face.corners[0]];
    painter.line(closed.clone(), Stroke::new(3.5_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 170)));
    painter.line(closed, Stroke::new(1.75_f32, Color32::from_rgb(r, g, b)));
}

/// Collision and physics: drawn see-through over the model, both sides.
fn is_overlay(layer: ModelPreviewLayer) -> bool {
    matches!(layer, ModelPreviewLayer::Collision | ModelPreviewLayer::Physics)
}

/// What the box's second line names.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app::model_preview) enum FaceMaterial {
    /// A render face's shader: its file name, and its group.
    Shader(String, u32),
    /// A collision face's material, by name.
    Collision(String),
}

/// What the box says of a face: the layer it is in, its permutation and
/// region (a physics model has neither of its own), and its shader or
/// collision material. `None` for a batch not in the preview.
pub(in crate::app::model_preview) fn face_details(
    preview: &RenderModelPreview,
    face: &InspectedFace,
) -> Option<(ModelPreviewLayer, String, Option<FaceMaterial>)> {
    let batch = preview.batches.get(face.batch)?;
    if batch.layer == ModelPreviewLayer::Physics {
        return Some((batch.layer, "Physics Model".to_owned(), None));
    }
    let part = [batch.permutation_name.as_str(), batch.region_name.as_str()]
        .into_iter()
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let material = preview.materials.get(usize::from(batch.material_index)).and_then(|material| {
        if !material.surface.is_empty() {
            Some(FaceMaterial::Collision(material.surface.clone()))
        } else if !material.shader_path.is_empty() {
            let name = material.shader_path.rsplit('\\').next().unwrap_or(&material.shader_path);
            Some(FaceMaterial::Shader(name.to_owned(), material.shader_group))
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
    let Some((layer, part, material)) = face_details(&data.preview, face) else {
        return;
    };
    let game = data.preview.game;
    let model_group = u32::from_be_bytes(match layer {
        ModelPreviewLayer::Collision => *b"coll",
        ModelPreviewLayer::Physics => *b"phmo",
        _ if game == Some(GameId::HaloCe) => *b"mod2",
        _ => *b"mode",
    });
    let mut lines = vec![(tag_icon(Some(model_group), game), part)];
    match material {
        Some(FaceMaterial::Shader(name, group)) => lines.push((tag_icon(Some(group), game), name)),
        Some(FaceMaterial::Collision(name)) => lines.push((MATERIAL_EFFECTS_ICON, name)),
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
    use crate::app::model_preview::{RenderModelPreviewBatch, RenderModelPreviewMaterial, RenderModelPreviewVertex};

    fn vertex(position: [f32; 3]) -> RenderModelPreviewVertex {
        RenderModelPreviewVertex { position, ..Default::default() }
    }

    #[test]
    fn skinning_follows_the_shader() {
        // Node 1 moves everything one unit along x; node 0 stays put.
        let rows = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let half = skinned_position([0.0; 3], [0.0, 1.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0], Some(&rows));
        assert_eq!(half, [0.5, 0.0, 0.0]);
        let unweighted = skinned_position([2.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0; 4], Some(&rows));
        assert_eq!(unweighted, [2.0, 0.0, 0.0]);
        assert_eq!(skinned_position([3.0; 3], [1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], None), [3.0; 3]);
    }

    #[test]
    fn barycentric_weights_inside_and_out() {
        let (a, b, c) = (egui::pos2(0.0, 0.0), egui::pos2(10.0, 0.0), egui::pos2(0.0, 10.0));
        let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
        let inside = barycentric(egui::pos2(2.0, 2.0), a, b, c, area).expect("inside");
        assert!((inside.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!(barycentric(egui::pos2(8.0, 8.0), a, b, c, area).is_none());
    }

    /// Two squares facing the camera, one behind the other, each its own
    /// batch: the pointer over both finds the nearer.
    fn two_squares() -> RenderModelPreview {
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
        let batch = |start: u32, permutation: &str, material_index: u16| RenderModelPreviewBatch {
            region_name: "helmet".into(),
            permutation_name: permutation.into(),
            material_index,
            index_start: start,
            index_count: 6,
            ..Default::default()
        };
        let material = |path: &str| RenderModelPreviewMaterial {
            shader_path: path.into(),
            shader_group: u32::from_be_bytes(*b"rmsh"),
            ..Default::default()
        };
        RenderModelPreview {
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
        PreviewCamera {
            rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 200.0)),
            center: [0.0; 3],
            radius: 3.0,
            depth_radius: 4.0,
            yaw: 0.0,
            pitch: 0.0,
            scale: 1.0,
            perspective,
        }
    }

    #[test]
    fn the_nearest_face_under_the_pointer_is_found() {
        let preview = two_squares();
        for perspective in [false, true] {
            let camera = camera(perspective);
            let face = face_under(&preview, &[0, 1], &camera, None, egui::pos2(100.0, 100.0), false)
                .expect("a face under the middle");
            assert_eq!(face.batch, 1, "perspective {perspective}");
            // Off the squares, nothing.
            assert_eq!(face_under(&preview, &[0, 1], &camera, None, egui::pos2(2.0, 2.0), false), None);
            // The far square alone, when it is all there is.
            let far = face_under(&preview, &[0], &camera, None, egui::pos2(100.0, 100.0), false);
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
        let pick = |time: f64, preview: &RenderModelPreview, rows: &[[f32; 4]], pointer: Pos2| {
            let mut found = None;
            let input = egui::RawInput { time: Some(time), ..Default::default() };
            let mut output = context.run_ui(input, |ui| {
                found = face_under_cached(ui, id, 1, preview, &[0, 1], &camera, Some(rows), pointer, false);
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
    }

    #[test]
    fn culled_faces_are_passed_over() {
        let preview = two_squares();
        let camera = camera(false);
        let pointer = egui::pos2(100.0, 100.0);
        let shown = face_under(&preview, &[1], &camera, None, pointer, false).expect("the near square");
        let area = |[a, b, c]: [Pos2; 3]| (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
        // Whichever way the square winds, culling keeps it only facing us.
        let culled = face_under(&preview, &[1], &camera, None, pointer, true);
        assert_eq!(culled.is_some(), area(shown.corners) < 0.0);
    }

    #[test]
    fn collision_on_top_is_picked_and_drawn_both_sides() {
        let mut preview = two_squares();
        // The near square is collision now: nearer than the render one, it
        // wins, and culling never passes it over.
        preview.batches[1].layer = ModelPreviewLayer::Collision;
        let camera = camera(false);
        let pointer = egui::pos2(100.0, 100.0);
        for cull in [false, true] {
            let face = face_under(&preview, &[0, 1], &camera, None, pointer, cull);
            assert_eq!(face.map(|face| face.batch), Some(1), "cull {cull}");
        }
        // A physics outline's index pairs are never faces.
        preview.batches[1].layer = ModelPreviewLayer::Physics;
        preview.batches[1].outline = BatchOutline::Lines;
        let face = face_under(&preview, &[0, 1], &camera, None, pointer, false);
        assert_eq!(face.map(|face| face.batch), Some(0));
    }

    #[test]
    fn the_details_name_the_part_and_its_shader() {
        let preview = two_squares();
        let face = InspectedFace { batch: 1, corners: [Pos2::ZERO; 3] };
        let (layer, part, shader) = face_details(&preview, &face).expect("details");
        assert_eq!(layer, ModelPreviewLayer::Render);
        assert_eq!(part, "near helmet");
        assert_eq!(shader, Some(FaceMaterial::Shader("masterchief".to_owned(), u32::from_be_bytes(*b"rmsh"))));
        // A collision face names its material, not a shader.
        let mut preview = preview;
        preview.materials[1].surface = "cyborg_armor".to_owned();
        let (_, _, material) = face_details(&preview, &face).expect("details");
        assert_eq!(material, Some(FaceMaterial::Collision("cyborg_armor".to_owned())));
    }
}
