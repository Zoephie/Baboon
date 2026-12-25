//! Object helpers kept by kind. The world renderer paints their geometry;
//! only the currently hovered names leave this module as text.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

use blam_render::main::preview_load::LoadedPreview;
use blam_render::render::render_debug::{OverlayInput, OverlayLines, OverlayMesh, OverlaySource};
use blam_render::render::render_studio::grid_overlay;
use blam_render::render::render_world::WorldId;
use blam_sim::animations::animation_pose::{WeightRule, skin_point};
use blam_sim::geometry::derived_geometry::{COLLISION_COLOR, PHYSICS_COLOR};
use blam_sim::models::models::{BatchOutline, LoadedRenderModel, ModelErrorPrimitive, RenderModelLayer};
use blam_sim::objects::object_states::ObjectState;
use blam_sim::render::render_view::View;
use blam_sim::tag_files::object_load::{LayerMask, visible_batches};
use blam_tags::math::intersections::{line_box, line_triangle};
use blam_tags::math::matrix_math::{affine_inverse, compose, transform_point, transform_vector};
use blam_tags::math::real_math::Aabb;
use eframe::egui::{Color32, Pos2};

use crate::app::model_preview::next::host::view::Eye;
use crate::app::model_preview::state::ModelPreviewState;
use crate::app::ui_kit::style::foundation_group_bg;

use super::bounds::{self, BoundingSphere};
use super::errors::{self, ErrorShape};
use super::markers::{self, MarkerAxes};
use super::pose_gizmo::{ROOT, nodes_of};

const BONE: [u8; 4] = [255, 204, 0, 255];
const PIN: [u8; 4] = [255, 140, 40, 255];

#[derive(Clone, Debug, PartialEq)]
pub struct HelperText {
    pub at: [f32; 3],
    pub text: Arc<str>,
    pub color: Color32,
}

struct Kept<K, V> {
    key: Option<K>,
    value: V,
}

impl<K, V: Default> Default for Kept<K, V> {
    fn default() -> Self {
        Self { key: None, value: V::default() }
    }
}

impl<K: PartialEq, V: Default> Kept<K, V> {
    fn update(&mut self, key: Option<K>, build: impl FnOnce(&K) -> V) -> bool {
        if self.key == key {
            return false;
        }
        self.value = key.as_ref().map_or_else(V::default, build);
        self.key = key;
        true
    }
}

struct Identity<T: ?Sized>(Weak<T>);

impl<T: ?Sized> Identity<T> {
    fn of(value: &Arc<T>) -> Self {
        Self(Arc::downgrade(value))
    }
}

impl<T: ?Sized> PartialEq for Identity<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

#[derive(PartialEq)]
struct RootKey {
    world: WorldId,
    transform: [f32; 12],
    pose: Option<Identity<[[f32; 4]]>>,
    permutations: Identity<[Option<u16>]>,
}

impl RootKey {
    fn of(loaded: &LoadedPreview, row: &ObjectState) -> Self {
        Self { world: loaded.world.id, transform: row.transform, pose: row.pose.as_ref().map(Identity::of), permutations: Identity::of(&row.permutations) }
    }
}

#[derive(PartialEq)]
struct ArmatureKey {
    root: RootKey,
    view: View,
    zoom: f32,
    posing: bool,
    active: Option<usize>,
    selected: BTreeSet<usize>,
    pins: Vec<usize>,
}

#[derive(PartialEq)]
struct MarkerKey {
    root: RootKey,
    view: View,
    zoom: f32,
    filter: String,
}

#[derive(PartialEq)]
struct ShapeKey {
    mesh: Identity<LoadedRenderModel>,
    root: RootKey,
    layer: u32,
    instances: u128,
}

#[derive(PartialEq)]
struct ErrorKey {
    reports: Identity<[ModelErrorPrimitive]>,
    root: RootKey,
    non_critical: bool,
    collision: bool,
    physics: bool,
    render: bool,
    lod: bool,
    imposter: bool,
}

#[derive(Default)]
struct Shapes {
    lines: OverlayLines,
    meshes: Vec<OverlayMesh>,
    errors: Vec<ErrorShape>,
    bounds: Option<Aabb>,
    surfaces: Vec<Vec<SurfaceRange>>,
}

struct SurfaceRange {
    first: usize,
    name: Arc<str>,
}

#[derive(Default)]
struct SurfaceBatch {
    indices: Vec<u32>,
    ranges: Vec<SurfaceRange>,
}

#[derive(Clone, Copy, PartialEq)]
struct FaceOutline {
    corners: [[f32; 3]; 3],
    color: [u8; 4],
}

#[derive(PartialEq)]
struct HelperPick {
    revision: u64,
    view: View,
    pointer: Pos2,
    limit: f32,
}

struct HelperHit {
    outline: FaceOutline,
    name: HelperText,
    distance: f32,
}

#[derive(Default)]
struct Armature {
    joints: Vec<HelperText>,
    lines: OverlayLines,
}

#[derive(Default)]
pub struct ObjectHelpers {
    overlay: Arc<OverlayInput>,
    texts: Arc<[HelperText]>,
    backdrop: Option<Color32>,
    grid: Kept<(Aabb, [f32; 3]), Option<Arc<OverlayLines>>>,
    bounds: Kept<BoundingSphere, OverlayLines>,
    armature: Kept<ArmatureKey, Armature>,
    markers: Kept<MarkerKey, (OverlayLines, Vec<MarkerAxes>)>,
    collision: Kept<ShapeKey, Shapes>,
    physics: Kept<ShapeKey, Shapes>,
    errors: Kept<ErrorKey, Shapes>,
    shapes_revision: u64,
    helper_hit: Kept<HelperPick, Option<HelperHit>>,
    outline: Kept<FaceOutline, OverlayLines>,
    on_top: Option<Arc<OverlayLines>>,
}

impl ObjectHelpers {
    /// The actual theme color behind the pane; the grid contrasts with it.
    pub(in crate::app::model_preview) fn set_backdrop(&mut self, backdrop: Color32) {
        self.backdrop = Some(backdrop);
    }

    pub(in crate::app::model_preview) fn inspecting_helper(&self) -> bool {
        self.helper_hit.value.is_some()
    }

    pub fn build(&mut self, tab: &ModelPreviewState, loaded: &LoadedPreview, eye: &Eye<'_>) -> (Arc<OverlayInput>, Arc<[HelperText]>) {
        let world = &loaded.world;
        let root = (!world.objects.is_empty()).then(|| world.objects.row(ROOT));
        let color = self.backdrop.unwrap_or_else(foundation_group_bg);
        let color = [color.r(), color.g(), color.b()].map(|channel| f32::from(channel) / 255.0);
        let grid = self.grid.update(tab.show_grid.then_some((world.assets.bounds, color)), |(bounds, color)| {
            let mut overlay = OverlayInput::default();
            grid_overlay(bounds, *color, &mut overlay);
            overlay.under
        });
        let sphere = tab.bounding_sphere.filter(|_| tab.show_bounding_sphere).map(|sphere| {
            let node = root.map(|root| {
                if world.objects.objects().model_of(ROOT).is_some() {
                    world.objects.node_world(ROOT, 0)
                } else {
                    nodes_of(loaded).first().map_or(root.transform, |node| {
                        let bind = affine_inverse(&columns(&node.inverse_bind));
                        let posed = root.pose.as_deref().and_then(|rows| rows.first_chunk::<3>());
                        let node = posed.map_or(bind, |rows| compose(&columns(rows), &bind));
                        compose(&root.transform, &node)
                    })
                }
            });
            sphere.about_root(node.as_ref())
        });
        let bounds = self.bounds.update(sphere, |sphere| bounds::lines(*sphere));
        let nodes = nodes_of(loaded);
        let zoom = eye.pane.rect.height();
        let armature = self.armature.update(root.filter(|_| tab.show_armature && !nodes.is_empty()).map(|root| ArmatureKey {
            root: RootKey::of(loaded, root), view: *eye.view, zoom,
            posing: tab.pose.on, active: tab.pose.selected, selected: tab.pose.selection.clone(), pins: tab.pose.pins.keys().copied().collect(),
        }), |_| armature(tab, loaded, eye));
        let markers = self.markers.update(root.filter(|_| tab.show_markers).map(|root| MarkerKey {
            root: RootKey::of(loaded, root), view: *eye.view, zoom, filter: tab.marker_filter.clone(),
        }), |_| {
            let markers = markers::collect(loaded, tab, eye);
            let mut lines = OverlayLines::default();
            for marker in &markers {
                marker.draw(&mut lines);
            }
            (lines, markers)
        });
        let source = loaded.object.as_ref().and_then(|object| object.helpers.get());
        let instances = loaded.object.as_ref().and_then(|object| object.objects.get(ROOT)).map_or(u128::MAX, |root| root.instances);
        let mut shapes_changed = false;
        for (enabled, layer, kept) in [
            (tab.show_collision, LayerMask::COLLISION, &mut self.collision),
            (tab.show_physics, LayerMask::PHYSICS, &mut self.physics),
        ] {
            let changed = match (enabled, source, root) {
                (false, _, _) | (_, _, None) => kept.update(None, |_| Shapes::default()),
                (true, Some(mesh), Some(root)) => {
                    let key = ShapeKey {
                        root: RootKey::of(loaded, root), mesh: Identity::of(mesh), instances,
                        layer: layer.0,
                    };
                    kept.update(Some(key), |key| shapes(mesh, root, key))
                }
                // A reload keeps the previous helpers while their replacement is read.
                (true, None, Some(_)) => false,
            };
            shapes_changed |= changed;
        }
        let reports = loaded.object.as_ref().and_then(|object| object.error_reports.get());
        shapes_changed |= match (tab.show_errors, reports, root) {
            (false, _, _) | (_, _, None) => self.errors.update(None, |_| Shapes::default()),
            (true, Some(reports), Some(root)) => {
                let key = ErrorKey {
                    reports: Identity::of(reports), root: RootKey::of(loaded, root),
                    non_critical: tab.show_non_critical_errors, collision: tab.show_collision, physics: tab.show_physics,
                    render: tab.show_render, lod: tab.show_lod_model, imposter: tab.show_imposter,
                };
                let rule = world.assets.game.map_or(WeightRule::Normalized, WeightRule::of);
                self.errors.update(Some(key), |key| report_shapes(reports, root, key, rule, world.assets.bounds.radius()))
            }
            // Keep the displayed diagnostics until their replacement is ready.
            (true, None, Some(_)) => false,
        };
        if shapes_changed {
            self.shapes_revision = self.shapes_revision.wrapping_add(1);
        }
        let query = tab.inspect.hover_ray(world.id, eye.pane.id).map(|(pointer, limit)| {
            HelperPick { revision: self.shapes_revision, view: *eye.view, pointer, limit }
        });
        let collision = &self.collision.value;
        let physics = &self.physics.value;
        self.helper_hit.update(query, |query| {
            let (origin, direction) = eye.ray(query.pointer);
            [
                collision.hit(origin, direction, query.limit, "Collision Model"),
                physics.hit(origin, direction, query.limit, "Physics Model"),
            ].into_iter().flatten().min_by(|a, b| a.distance.total_cmp(&b.distance))
        });
        let face = self.helper_hit.value.as_ref().map(|hit| hit.outline).or_else(|| {
            tab.inspect.corners(world.id, eye.pane.id).map(|corners| FaceOutline { corners, color: [80, 230, 90, 255] })
        });
        let outline = self.outline.update(face, |face| {
            let mut lines = OverlayLines::default();
            for index in 0..3 {
                lines.line(face.corners[index], face.corners[(index + 1) % 3], face.color);
            }
            lines
        });

        if bounds || armature || markers || shapes_changed || outline {
            let mut top = OverlayLines::default();
            for lines in [
                &self.bounds.value, &self.armature.value.lines, &self.markers.value.0, &self.collision.value.lines,
                &self.physics.value.lines, &self.errors.value.lines, &self.outline.value,
            ] {
                top.extend(lines);
            }
            self.on_top = (!top.is_empty()).then(|| Arc::new(top));
        }
        if grid || bounds || armature || markers || shapes_changed || outline {
            let meshes = [&self.collision.value, &self.physics.value, &self.errors.value]
                .into_iter().flat_map(|shape| shape.meshes.iter().cloned()).collect();
            self.overlay = Arc::new(OverlayInput {
                under: self.grid.value.clone(), on_top: self.on_top.clone(), meshes, revision: self.overlay.revision + 1, ..Default::default()
            });
        }
        self.find_texts(tab, eye);
        (Arc::clone(&self.overlay), Arc::clone(&self.texts))
    }

    fn find_texts(&mut self, tab: &ModelPreviewState, eye: &Eye<'_>) {
        if let Some(pointer) = tab.inspect.pointer(eye.pane.id) {
            let mut texts = Vec::new();
            if tab.pose.dragging.is_none() && !tab.inspect.moving(eye.pane.id) {
                let joint = self.armature.value.joints.iter().filter_map(|joint| {
                    let distance = eye.project(joint.at)?.distance(pointer);
                    (distance <= 6.0).then_some((distance, joint))
                }).min_by(|a, b| a.0.total_cmp(&b.0));
                texts.extend(joint.map(|(_, joint)| joint.clone()));
            }
            texts.extend(markers::hovered(&self.markers.value.1, eye, pointer));
            texts.extend(errors::hovered(&self.errors.value.errors, eye, pointer));
            texts.extend(self.helper_hit.value.as_ref().map(|hit| hit.name.clone()));
            if *self.texts != texts[..] {
                self.texts = texts.into();
            }
        } else if !self.texts.is_empty() {
            self.texts = Arc::default();
        }
    }
}

fn columns(rows: &[[f32; 4]; 3]) -> [f32; 12] {
    std::array::from_fn(|index| rows[index % 3][index / 3])
}

impl Shapes {
    /// Helper triangles are outside the world's visible set. These debug
    /// meshes draw both sides, so their own faces never cull the ray.
    fn hit(&self, from: [f32; 3], along: [f32; 3], limit: f32, name: &str) -> Option<HelperHit> {
        if line_box(from, along, 0.0, self.bounds.as_ref()?)? >= limit {
            return None;
        }
        let mut nearest = limit;
        let mut found = None;
        for (mesh, ranges) in self.meshes.iter().zip(&self.surfaces) {
            let OverlaySource::Triangles { vertices, indices, transform } = &mesh.what else { continue };
            let inverse = affine_inverse(transform);
            let origin = transform_point(&inverse, from);
            let direction = transform_vector(&inverse, along);
            for (triangle, &[a, b, c]) in indices.as_chunks::<3>().0.iter().enumerate() {
                let (Some(&a), Some(&b), Some(&c)) = (vertices.get(a as usize), vertices.get(b as usize), vertices.get(c as usize)) else { continue };
                let Some((distance, _)) = line_triangle(origin, direction, [a, b, c]) else { continue };
                if distance > 0.0 && distance < nearest {
                    nearest = distance;
                    let corners = [a, b, c].map(|at| transform_point(transform, at));
                    let [r, g, b, _] = mesh.fill;
                    let outline = FaceOutline { corners, color: [r, g, b, 255] };
                    let range = ranges.partition_point(|range| range.first <= triangle * 3);
                    found = Some((outline, range.checked_sub(1).and_then(|index| ranges.get(index))));
                }
            }
        }
        let (outline, surface) = found?;
        let [r, g, b, _] = outline.color;
        let at = blam_tags::math::real_math::plus_scaled(from, along, nearest);
        let text = surface.map_or_else(|| Arc::from(name), |surface| Arc::clone(&surface.name));
        Some(HelperHit { outline, name: HelperText { at, text, color: Color32::from_rgb(r, g, b) }, distance: nearest })
    }
}

fn armature(tab: &ModelPreviewState, loaded: &LoadedPreview, eye: &Eye<'_>) -> Armature {
    let objects = &loaded.world.objects;
    let nodes = nodes_of(loaded);
    let mesh_pose = objects.objects().model_of(ROOT).filter(|model| !model.nodes.is_empty()).is_none().then(|| tab.pose.posed());
    let at = |node| {
        if let Some(mesh_pose) = &mesh_pose {
            let root = &objects.row(ROOT).transform;
            return mesh_pose.worlds.get(usize::from(node)).map_or([root[9], root[10], root[11]], |matrix| {
                transform_point(root, [matrix[9], matrix[10], matrix[11]])
            });
        }
        let world = objects.node_world(ROOT, node);
        [world[9], world[10], world[11]]
    };
    let mut result = Armature::default();
    for (index, node) in (0..=u16::MAX).zip(nodes) {
        let joint = at(index);
        if let Some(parent) = u16::try_from(node.parent).ok().filter(|parent| *parent < index) {
            result.lines.line(at(parent), joint, BONE);
        }
        let index = usize::from(index);
        let picked = tab.pose.on && tab.pose.is_selected(index);
        let radius = if tab.pose.on && tab.pose.selected == Some(index) { 5.5 } else if tab.pose.on { 4.0 } else { 2.5 };
        let unit = eye.world_per_point(joint);
        result.lines.cross(joint, radius * unit, if picked { BONE } else { [255; 4] });
        if tab.pose.on && tab.pose.pins.contains_key(&index) {
            result.lines.sphere(joint, 7.0 * unit, PIN);
        }
        result.joints.push(HelperText { at: joint, text: node.name.as_str().into(), color: Color32::from_rgb(BONE[0], BONE[1], BONE[2]) });
    }
    result
}

fn shapes(mesh: &LoadedRenderModel, root: &ObjectState, key: &ShapeKey) -> Shapes {
    let mut out = Shapes::default();
    let rows = root.pose.as_deref();
    let rule = mesh.game.map_or(WeightRule::Normalized, WeightRule::of);
    let batches = visible_batches(mesh, &root.permutations, key.instances, LayerMask(key.layer));
    let mut surfaces: BTreeMap<([u8; 3], bool), SurfaceBatch> = BTreeMap::new();
    let position = |index: u32| mesh.vertices.get(index as usize).map(|vertex| rows.map_or(vertex.position, |rows| {
        skin_point(rows, vertex.node_indices.map(|node| node as u16), vertex.node_weights, vertex.position, rule)
    }));
    for batch in batches.into_iter().filter_map(|batch| mesh.batches.get(batch as usize)) {
        let start = batch.index_start as usize;
        let end = start.saturating_add(batch.index_count as usize);
        let Some(indices) = mesh.indices.get(start..end) else { continue };
        let tint = batch.flat_color.unwrap_or(if batch.layer == RenderModelLayer::Collision { COLLISION_COLOR } else { PHYSICS_COLOR });
        match batch.outline {
            BatchOutline::Lines => for &[from, to] in indices.as_chunks::<2>().0 {
                if let (Some(a), Some(b)) = (position(from), position(to)) {
                    let [r, g, b_color] = tint;
                    out.lines.line(transform_point(&root.transform, a), transform_point(&root.transform, b), [r, g, b_color, 255]);
                }
            },
            BatchOutline::Triangles | BatchOutline::Hidden => {
                let key = (tint, batch.outline == BatchOutline::Triangles);
                let surface = surfaces.entry(key).or_default();
                let name = if batch.layer == RenderModelLayer::Physics {
                    "Physics Model".into()
                } else {
                    let material = mesh.materials.get(usize::from(batch.material_index)).map_or("", |material| material.surface.as_str());
                    let names = [batch.permutation_name.as_str(), batch.region_name.as_str(), material];
                    let name = names.into_iter().filter(|name| !name.is_empty()).collect::<Vec<_>>().join(" · ");
                    if name.is_empty() { "Collision Model".into() } else { name.into() }
                };
                surface.ranges.push(SurfaceRange { first: surface.indices.len(), name });
                surface.indices.extend_from_slice(indices.as_chunks::<3>().0.as_flattened());
            }
        }
    }
    if !surfaces.is_empty() {
        let vertices: Arc<[[f32; 3]]> = (0..mesh.vertices.len() as u32).filter_map(position).collect();
        out.bounds = Some(Aabb::from_points(vertices.iter().copied()).transformed(&root.transform));
        for (([r, g, b], outlined), SurfaceBatch { indices, ranges }) in surfaces {
            out.meshes.push(OverlayMesh {
                what: OverlaySource::Triangles { vertices: Arc::clone(&vertices), indices: indices.into(), transform: root.transform },
                fill: [r, g, b, 90], edge: outlined.then_some([r, g, b, 255]), depth_test: false,
            });
            out.surfaces.push(ranges);
        }
    }
    out
}

fn report_shapes(reports: &[ModelErrorPrimitive], root: &ObjectState, key: &ErrorKey, rule: WeightRule, radius: f32) -> Shapes {
    let mut out = Shapes::default();
    let rows = root.pose.as_deref();
    out.errors.extend(reports.iter().filter(|error| {
        let visible = match error.layer {
            RenderModelLayer::Render => key.render,
            RenderModelLayer::Collision => key.collision,
            RenderModelLayer::Physics => key.physics,
            RenderModelLayer::LodModel => key.render && key.lod,
            RenderModelLayer::Imposter => key.imposter,
        };
        visible && (!error.non_critical || key.non_critical)
    }).map(|error| ErrorShape::posed(error, rows, &root.transform, rule)));
    for error in &out.errors {
        error.draw(&mut out.lines, &mut out.meshes, (radius * 0.01).clamp(0.002, 1.0));
    }
    out
}

#[cfg(test)]
mod tests {
    use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;

    use super::*;

    #[test]
    fn helper_faces_pick_from_either_side_but_stop_at_the_drawn_hit() {
        let vertices: Arc<[[f32; 3]]> = Arc::from([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        let shape = Shapes {
            bounds: Some(Aabb::from_points(vertices.iter().copied())),
            meshes: vec![OverlayMesh {
                what: OverlaySource::Triangles { vertices, indices: Arc::from([0, 1, 2]), transform: IDENTITY_TRANSFORM },
                fill: [200, 70, 70, 90],
                edge: None,
                depth_test: false,
            }],
            surfaces: vec![Vec::new()],
            ..Default::default()
        };
        for side in [-1.0, 1.0] {
            let from = [0.25, 0.25, side];
            let along = [0.0, 0.0, -side];
            assert!(shape.hit(from, along, 0.75, "Collision Model").is_none());
            let picked = shape.hit(from, along, 1.25, "Collision Model").expect("both sides are visible");
            assert_eq!(picked.distance, 1.0);
            assert_eq!(picked.name.at, [0.25, 0.25, 0.0]);
        }
    }

    /// An error is shown with the model layer it is of: hiding the collision model hides its errors and leaves the others, the
    /// level of detail's need the render model shown too, and a non-critical one needs its own switch besides.
    #[test]
    fn error_visibility_follows_its_owning_model_layer() {
        use blam_sim::models::models::{ModelErrorPoint, ModelErrorShape};
        let state = ModelPreviewState::loaded_empty_for_test("test.model");
        let loaded = state.shown().expect("test preview");
        let root = loaded.world.objects.row(ROOT);
        let error = |layer, non_critical| ModelErrorPrimitive {
            label: Arc::from("error"),
            non_critical,
            color: [255, 55, 45, 255],
            layer,
            shape: ModelErrorShape::Point(ModelErrorPoint { position: [0.0; 3], node_indices: [-1; 4], node_weights: [0.0; 4] }),
        };
        let reports: Arc<[ModelErrorPrimitive]> = Arc::from([
            error(RenderModelLayer::Render, false),
            error(RenderModelLayer::Collision, false),
            error(RenderModelLayer::Physics, false),
            error(RenderModelLayer::LodModel, false),
            error(RenderModelLayer::Physics, true),
        ]);
        // `[render, collision, physics, lod]`, and whether non-critical ones are shown.
        let shown = |[render, collision, physics, lod]: [bool; 4], non_critical: bool| {
            let key = ErrorKey {
                reports: Identity::of(&reports),
                root: RootKey::of(loaded, root),
                non_critical,
                collision,
                physics,
                render,
                lod,
                imposter: false,
            };
            report_shapes(&reports, root, &key, WeightRule::Normalized, 1.0).errors.len()
        };
        assert_eq!(shown([true, false, true, false], false), 2, "the render and physics models' errors");
        assert_eq!(shown([false, false, true, false], false), 1, "the physics model's alone");
        assert_eq!(shown([false, true, false, false], false), 1, "the collision model's alone");
        assert_eq!(shown([true, false, false, true], false), 2, "the level of detail's with the render model's");
        assert_eq!(shown([false, false, false, true], false), 0, "not without the render model");
        assert_eq!(shown([false, false, true, false], true), 2, "the non-critical one too");
        assert_eq!(shown([true, true, false, true], true), 3, "not the physics model's, critical or not");
    }
}
