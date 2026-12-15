//! Runs a frame's stages. Owned by B-2.
//!
//! Planning is CPU only ([`plan_frame`]): each draw stage selects the visible
//! instances' parts by tag and part kind, takes each part's pass from its
//! material for the stage's entry, orders the parts as the stage says, and
//! merges runs of the same (pipeline, mesh, part, material) into one
//! instanced draw. Each draw's instances are a contiguous run of 80-byte
//! records in one storage buffer (group 3), read by `instance_index`
//! (which includes `first_instance`, finding 16).
//!
//! [`run_frame`] then uploads what the draws need (meshes, textures, the
//! uniform ring and the records), asks the pipeline cache for each
//! pipeline (a draw whose pipeline is still being built is skipped and
//! counted), and records the stages in order.
//!
//! A mesh with a bound per-instance stream ([`StreamDesc`](crate::app::model_preview::next::scene::StreamDesc))
//! draws each part as its stream's elements, instances `0..n`
//! (`DrawIndexedInstanced(index count, n)`), its streams bound at vertex
//! buffer slots 1, 2, ... after its vertices; its records are not read.
//!
//! A stage can draw from its own camera ([`StageView`]: the header, the
//! order and the materials' [`DrawContext`] take its view, and it can name
//! its own instances and viewport), set a stencil reference, and attach the
//! depth target read-only. Materials can sample the frame's own targets
//! ([`MaterialTexture::frame`](crate::app::model_preview::next::scene::material::MaterialTexture::frame)),
//! and answer per draw from the view and the instances drawn.
//!
//! A stage can cut its draws to a scissor rectangle ([`StageDesc::scissor`],
//! [`stage_scissor`]). A copy between two targets with a depth aspect is
//! made by render passes ([`StageKind::Copy`]): the depth written as
//! fragment depth, the stencil one bit a pass, since wgpu copies a
//! depth-stencil texture only whole, within one format, into a `COPY_DST`
//! texture.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock};

use super::desc::{DrawOrder, FrameDesc, StageDesc, StageKind, TargetFormats, TargetRef, TargetSet};
use super::plain;
use super::sort::{SortKey, back_to_front_split};
use crate::app::model_preview::next::cache::ResourceCaches;
use crate::app::model_preview::next::cache::textures::Refusal;
use crate::app::model_preview::next::cache::meshes::{GpuMesh, TextureGroups};
use crate::app::model_preview::next::cache::shaders::{FullScreenSlot, ShaderStage, StageSource, StandardLayout};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::gpu::pipeline::{CompareKey, PolygonKey, StencilKey};
use crate::app::model_preview::next::gpu::{
    Filter, Gpu, GpuTexture, PassState, PipelineDesc, PipelineKey, PipelineState, SamplerState, SceneTargets, TargetSetId,
    VertexLayoutId, with_error_scope,
};
use blam_sim::math::bounds::dot;
use blam_sim::math::bounds::length;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::transform_point;
use blam_sim::math::bounds::transform_vector;
use crate::app::model_preview::next::scene::cull::instance_sphere;
use crate::app::model_preview::next::scene::material::DrawContext;
use crate::app::model_preview::next::scene::{DrawableTags, MaterialId, MeshId, PassRef, Scene, SortPlane, VertexKind, VisibleSet};
use crate::core::shader_interface::{
    INSTANCE_GROUP, STORAGE_GROUP, TEXTURE_GROUP, TextureKind as InterfaceTextureKind, UNIFORM_GROUP,
};

/// Bytes of one instance record: the transform's three rows, the fade, and
/// the ids (material, cluster, instance, pick).
pub const RECORD_BYTES: usize = 80;

/// Bytes of the per-draw header every pass's uniform block starts with:
/// view-projection, eye (w: exposure), params (x: GL depth fix-up, y and z:
/// viewport, w: time). The material's own uniforms follow.
pub const HEADER_BYTES: usize = 96;

#[cfg(test)]
thread_local! {
    /// POP-IN's control, the old ordering: a draw meeting a texture still
    /// being decoded stops there, asking for neither its other textures nor
    /// its pipeline until that one lands (each a frame's round trip after
    /// the last). Per thread, so other tests drawing at once keep the new.
    pub static OLD_TEXTURE_WAIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// FRAME-PERF: where [`run_frame`] writes each render pass's GPU
    /// begin and end timestamps (`level::frame_perf`), when set.
    pub static STAGE_TIMER: std::cell::RefCell<Option<StageTimer>> = const { std::cell::RefCell::new(None) };
    /// FRAME-PERF's control: the per-frame work as it was before its
    /// caches (every texture group made, Halo 4's globals looked up for
    /// every pass's names and its bound textures made per draw).
    pub static FRAME_CACHES_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// FRAME-PERF's control for one part alone ([`frame_caches_off`]'s names).
    pub static FRAME_PART_OFF: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// FRAME-PERF's optimisations, by the names [`frame_caches_off`] takes.
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub const FRAME_PARTS: [&str; 6] = ["groups", "lights", "globals", "bound", "lightshafts", "bloom"];

/// Whether FRAME-PERF's optimisation `part` is off: all of them under
/// [`FRAME_CACHES_OFF`], or those `BABOON_FRAME_OFF` lists (`groups`,
/// `lights`, `globals`, `bound`; for A/B shots). Always on outside tests.
pub fn frame_caches_off(part: &str) -> bool {
    #[cfg(test)]
    {
        static LISTED: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        let listed = LISTED.get_or_init(|| std::env::var("BABOON_FRAME_OFF").map(|v| v.split(',').map(str::to_owned).collect()).unwrap_or_default());
        FRAME_CACHES_OFF.get() || FRAME_PART_OFF.get() == Some(part) || listed.iter().any(|p| p == part)
    }
    #[cfg(not(test))]
    {
        let _ = part;
        false
    }
}

/// FRAME-PERF: a query set taking two timestamps per render pass, and the
/// stage each pair belongs to, in the order written.
#[cfg(test)]
pub struct StageTimer {
    pub set: wgpu::QuerySet,
    pub capacity: u32,
    pub names: Vec<&'static str>,
}

#[cfg(test)]
impl StageTimer {
    /// The next pair's first index, or `None` when the set is full.
    fn next(&mut self, name: &'static str) -> Option<(wgpu::QuerySet, u32)> {
        let at = self.names.len() as u32 * 2;
        if at + 2 > self.capacity {
            return None;
        }
        self.names.push(name);
        Some((self.set.clone(), at))
    }
}

/// What a frame did.
#[derive(Debug, Clone, Default)]
pub struct FrameStats {
    /// Stages recorded.
    pub stages: u32,
    /// Stages the device cannot run (lines without `POLYGON_MODE_LINE`).
    pub stages_skipped: u32,
    /// Instanced draws recorded.
    pub draws: u32,
    /// Instances drawn, over all draws.
    pub instances: u64,
    pub triangles: u64,
    /// Draws skipped because their pipeline is still being built.
    pub draws_waiting: u32,
    /// Of `draws_waiting` (POP-IN's breakdown): draws and depth copies
    /// whose own pipeline is being built ...
    pub waiting_pipelines: u32,
    /// ... full-screen stages whose pipeline is being built (each drawn
    /// with the one it last drew with, if any) ...
    pub waiting_screens: u32,
    /// ... and draws waiting on a texture being decoded.
    pub waiting_textures: u32,
    /// Pipeline requests not yet built, after this frame.
    pub pipelines_pending: u32,
    /// Draws skipped because their pipeline failed.
    pub pipelines_failed: u32,
    /// Parts whose material has no pass for the stage's entry.
    pub parts_without_pass: u32,
    /// Parts whose mesh layout is not the one their pass reads.
    pub layout_mismatches: u32,
    /// Textures that could not be made, drawn white instead (a frame
    /// target a stage may not sample included).
    pub missing_textures: u32,
    /// Frame targets bound as material textures.
    pub frame_textures: u32,
    /// Draws dropped because wgpu refused their bind groups.
    pub bind_groups_refused: u32,
    pub texture_uploads: u64,
    pub texture_evictions: u64,
    pub mesh_uploads: u64,
    pub mesh_evictions: u64,
    /// FRAME-PERF: pipelines set (each draw's `set_pipeline` where it
    /// differs from the last in its pass, full-screen stages included).
    pub pipeline_switches: u32,
    /// FRAME-PERF: bind groups made this frame (texture, storage, shared
    /// and full-screen groups).
    pub bind_groups_made: u32,
    /// FRAME-PERF: bytes written to the GPU this frame: the uniform ring
    /// and the instance records.
    pub uniform_bytes: u64,
    pub record_bytes: u64,
    /// FRAME-PERF: CPU microseconds in [`plan_frame`], in preparing the
    /// draws (textures, pipelines, bind groups, uniforms) and in recording
    /// the passes.
    pub plan_us: u32,
    pub prepare_us: u32,
    pub record_us: u32,
    /// Distinct failures.
    pub errors: Vec<String>,
}

impl FrameStats {
    fn error(&mut self, why: String) {
        if !self.errors.contains(&why) {
            self.errors.push(why);
        }
    }
}

/// `state` drawn against a read-only depth-stencil attachment
/// ([`StageDesc::depth_read_only`]): depth and stencil writes off.
pub fn read_only_state(mut state: PassState) -> PassState {
    state.depth_write = false;
    if state.stencil != StencilKey::NONE {
        let stencil = wgpu::StencilState { write_mask: 0, ..state.stencil.state() };
        state.stencil = StencilKey::new(&stencil);
    }
    state
}

/// A stage's view and visible set: its own ([`StageDesc::view`]) where it
/// has them, else the frame's.
pub fn stage_view<'a>(stage: &'a StageDesc, view: &'a View, vis: &'a VisibleSet) -> (&'a View, &'a VisibleSet) {
    match &stage.view {
        Some(own) => (&own.view, own.visible.as_ref().unwrap_or(vis)),
        None => (view, vis),
    }
}

/// The key of `pass` drawn into `targets`, with `state_override` (a stage's)
/// replacing the pass's own state.
pub fn pipeline_key(pass: &PassRef, targets: TargetSetId, state_override: Option<&PassState>) -> PipelineKey {
    PipelineKey {
        vertex: pass.vertex,
        fragment: pass.fragment,
        layout: pass.layout,
        targets,
        state: state_override.unwrap_or(&pass.state).clone(),
    }
}

/// One instanced draw.
#[derive(Debug, Clone)]
pub struct PlannedBatch {
    pub key: PipelineKey,
    pub pass: PassRef,
    pub mesh: MeshId,
    pub part: u32,
    pub material: MaterialId,
    /// The scene instance the first record places.
    pub instance: u32,
    /// The first record.
    pub first: u32,
    pub count: u32,
}

/// One stage's draws, in order.
#[derive(Debug, Clone, Default)]
pub struct PlannedStage {
    pub batches: Vec<PlannedBatch>,
}

/// A frame's draws and records.
#[derive(Debug, Clone, Default)]
pub struct FramePlan {
    /// [`RECORD_BYTES`] per record.
    pub records: Vec<u8>,
    /// Each record's scene instance (what [`DrawContext::instances`] holds).
    pub record_instances: Vec<u32>,
    /// One per stage of the frame, in order (empty for non-draw stages).
    pub stages: Vec<PlannedStage>,
    pub parts_without_pass: u32,
    pub layout_mismatches: u32,
}

impl FramePlan {
    pub fn record_count(&self) -> u32 {
        (self.records.len() / RECORD_BYTES) as u32
    }

    /// Record `index`'s instance index (its third id).
    #[cfg(test)]
    pub fn record_instance(&self, index: u32) -> u32 {
        let at = index as usize * RECORD_BYTES + 64 + 8;
        u32::from_le_bytes(self.records[at..at + 4].try_into().expect("four bytes"))
    }
}

struct Item {
    key: PipelineKey,
    pass: PassRef,
    /// The material keeps each instance its own draw
    /// (`MaterialPasses::merges_instances` false): never merged.
    per_instance: bool,
    instance: u32,
    fade: f32,
    mesh: MeshId,
    part: u32,
    material: MaterialId,
}

fn push_record(records: &mut Vec<u8>, scene: &Scene, item: &Item) {
    let instance = &scene.instances[item.instance as usize];
    // A moving instance's transform this frame (`Scene::moving`); `gather`
    // keeps none that is nowhere.
    let placed = scene.placed(item.instance).unwrap_or(instance.transform);
    let t = &placed;
    for r in 0..3 {
        for value in [t[r], t[3 + r], t[6 + r], t[9 + r]] {
            records.extend_from_slice(&value.to_le_bytes());
        }
    }
    for value in [item.fade, 0.0, 0.0, 0.0] {
        records.extend_from_slice(&value.to_le_bytes());
    }
    let cluster = instance.cluster.map_or(u32::MAX, |(bsp, cluster)| u32::from(bsp) << 16 | u32::from(cluster));
    for value in [item.material.0, cluster, item.instance, instance.pick.0] {
        records.extend_from_slice(&value.to_le_bytes());
    }
}

/// The vertex type a material draws an instance with: instanced geometry
/// and objects are `rigid` (each part one node, the instance's matrix,
/// 4-h3-odst-digest instanced geometry), structure is `world`.
pub fn vertex_kind(tags: DrawableTags) -> VertexKind {
    if tags.intersects(DrawableTags::INSTANCE.union(DrawableTags::OBJECT)) { VertexKind::Rigid } else { VertexKind::World }
}

fn gather(stage: &StageDesc, scene: &Scene, vis: &VisibleSet, target: TargetSetId, layouts: &mut [Option<VertexLayoutId>], plan: &mut FramePlan) -> Vec<Item> {
    let mut items = Vec::new();
    for &(index, fade) in &vis.instances {
        let Some(instance) = scene.instances.get(index as usize) else { continue };
        if !instance.tags.intersects(stage.select.tags) {
            continue;
        }
        // A moving instance that is nowhere this frame draws nothing.
        if scene.moving.contains_key(&index) && scene.placed(index).is_none() {
            continue;
        }
        let Some(mesh) = scene.meshes.get(instance.mesh.0 as usize) else { continue };
        for (p, part) in mesh.desc.parts.iter().enumerate() {
            if !stage.select.pass.admits(part.kind) {
                continue;
            }
            let Some(material) = scene.materials.get(part.material.0 as usize) else { continue };
            let Some(pass) = material.passes.pass(stage.entry, vertex_kind(instance.tags)) else {
                plan.parts_without_pass += 1;
                continue;
            };
            // Each drawn mesh's layout id, worked out once a frame
            // (FRAME-PERF: every scene mesh's was hashed every frame).
            let layout = *layouts[instance.mesh.0 as usize].get_or_insert_with(|| mesh.desc.layout_id());
            if pass.layout != layout {
                plan.layout_mismatches += 1;
                continue;
            }
            let mut key = pipeline_key(&pass, target, stage.state_override.as_ref());
            if stage.depth_read_only {
                key.state = read_only_state(key.state);
            }
            let per_instance = !material.passes.merges_instances(stage.entry);
            items.push(Item { key, pass, per_instance, instance: index, fade, mesh: instance.mesh, part: p as u32, material: part.material });
        }
    }
    items
}

/// Where a transparent part sorts from: its sorting record placed by the
/// instance, else the instance's origin (1-h3-level §2.2); a structure part
/// with no record sorts from its mesh's centre.
fn sort_centroid(scene: &Scene, item: &Item) -> [f32; 3] {
    let instance = &scene.instances[item.instance as usize];
    let mesh = &scene.meshes[item.mesh.0 as usize];
    // A moving instance sorts from where it is this frame.
    let t = scene.placed(item.instance).unwrap_or(instance.transform);
    match mesh.desc.parts[item.part as usize].sort {
        Some(sort) => transform_point(&t, sort.position),
        None if instance.tags.intersects(DrawableTags::STRUCTURE) => transform_point(&t, mesh.desc.bounds.center()),
        None => [t[9], t[10], t[11]],
    }
}

/// A transparent part's sorting plane placed by its instance
/// (`matrix4x3_transform_plane` of the record's plane by the instance's
/// transform, Ares `render_structure.cpp:579`); `None` for a part that
/// sorts as a point.
fn sort_plane(scene: &Scene, item: &Item) -> Option<SortPlane> {
    let instance = &scene.instances[item.instance as usize];
    let sort = scene.meshes[item.mesh.0 as usize].desc.parts[item.part as usize].sort?.plane?;
    let [i, j, k, d] = sort.plane;
    let scale = length([i, j, k]);
    if scale <= 0.0 {
        return Some(sort);
    }
    let unit = [i / scale, j / scale, k / scale];
    let t = scene.placed(item.instance).unwrap_or(instance.transform);
    let normal = normalize(transform_vector(&t, unit));
    let on_plane = transform_point(&t, unit.map(|x| x * d / scale));
    // The normal keeps its length, which `add_element` tests.
    Some(SortPlane { plane: [normal[0] * scale, normal[1] * scale, normal[2] * scale, dot(normal, on_plane) * scale], radius: sort.radius })
}

fn order(stage: &StageDesc, items: Vec<Item>, scene: &Scene, view: &View) -> Vec<Item> {
    // Pipelines rank by first appearance, so state sorting keeps the
    // pipeline order the visible set suggests. Keys are worked out once per
    // item, not per comparison.
    let mut ranks: HashMap<&PipelineKey, u32> = HashMap::new();
    let state: Vec<(u32, u32, u32, u32)> = items
        .iter()
        .map(|item| {
            let next = ranks.len() as u32;
            let rank = *ranks.entry(&item.key).or_insert(next);
            (rank, item.material.0, item.mesh.0, item.part)
        })
        .collect();
    let mut order: Vec<usize> = (0..items.len()).collect();
    match stage.order {
        DrawOrder::StateSorted => order.sort_by_key(|&i| state[i]),
        DrawOrder::FrontToBack => {
            // Batches stay whole; they draw nearest first, and within each
            // the instances near to far.
            let depths: Vec<f32> = items
                .iter()
                .map(|item| instance_sphere(scene, item.instance).map_or(0.0, |s| view.depth_of(s.center)))
                .collect();
            let mut nearest: HashMap<(u32, u32, u32, u32), f32> = HashMap::new();
            for (key, depth) in state.iter().zip(&depths) {
                let entry = nearest.entry(*key).or_insert(f32::INFINITY);
                *entry = entry.min(*depth);
            }
            let group: Vec<f32> = state.iter().map(|key| nearest[key]).collect();
            order.sort_by(|&a, &b| {
                group[a].total_cmp(&group[b]).then(state[a].cmp(&state[b])).then(depths[a].total_cmp(&depths[b]))
            });
        }
        DrawOrder::BackToFront => {
            // An element the material queues per view (`view_sort`) sorts
            // from its own point and plane with offset 0.
            let queued: Vec<Option<([f32; 3], SortPlane)>> = items.iter().map(|item| scene.materials[item.material.0 as usize].passes.view_sort(view)).collect();
            let centroids: Vec<[f32; 3]> = items.iter().zip(&queued).map(|(item, queued)| queued.map_or_else(|| sort_centroid(scene, item), |(point, _)| point)).collect();
            let keys: Vec<SortKey> = items
                .iter()
                .zip(&centroids)
                .zip(&queued)
                .map(|((item, &centroid), queued)| {
                    let material = &scene.materials[item.material.0 as usize].passes;
                    let farther = scene.meshes[item.mesh.0 as usize].desc.parts[item.part as usize].sort.map_or(0.0, |sort| sort.farther);
                    let offset = if queued.is_some() { 0.0 } else { material.sort_offset() + farther };
                    SortKey::new(view, material.sort_layer(), centroid, offset)
                })
                .collect();
            let planes: Vec<Option<SortPlane>> = items.iter().zip(&queued).map(|(item, queued)| queued.map_or_else(|| sort_plane(scene, item), |(_, plane)| Some(plane))).collect();
            order = back_to_front_split(view, &keys, &centroids, &planes);
        }
        DrawOrder::ClusterTwoPass => {
            // Within a group the visible set's order, not the pipelines':
            // MCC Reach's `s_visible_structure_part_iterator_two_pass__iterate_all_parts`
            // (reach_tag_test `0x140809250`) walks each visible cluster's
            // instances in the visible instance list's order as collected
            // (`collect_cluster_instanced_geometry_from_projections`), then
            // each instance's parts in order. A clipped card's lit draw
            // passes over what is behind it (its clip reads the albedo
            // target's alpha, the far tree's), and what draws after it there
            // relights the pixel: sorted by pipeline, a near pine card could
            // come after the far pines it covers and darken them (FALLS-3,
            // the user's f15 shots 442/443).
            let keys = cluster_two_pass_keys(scene, &items);
            order.sort_by_key(|&i| (keys[i], i));
        }
    }
    take_in_order(items, &order)
}

/// [`DrawOrder::ClusterTwoPass`]'s group of each item: (0 objects, 1
/// structure and instanced geometry, 2 the rest), the cluster's rank in
/// the order the items first reach it, then 0 for instanced geometry and
/// 1 for structure. An instanced item takes the cluster of the next
/// structure item after it (the visible set lists each cluster's collected
/// instances, then its structure: Reach's `ReachInstanceOrder::arrange`),
/// else its own. An instance or structure part without a cluster ranks
/// after every cluster.
fn cluster_two_pass_keys(scene: &Scene, items: &[Item]) -> Vec<(u8, u32, u8)> {
    let mut ranks: HashMap<(u8, u16), u32> = HashMap::new();
    // The cluster of the next structure item after each item.
    let mut next_structure: Vec<Option<(u8, u16)>> = vec![None; items.len()];
    let mut following = None;
    for (i, item) in items.iter().enumerate().rev() {
        next_structure[i] = following;
        let instance = &scene.instances[item.instance as usize];
        if instance.tags.intersects(DrawableTags::STRUCTURE) && !instance.tags.intersects(DrawableTags::OBJECT) && instance.cluster.is_some() {
            following = instance.cluster;
        }
    }
    items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let instance = &scene.instances[item.instance as usize];
            let tags = instance.tags;
            if tags.intersects(DrawableTags::OBJECT) {
                return (0, 0, 0);
            }
            let instanced = tags.intersects(DrawableTags::INSTANCE);
            if !instanced && !tags.intersects(DrawableTags::STRUCTURE) {
                return (2, 0, 0);
            }
            #[cfg(test)]
            let own = OWN_CLUSTER_KEYS.with(std::cell::Cell::get);
            #[cfg(not(test))]
            let own = false;
            let cluster = if instanced && !own { next_structure[i].or(instance.cluster) } else { instance.cluster };
            let rank = cluster.map_or(u32::MAX, |cluster| {
                let next = ranks.len() as u32;
                *ranks.entry(cluster).or_insert(next)
            });
            (1, rank, u8::from(!instanced))
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    /// Test control: [`DrawOrder::ClusterTwoPass`] keys instanced items by
    /// their own (first bucket) cluster, and the Reach walk leaves the cull's
    /// order (`debug_frame::walk_level`): the order before IGORDER.
    pub static OWN_CLUSTER_KEYS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn take_in_order(items: Vec<Item>, order: &[usize]) -> Vec<Item> {
    let mut slots: Vec<Option<Item>> = items.into_iter().map(Some).collect();
    order.iter().filter_map(|&i| slots[i].take()).collect()
}

/// Plan `frame`'s draws of `vis` from `view` into targets of `formats`
/// (a stage with its own view draws its own view and visible set).
pub fn plan_frame(frame: &FrameDesc, scene: &Scene, vis: &VisibleSet, view: &View, formats: &TargetFormats) -> FramePlan {
    let mut plan = FramePlan::default();
    let mut layouts: Vec<Option<VertexLayoutId>> = vec![None; scene.meshes.len()];
    for stage in &frame.stages {
        let mut planned = PlannedStage::default();
        if matches!(stage.kind, StageKind::Draw) {
            let (view, vis) = stage_view(stage, view, vis);
            let items = gather(stage, scene, vis, stage.targets.id(formats), &mut layouts, &mut plan);
            for item in order(stage, items, scene, view) {
                let first = plan.record_count();
                push_record(&mut plan.records, scene, &item);
                plan.record_instances.push(item.instance);
                let merged = !item.per_instance && planned.batches.last_mut().is_some_and(|last| {
                    let same = last.key == item.key && last.mesh == item.mesh && last.part == item.part && last.material == item.material;
                    if same && last.first + last.count == first {
                        last.count += 1;
                        true
                    } else {
                        false
                    }
                });
                if !merged {
                    planned.batches.push(PlannedBatch {
                        key: item.key,
                        pass: item.pass,
                        mesh: item.mesh,
                        part: item.part,
                        material: item.material,
                        instance: item.instance,
                        first,
                        count: 1,
                    });
                }
            }
        }
        plan.stages.push(planned);
    }
    plan
}

/// The per-draw header.
fn header(view: &View, scene: &Scene) -> Vec<u8> {
    let vp = view.view_projection();
    let mut bytes = Vec::with_capacity(HEADER_BYTES);
    for column in vp {
        for value in column {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    let exposure = scene.constants.view.exposure;
    let fixup = if view.depth == DepthConvention::GlFixup { 1.0 } else { 0.0 };
    let p = view.position;
    for value in [p[0], p[1], p[2], exposure, fixup, view.size[0] as f32, view.size[1] as f32, scene.constants.view.time] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// A draw ready to record.
struct Prepared {
    pipeline: Arc<wgpu::RenderPipeline>,
    layout: Arc<StandardLayout>,
    mesh: Arc<GpuMesh>,
    textures: wgpu::BindGroup,
    offset: u32,
    indices: Range<u32>,
    /// The GPU instances: the batch's records, or `0..n` for a mesh with a
    /// per-instance stream.
    instances: Range<u32>,
    /// The bound streams' buffers, at vertex buffer slots 1, 2, ...
    streams: Vec<usize>,
    /// The material's blend constant, if it has one.
    blend_constant: Option<[f64; 4]>,
    /// The material's own stencil reference, if it has one.
    stencil_reference: Option<u32>,
    /// The draw's storage group, when its pass reads storage buffers (the
    /// layout's group 2 then has their bindings; else the shared empty
    /// group is bound).
    storage: Option<wgpu::BindGroup>,
}

/// A full-screen stage ready to record.
struct PreparedFullScreen {
    pipeline: Arc<wgpu::RenderPipeline>,
    inputs: wgpu::BindGroup,
}

/// What preparing a draw reads.
struct Context<'a> {
    gpu: &'a Gpu,
    scene: &'a Scene,
    formats: &'a TargetFormats,
    out: &'a SceneTargets,
    extra: &'a [Arc<GpuTexture>],
    /// Per [`TargetRef::index`]: a depth-only view of a target with a
    /// stencil aspect, what sampling it binds.
    depth_views: &'a [Option<wgpu::TextureView>],
}

impl Context<'_> {
    fn target(&self, target: TargetRef) -> Option<&GpuTexture> {
        match target {
            TargetRef::Hdr => Some(&self.out.hdr),
            TargetRef::Ldr => Some(&self.out.ldr),
            TargetRef::Depth => Some(&self.out.depth),
            TargetRef::Frame(i) => self.extra.get(i as usize).map(|t| &**t),
        }
    }

    /// Whether copying `from` to `to` is a depth copy: both targets exist
    /// and have a depth aspect.
    fn depth_copy(&self, from: TargetRef, to: TargetRef) -> bool {
        let depth = |target| self.target(target).is_some_and(|t| t.format.has_depth_aspect());
        depth(from) && depth(to)
    }

    /// The view a pass samples `target` through: its depth aspect alone
    /// for a depth-stencil format.
    fn sample_view(&self, target: TargetRef) -> Option<&wgpu::TextureView> {
        self.depth_views
            .get(target.index() as usize)
            .and_then(Option::as_ref)
            .or_else(|| self.target(target).map(|t| &t.view))
    }

    /// Whether `stage` may sample `target` as a material texture of
    /// `kind`: whether it can be filtered, or why it cannot be bound.
    fn frame_texture(&self, stage: &StageDesc, target: TargetRef, kind: InterfaceTextureKind) -> Result<bool, String> {
        let name = stage.name;
        let texture = self.target(target).ok_or_else(|| format!("stage {name} samples frame target {target:?}, which the frame does not have"))?;
        if !matches!(kind, InterfaceTextureKind::D2) {
            return Err(format!("stage {name} samples frame target {target:?} as a {kind:?} texture; frame targets are 2D"));
        }
        if stage.targets.color.contains(&target) {
            return Err(format!("stage {name} samples frame target {target:?}, which it renders to"));
        }
        if stage.targets.depth == Some(target) && !stage.depth_read_only {
            return Err(format!("stage {name} samples its depth target {target:?} without depth_read_only"));
        }
        let aspect = texture.format.is_depth_stencil_format().then_some(wgpu::TextureAspect::DepthOnly);
        let features = if self.gpu.has(wgpu::Features::FLOAT32_FILTERABLE) { wgpu::Features::FLOAT32_FILTERABLE } else { wgpu::Features::empty() };
        match texture.format.sample_type(aspect, Some(features)) {
            Some(wgpu::TextureSampleType::Float { filterable }) => Ok(filterable),
            Some(wgpu::TextureSampleType::Depth) => Ok(false),
            _ => Err(format!("stage {name} samples frame target {target:?} of format {:?}, which a float texture cannot read", texture.format)),
        }
    }
}

/// What one draw is drawn with, from its stage.
struct DrawInputs<'a> {
    view: &'a View,
    /// The per-draw header of the stage's view.
    header: &'a [u8],
    /// The draw's scene instances, in record order.
    instances: &'a [u32],
}

/// What a texture slot binds.
enum Slot {
    Cached(Arc<GpuTexture>),
    Target(TargetRef),
}

/// A key told apart from its pass's other layouts: the same pass binding
/// unfilterable textures is another pipeline (its layout differs).
fn key_with_layout(key: &PipelineKey, unfilterable: u64) -> PipelineKey {
    if unfilterable == 0 {
        return key.clone();
    }
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&(key.targets, unfilterable), &mut hasher);
    PipelineKey { targets: TargetSetId(std::hash::Hasher::finish(&hasher) as u32), ..key.clone() }
}

/// The pipeline for `key`, requesting it with `build` if it is unknown.
fn pipeline(
    caches: &ResourceCaches,
    key: &PipelineKey,
    stats: &mut FrameStats,
    build: impl FnOnce() -> PipelineDesc + Send + 'static,
) -> Option<Arc<wgpu::RenderPipeline>> {
    let state = caches.pipelines.peek(key).unwrap_or_else(|| caches.pipelines.get_or_request(key, build));
    pipeline_state(state, stats)
}

/// `key`'s state, requested to be built before every draw's (LOAD-PERF B):
/// a full-screen stage (the post chain, the composite) that waits behind a
/// level's hundreds of material pipelines leaves the whole picture the
/// clear colour.
fn request_first(caches: &ResourceCaches, key: &PipelineKey, build: impl FnOnce() -> PipelineDesc + Send + 'static) -> PipelineState {
    caches.pipelines.peek(key).unwrap_or_else(|| caches.pipelines.get_or_request_first(key, build))
}

fn pipeline_state(state: PipelineState, stats: &mut FrameStats) -> Option<Arc<wgpu::RenderPipeline>> {
    match state {
        PipelineState::Ready(pipeline) => Some(pipeline),
        PipelineState::Pending => {
            stats.draws_waiting += 1;
            stats.waiting_pipelines += 1;
            None
        }
        PipelineState::Failed(why) => {
            stats.pipelines_failed += 1;
            stats.error(why);
            None
        }
    }
}

fn prepare_batch(
    cx: &Context<'_>,
    stage: &StageDesc,
    batch: &PlannedBatch,
    inputs: &DrawInputs<'_>,
    caches: &mut ResourceCaches,
    stats: &mut FrameStats,
) -> Option<Prepared> {
    let gpu = cx.gpu;
    if batch.key.state.polygon == PolygonKey::LINE && !gpu.has(wgpu::Features::POLYGON_MODE_LINE) {
        return None;
    }
    let mesh_entry = &cx.scene.meshes[batch.mesh.0 as usize];
    let part = &mesh_entry.desc.parts[batch.part as usize];
    let material = &cx.scene.materials[batch.material.0 as usize].passes;
    // A bound stream must have its bytes; a per-instance stream draws its
    // elements, the records unread (one draw for the batch: its passes read
    // no record, so every record would draw the same picture).
    let streams: Vec<usize> = mesh_entry.desc.bound_streams().map(|(i, _)| i).collect();
    if let Some((i, _)) = mesh_entry.desc.bound_streams().find(|(_, s)| s.bytes.is_none()) {
        stats.error(format!("stage {}: mesh {} binds stream {i}, which has no bytes", stage.name, batch.mesh.0));
        return None;
    }
    let instances = match mesh_entry.desc.stream_instances() {
        Some(0) => return None,
        Some(n) => 0..n,
        None => batch.first..batch.first + batch.count,
    };
    // A material's own stages, registered the first time they are needed.
    for id in [Some(batch.pass.vertex), batch.pass.fragment].into_iter().flatten() {
        if caches.shaders.stage(id).is_some() {
            // Registered by another tab, or by this one before: noted as
            // this tab's too, so closing the other keeps it.
            caches.shaders.note_use(id);
        } else if let Some(own) = material.stage(id) {
            caches.shaders.register(own);
        }
    }
    let draw = DrawContext {
        stage: stage.name,
        view: inputs.view,
        scene: cx.scene,
        instance: batch.instance,
        instances: inputs.instances,
        mesh: batch.mesh,
        part: batch.part,
        pass: &batch.pass,
    };
    let textures = material.draw_textures(stage.entry, &draw);
    let kinds: Vec<InterfaceTextureKind> = match &batch.pass.interface {
        Some(interface) => interface.textures.iter().map(|t| t.kind).collect(),
        None => vec![InterfaceTextureKind::D2; textures.len()],
    };
    // The sampler slot each texture samples through: a translated pass
    // groups textures that share a state (WGSL passes keep one a texture).
    let sampler_slots: Vec<u32> = match &batch.pass.interface {
        Some(interface) => interface.textures.iter().map(|t| t.sampler_slot).collect(),
        None => (0..kinds.len() as u32).collect(),
    };
    // What each slot binds: a cached texture, a frame target, or white
    // where one cannot be made, may not be sampled, or the pass declares
    // more than the material gives.
    let mut slots: Vec<(Slot, SamplerState)> = Vec::with_capacity(kinds.len());
    let mut unfilterable = 0u64;
    let mut textures_pending = false;
    for (i, kind) in kinds.iter().enumerate() {
        let resolved = match textures.get(i) {
            Some(texture) => match texture.frame_target() {
                Some(target) => match cx.frame_texture(stage, target, *kind) {
                    Ok(true) => Some((Slot::Target(target), texture.sampler)),
                    Ok(false) if i < 64 => {
                        unfilterable |= 1 << i;
                        let point = SamplerState { filter: Filter::Point, anisotropy: 1, ..texture.sampler };
                        Some((Slot::Target(target), point))
                    }
                    Ok(false) => {
                        stats.error(format!("stage {} samples an unfilterable frame target past texture 64", stage.name));
                        None
                    }
                    Err(why) => {
                        stats.error(why);
                        None
                    }
                },
                // A texture of the binding's shape and a float sample type,
                // else the stand-in: anything else makes the bind group
                // invalid, and recording it fails the frame's command buffer.
                None => match caches.textures.get_or_upload_noting(gpu, texture, *kind).map(|(cached, filterable, note)| {
                    // An array or cube on a 2D binding: its layer 0 is
                    // bound, and the mismatch still reported.
                    if let Some(note) = note {
                        stats.error(format!("stage {}: {note}", stage.name));
                    }
                    (cached, filterable)
                }) {
                    Ok((cached, true)) => Some((Slot::Cached(cached), texture.sampler)),
                    Ok((cached, false)) if i < 64 => {
                        unfilterable |= 1 << i;
                        let point = SamplerState { filter: Filter::Point, anisotropy: 1, ..texture.sampler };
                        Some((Slot::Cached(cached), point))
                    }
                    Ok(_) => {
                        stats.error(format!("stage {} samples an unfilterable texture past texture 64", stage.name));
                        None
                    }
                    Err(Refusal::Mismatch(why)) => {
                        stats.error(format!("stage {}: {why}", stage.name));
                        None
                    }
                    Err(Refusal::Failed) => None,
                    // Being decoded on a worker (LOAD-PERF H): the draw
                    // waits for it, as for a pipeline, but asks for its
                    // other textures and its pipeline first (POP-IN), so
                    // they are decoded and built at once rather than one
                    // after another, a frame's round trip each.
                    Err(Refusal::Pending) => {
                        #[cfg(test)]
                        if OLD_TEXTURE_WAIT.get() {
                            stats.draws_waiting += 1;
                            stats.waiting_textures += 1;
                            return None;
                        }
                        textures_pending = true;
                        None
                    }
                },
            },
            None => None,
        };
        let resolved = match resolved {
            Some(found) => {
                if matches!(found.0, Slot::Target(_)) {
                    stats.frame_textures += 1;
                }
                found
            }
            None => {
                if !textures_pending {
                    stats.missing_textures += 1;
                }
                let sampler = match textures.get(i) {
                    Some(texture) => texture.sampler,
                    None => SamplerState::wrap(),
                };
                // A stand-in of the binding's kind: a 2D one on a cube,
                // array or volume binding fails validation.
                (Slot::Cached(caches.textures.white_of(gpu, *kind)?), sampler)
            }
        };
        slots.push(resolved);
    }
    // The storage buffers the pass reads: its interface's, or as many as a
    // WGSL pass's material gives.
    let storage = material.draw_storage(stage.entry, &draw);
    let wanted = batch.pass.interface.as_ref().map_or(storage.len(), |interface| interface.buffers.len());
    if storage.len() < wanted {
        stats.error(format!("stage {}: a pass reads {wanted} storage buffers, its material gives {}", stage.name, storage.len()));
        return None;
    }
    let layout = caches.shaders.standard_layout_slotted(gpu, &kinds, &sampler_slots, unfilterable, wanted as u32);
    let key = key_with_layout(&batch.key, unfilterable);
    let pipeline = if caches.pipelines.peek(&key).is_some() {
        pipeline(caches, &key, stats, PipelineDesc::default)
    } else {
        let Some(vertex) = caches.shaders.stage(batch.pass.vertex).cloned() else {
            stats.pipelines_failed += 1;
            stats.error(format!("vertex stage {:?} is not registered", batch.pass.vertex));
            return None;
        };
        let fragment = match batch.pass.fragment {
            Some(id) => match caches.shaders.stage(id).cloned() {
                Some(stage) => Some(stage),
                None => {
                    stats.pipelines_failed += 1;
                    stats.error(format!("fragment stage {id:?} is not registered"));
                    return None;
                }
            },
            None => None,
        };
        let (color_formats, depth_format) = stage.targets.formats(cx.formats);
        let buffers = mesh_entry.desc.buffer_descs();
        let groups = layout.groups.clone();
        let label = format!("{}: {}", stage.name, vertex.label);
        pipeline(caches, &key, stats, move || PipelineDesc {
            label,
            vertex: vertex.desc(),
            fragment: fragment.map(|f| f.desc()),
            buffers,
            bind_group_layouts: groups.iter().map(|g| Some(g.clone())).collect(),
            color_formats,
            depth_format,
            state: PassState::default(),
            sample_count: 1,
        })
    };
    // The mesh is uploaded even while the draw waits, so it is ready with
    // the rest (POP-IN).
    let mesh = caches.meshes.get_or_upload(gpu, &mesh_entry.desc);
    if textures_pending {
        // Counted once: a pending pipeline counted the draw already.
        if pipeline.is_some() {
            stats.draws_waiting += 1;
        }
        stats.waiting_textures += 1;
        return None;
    }
    let pipeline = pipeline?;
    // A sampler a slot: a member's state; an unfilterable slot its
    // unfilterable member's (point) one.
    let filtering = crate::app::model_preview::next::cache::shaders::slot_filtering(&sampler_slots, unfilterable);
    let samplers: Vec<Arc<wgpu::Sampler>> = filtering
        .iter()
        .enumerate()
        .map(|(slot, filters)| {
            let mut members = sampler_slots.iter().enumerate().filter(|(_, s)| **s as usize == slot).map(|(i, _)| i);
            let pick = if *filters { members.next() } else { members.find(|i| *i < 64 && (unfilterable >> i) & 1 == 1) };
            caches.samplers.get(gpu, pick.and_then(|i| slots.get(i)).map_or_else(SamplerState::wrap, |s| s.1))
        })
        .collect();
    // FRAME-PERF: the group is kept, and taken again by any later draw
    // binding the same views (cached textures and frame targets) and
    // samplers through the same layout.
    let views: Option<Vec<wgpu::TextureView>> = slots
        .iter()
        .map(|(slot, _)| match slot {
            Slot::Cached(texture) => Some(texture.view.clone()),
            Slot::Target(target) => cx.sample_view(*target).cloned(),
        })
        .collect();
    let group_key = views.filter(|_| !frame_caches_off("groups")).map(|views| TextureGroups::key(&layout.groups[1], views, &samplers));
    let kept = group_key.as_ref().and_then(|key| caches.meshes.frame.texture_groups.get(key));
    let mut entries: Vec<wgpu::BindGroupEntry<'_>> = Vec::with_capacity(slots.len() + samplers.len());
    for (i, (slot, _)) in slots.iter().enumerate() {
        let view = match slot {
            Slot::Cached(texture) => &texture.view,
            Slot::Target(target) => cx.sample_view(*target)?,
        };
        entries.push(wgpu::BindGroupEntry {
            binding: crate::core::shader_interface::texture_binding(i as u32),
            resource: wgpu::BindingResource::TextureView(view),
        });
    }
    for (slot, sampler) in samplers.iter().enumerate() {
        entries.push(wgpu::BindGroupEntry {
            binding: crate::core::shader_interface::sampler_binding(slot as u32),
            resource: wgpu::BindingResource::Sampler(sampler),
        });
    }
    // The draw's bind groups in their own error scope: one wgpu refuses
    // drops this draw (an invalid group recorded fails the whole command
    // buffer, which panics the app when egui submits it).
    let made = with_error_scope(gpu, || {
        let texture_group = match &kept {
            Some(group) => group.clone(),
            None => gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("pass textures"),
                layout: &layout.groups[1],
                entries: &entries,
            }),
        };
        let storage = (wanted > 0).then(|| {
            let entries: Vec<wgpu::BindGroupEntry<'_>> = storage[..wanted]
                .iter()
                .enumerate()
                .map(|(i, data)| wgpu::BindGroupEntry { binding: i as u32, resource: data.buffer(&gpu.device).as_entire_binding() })
                .collect();
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("pass storage"), layout: &layout.groups[2], entries: &entries })
        });
        (texture_group, storage)
    });
    stats.bind_groups_made += u32::from(kept.is_none()) + u32::from(wanted > 0);
    let (texture_group, storage) = match made {
        Ok(groups) => {
            if kept.is_none()
                && let Some(key) = group_key
            {
                caches.meshes.frame.texture_groups.insert(key, groups.0.clone(), Arc::clone(&layout.groups[1]), samplers.clone());
            }
            groups
        }
        Err(error) => {
            let why = format!("stage {}: material {} mesh {} part {}: wgpu refused its bind groups, the draw is dropped: {error}", stage.name, batch.material.0, batch.mesh.0, batch.part);
            eprintln!("{why}");
            stats.bind_groups_refused += 1;
            stats.error(why);
            return None;
        }
    };
    let block = material.draw_block(stage.entry, &draw).unwrap_or_else(|| {
        let mut block = inputs.header.to_vec();
        block.extend_from_slice(&material.draw_uniforms(stage.entry, &draw));
        block
    });
    let offset = caches.meshes.frame.uniforms.push(&block);
    stats.draws += 1;
    stats.instances += u64::from(batch.count);
    stats.triangles += u64::from(part.index_count / 3) * u64::from(instances.end - instances.start);
    Some(Prepared {
        pipeline,
        layout,
        mesh,
        textures: texture_group,
        offset,
        indices: part.index_start..part.index_start + part.index_count,
        instances,
        streams,
        blend_constant: material.blend_constant(stage.entry),
        stencil_reference: material.stencil_reference(stage.entry),
        storage,
    })
}

/// A full-screen stage's pipeline and bind group: its inputs at bindings
/// 0, 1, …, and its `constants` (`StageKind::FullScreenWith`), if any, as a
/// uniform block at the binding after them.
fn prepare_full_screen(
    cx: &Context<'_>,
    stage: &StageDesc,
    fragment: crate::app::model_preview::next::gpu::ShaderId,
    constants: Option<&[[f32; 4]]>,
    caches: &mut ResourceCaches,
    stats: &mut FrameStats,
) -> Option<PreparedFullScreen> {
    let gpu = cx.gpu;
    let state = stage.state_override.clone().unwrap_or_else(plain::full_screen_state);
    let key = PipelineKey {
        vertex: plain::full_screen_vertex(),
        fragment: Some(fragment),
        layout: VertexLayoutId(0),
        targets: stage.targets.id(cx.formats),
        state: if stage.depth_read_only { read_only_state(state) } else { state },
    };
    let layout = caches.shaders.full_screen_layout_with(gpu, stage.targets.inputs.len(), constants.is_some());
    let (Some(vertex), Some(fragment_stage)) = (caches.shaders.stage(key.vertex).cloned(), caches.shaders.stage(fragment).cloned()) else {
        stats.pipelines_failed += 1;
        stats.error(format!("full-screen stage {} has an unregistered shader", stage.name));
        return None;
    };
    let (color_formats, depth_format) = stage.targets.formats(cx.formats);
    let group = layout.clone();
    let label = stage.name.to_owned();
    let build = move || PipelineDesc {
        label,
        vertex: vertex.desc(),
        fragment: Some(fragment_stage.desc()),
        buffers: Vec::new(),
        bind_group_layouts: vec![Some(group)],
        color_formats,
        depth_format,
        state: PassState::default(),
        sample_count: 1,
    };
    // A full-screen stage loads its target (it clears nothing), so skipped
    // it would leave there what the stage drew in some earlier frame, from
    // another view: a picture stuck to the screen under every later one
    // (H3-ORBS). Values that move every frame go in as constants
    // (`StageKind::FullScreenWith`), so the pipeline stays; a new shader
    // still comes now and then (an area's settings, a resize), and its
    // request is pending in the frame that made it. So the stage draws, as
    // the game draws every pass every frame, with the pipeline it last drew
    // with until its own is built: the same targets, inputs and layout. The
    // frame still counts as waiting, so a still view is drawn again with
    // its own.
    let slot = FullScreenSlot::new(stage.name, &key, stage.targets.inputs.len(), constants.is_some());
    let pipeline = match request_first(caches, &key, build) {
        PipelineState::Ready(pipeline) => {
            caches.shaders.drew_full_screen(slot, Arc::clone(&pipeline));
            pipeline
        }
        PipelineState::Pending => {
            stats.draws_waiting += 1;
            stats.waiting_screens += 1;
            caches.shaders.last_full_screen(&slot)?
        }
        failed => pipeline_state(failed, stats)?,
    };
    let views: Vec<&wgpu::TextureView> = stage.targets.inputs.iter().filter_map(|t| cx.sample_view(*t)).collect();
    if views.len() != stage.targets.inputs.len() {
        stats.error(format!("full-screen stage {} reads a target the frame does not have", stage.name));
        return None;
    }
    let block = constants.map(|rows| {
        use wgpu::util::DeviceExt;
        let bytes: Vec<u8> = rows.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        // A uniform block is at least one row.
        let bytes = if bytes.is_empty() { vec![0u8; 16] } else { bytes };
        gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("full-screen constants"), contents: &bytes, usage: wgpu::BufferUsages::UNIFORM })
    });
    let mut entries: Vec<wgpu::BindGroupEntry<'_>> = views
        .iter()
        .enumerate()
        .map(|(i, view)| wgpu::BindGroupEntry { binding: i as u32, resource: wgpu::BindingResource::TextureView(view) })
        .collect();
    if let Some(block) = &block {
        entries.push(wgpu::BindGroupEntry { binding: views.len() as u32, resource: block.as_entire_binding() });
    }
    let inputs = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("full-screen inputs"), layout: &layout, entries: &entries });
    Some(PreparedFullScreen { pipeline, inputs })
}

/// A depth copy ready to record: the depth pass and, where both targets
/// have a stencil aspect, the eight one-bit stencil passes.
struct PreparedDepthCopy {
    depth: Arc<wgpu::RenderPipeline>,
    depth_inputs: wgpu::BindGroup,
    /// Bit `b`'s pipeline at `b` (write mask `1 << b`), and the source's
    /// stencil view.
    stencil: Option<(Vec<Arc<wgpu::RenderPipeline>>, wgpu::BindGroup)>,
}

/// The full-screen triangle of a depth copy; its instance index is the
/// stencil bit a stencil pass copies.
macro_rules! depth_copy_vertex {
    () => {
        r#"
struct CopyOut {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) bit: u32,
};

@vertex fn vs_copy(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> CopyOut {
    let corner = vec2<f32>(f32((v << 1u) & 2u), f32(v & 2u));
    var out: CopyOut;
    out.position = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
    out.bit = i;
    return out;
}
"#
    };
}

/// The depth pass: the source's depth, texel for texel, as fragment depth.
const DEPTH_COPY_WGSL: &str = concat!(
    depth_copy_vertex!(),
    r#"
@group(0) @binding(0) var source_depth: texture_2d<f32>;

@fragment fn fs_copy_depth(i: CopyOut) -> @builtin(frag_depth) f32 {
    return textureLoad(source_depth, vec2<i32>(i.position.xy), 0).x;
}
"#
);

/// A stencil pass: kept (and the pass's reference written under its
/// one-bit write mask) where the source's stencil has the instance's bit.
const STENCIL_COPY_WGSL: &str = concat!(
    depth_copy_vertex!(),
    r#"
@group(0) @binding(0) var source_stencil: texture_2d<u32>;

@fragment fn fs_copy_stencil(i: CopyOut) {
    let stencil = textureLoad(source_stencil, vec2<i32>(i.position.xy), 0).x;
    if ((stencil >> i.bit) & 1u) == 0u {
        discard;
    }
}
"#
);

struct DepthCopyShaders {
    depth_vertex: ShaderStage,
    depth: ShaderStage,
    stencil_vertex: ShaderStage,
    stencil: ShaderStage,
}

static DEPTH_COPY_SHADERS: LazyLock<DepthCopyShaders> = LazyLock::new(|| {
    let stage = |label: &'static str, source: &str, entry: &str| ShaderStage { label, source: StageSource::Wgsl(Arc::from(source)), entry: entry.to_owned() };
    DepthCopyShaders {
        depth_vertex: stage("depth copy", DEPTH_COPY_WGSL, "vs_copy"),
        depth: stage("depth copy", DEPTH_COPY_WGSL, "fs_copy_depth"),
        stencil_vertex: stage("stencil copy", STENCIL_COPY_WGSL, "vs_copy"),
        stencil: stage("stencil copy", STENCIL_COPY_WGSL, "fs_copy_stencil"),
    }
});

/// The pass states of a depth copy: depth written, always passing; and
/// stencil bit `bit` replaced with the reference, always passing, depth
/// neither tested nor written.
fn depth_copy_state() -> PassState {
    PassState { depth_write: true, depth_compare: CompareKey::new(wgpu::CompareFunction::Always), ..PassState::default() }
}

fn stencil_copy_state(bit: u32) -> PassState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Replace,
        pass_op: wgpu::StencilOperation::Replace,
    };
    let stencil = wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 1 << bit };
    PassState {
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        stencil: StencilKey::new(&stencil),
        ..PassState::default()
    }
}

/// The pipelines and inputs of a copy from `from` to `to`, both with a
/// depth aspect. `None` while a pipeline is built (counted as waiting) or
/// when the copy cannot be made (an error).
fn prepare_depth_copy(cx: &Context<'_>, stage: &StageDesc, from: TargetRef, to: TargetRef, caches: &ResourceCaches, stats: &mut FrameStats) -> Option<PreparedDepthCopy> {
    let name = stage.name;
    let (Some(source), Some(dest)) = (cx.target(from), cx.target(to)) else {
        stats.error(format!("stage {name} copies between targets that differ or are missing"));
        return None;
    };
    if from == to || source.size != dest.size {
        stats.error(format!("stage {name} copies between targets that differ or are missing"));
        return None;
    }
    if !source.texture.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING) || !dest.texture.usage().contains(wgpu::TextureUsages::RENDER_ATTACHMENT) {
        stats.error(format!("stage {name} copies depth from a target it cannot sample or into one it cannot render to"));
        return None;
    }
    let Some(depth_view) = cx.sample_view(from) else {
        stats.error(format!("stage {name} copies from a target the frame does not have"));
        return None;
    };
    let gpu = cx.gpu;
    let layout = |label: &str, sample_type| {
        Arc::new(gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(label),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            }],
        }))
    };
    let inputs = |label: &str, layout: &wgpu::BindGroupLayout, view: &wgpu::TextureView| {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) }],
        })
    };
    let targets = TargetSet { color: Vec::new(), depth: Some(to), inputs: Vec::new() }.id(cx.formats);
    let depth_format = Some(dest.format);
    let request = |vertex: &ShaderStage, fragment: &ShaderStage, state: PassState, group: &Arc<wgpu::BindGroupLayout>, stats: &mut FrameStats| {
        let key = PipelineKey { vertex: vertex.id(), fragment: Some(fragment.id()), layout: VertexLayoutId(0), targets, state };
        let (vertex, fragment, group, label) = (vertex.clone(), fragment.clone(), group.clone(), name.to_owned());
        pipeline(caches, &key, stats, move || PipelineDesc {
            label,
            vertex: vertex.desc(),
            fragment: Some(fragment.desc()),
            buffers: Vec::new(),
            bind_group_layouts: vec![Some(group)],
            color_formats: Vec::new(),
            depth_format,
            state: PassState::default(),
            sample_count: 1,
        })
    };
    let shaders = &*DEPTH_COPY_SHADERS;
    let depth_layout = layout("depth copy source", wgpu::TextureSampleType::Float { filterable: false });
    // Every pipeline is requested before any is waited for, so they build
    // together.
    let depth = request(&shaders.depth_vertex, &shaders.depth, depth_copy_state(), &depth_layout, &mut *stats);
    let both_stencil = source.format.has_stencil_aspect() && dest.format.has_stencil_aspect();
    let stencil = both_stencil.then(|| {
        let stencil_layout = layout("stencil copy source", wgpu::TextureSampleType::Uint);
        let pipelines: Vec<Option<Arc<wgpu::RenderPipeline>>> =
            (0..8).map(|bit| request(&shaders.stencil_vertex, &shaders.stencil, stencil_copy_state(bit), &stencil_layout, &mut *stats)).collect();
        let view = source.texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("stencil copy source"),
            aspect: wgpu::TextureAspect::StencilOnly,
            ..wgpu::TextureViewDescriptor::default()
        });
        (pipelines, inputs("stencil copy source", &stencil_layout, &view))
    });
    let depth = depth?;
    let stencil = match stencil {
        Some((pipelines, group)) => Some((pipelines.into_iter().collect::<Option<Vec<_>>>()?, group)),
        None => None,
    };
    Some(PreparedDepthCopy { depth, depth_inputs: inputs("depth copy source", &depth_layout, depth_view), stencil })
}

/// Record a prepared depth copy into `dest`: its depth cleared then written
/// everywhere; its stencil cleared and copied bit by bit where the copy
/// has stencil passes, else kept.
fn record_depth_copy(enc: &mut wgpu::CommandEncoder, name: &str, dest: &GpuTexture, copy: &PreparedDepthCopy) {
    let stencil_ops = dest.format.has_stencil_aspect().then(|| wgpu::Operations {
        load: if copy.stencil.is_some() { wgpu::LoadOp::Clear(0) } else { wgpu::LoadOp::Load },
        store: wgpu::StoreOp::Store,
    });
    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(name),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &dest.view,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
            stencil_ops,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&copy.depth);
    pass.set_bind_group(0, &copy.depth_inputs, &[]);
    pass.draw(0..3, 0..1);
    if let Some((pipelines, inputs)) = &copy.stencil {
        pass.set_stencil_reference(0xff);
        for (bit, pipeline) in (0u32..).zip(pipelines) {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, inputs, &[]);
            pass.draw(0..3, bit..bit + 1);
        }
    }
}

/// The rectangle a stage's draws are cut to, `[x, y, width, height]`: its
/// scissor clamped to its targets of `size`, met with its viewport (which
/// scissors to itself); `None` is the whole target. An empty rectangle
/// (width or height 0) draws nothing.
pub fn stage_scissor(scissor: Option<[u32; 4]>, viewport: Option<[u32; 4]>, size: [u32; 2]) -> Option<[u32; 4]> {
    let ends = |[x, y, w, h]: [u32; 4]| [x, y, x.saturating_add(w), y.saturating_add(h)];
    let Some([x0, y0, x1, y1]) = scissor.map(ends) else { return viewport };
    let [mut x0, mut y0, mut x1, mut y1] = [x0.min(size[0]), y0.min(size[1]), x1.min(size[0]), y1.min(size[1])];
    if let Some([vx0, vy0, vx1, vy1]) = viewport.map(ends) {
        x0 = x0.max(vx0);
        y0 = y0.max(vy0);
        x1 = x1.min(vx1);
        y1 = y1.min(vy1);
    }
    Some([x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)])
}

/// Groups 0, 2 and 3 of a standard layout: the uniform ring at a dynamic
/// offset, the empty storage group (`None` where the layout's storage group
/// has bindings: each draw then binds its own), the records.
fn shared_groups(
    gpu: &Gpu,
    layout: &StandardLayout,
    uniforms: &wgpu::Buffer,
    binding_size: u64,
    records: &wgpu::Buffer,
    empty_storage: bool,
) -> (wgpu::BindGroup, Option<wgpu::BindGroup>, wgpu::BindGroup) {
    let make = |label: &str, layout: &wgpu::BindGroupLayout, entries: &[wgpu::BindGroupEntry<'_>]| {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(label), layout, entries })
    };
    (
        make(
            "pass uniforms",
            &layout.groups[0],
            &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: uniforms,
                    offset: 0,
                    size: wgpu::BufferSize::new(binding_size),
                }),
            }],
        ),
        empty_storage.then(|| make("pass storage", &layout.groups[2], &[])),
        make("instance records", &layout.groups[3], &[wgpu::BindGroupEntry { binding: 0, resource: records.as_entire_binding() }]),
    )
}

fn load<T>(clear: Option<T>) -> wgpu::LoadOp<T> {
    clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear)
}

/// Record `frame` of `scene`'s visible set into `enc`, rendering to `out`.
#[allow(clippy::too_many_arguments, reason = "the frozen P0 signature: each is a separate owner's input")]
pub fn run_frame(
    gpu: &Gpu,
    frame: &FrameDesc,
    scene: &Scene,
    vis: &VisibleSet,
    caches: &mut ResourceCaches,
    view: &View,
    enc: &mut wgpu::CommandEncoder,
    out: &SceneTargets,
) -> FrameStats {
    caches.begin_frame();
    caches.meshes.frame.texture_groups.next_frame();
    // What the texture workers decoded since the last frame, under the
    // frame's upload budget (LOAD-PERF H; nothing without workers).
    caches.textures.upload_decoded(gpu, crate::app::model_preview::next::cache::textures::UPLOAD_BYTES_PER_FRAME);
    // Caches made without `ResourceCaches::new` lack the built-in stages.
    if caches.shaders.stage(plain::full_screen_vertex()).is_none() {
        plain::register(&mut caches.shaders);
    }
    for shader in &frame.shaders {
        caches.shaders.register(shader.clone());
    }
    let mut stats = FrameStats::default();
    let formats = TargetFormats {
        hdr: out.hdr.format,
        ldr: out.ldr.format,
        depth: out.depth.format,
        frame: frame.targets.iter().map(|t| t.format).collect(),
    };
    let planning = std::time::Instant::now();
    let plan = plan_frame(frame, scene, vis, view, &formats);
    stats.plan_us = planning.elapsed().as_micros() as u32;
    let preparing = std::time::Instant::now();
    stats.parts_without_pass = plan.parts_without_pass;
    stats.layout_mismatches = plan.layout_mismatches;
    let uploads_before = (caches.textures.uploads, caches.meshes.uploads);
    // Each frame target is its own texture: two of one format and size
    // are told apart by their ordinal.
    let ordinals = frame.target_ordinals(out.size);
    let extra: Vec<Arc<GpuTexture>> = frame
        .targets
        .iter()
        .zip(&ordinals)
        .map(|(t, &nth)| caches.meshes.frame.target_nth(gpu, t.format, t.size_at(out.size), nth))
        .collect();
    let depth_views: Vec<Option<wgpu::TextureView>> = [&out.hdr, &out.ldr, &out.depth]
        .into_iter()
        .chain(extra.iter().map(|t| &**t))
        .map(|t| t.format.has_stencil_aspect().then(|| caches.meshes.frame.texture_groups.depth_view(&t.texture)))
        .collect();
    // Each stage's header, from its own view where it has one.
    let headers: Vec<Vec<u8>> = frame.stages.iter().map(|stage| header(stage_view(stage, view, vis).0, scene)).collect();
    let cx = Context { gpu, scene, formats: &formats, out, extra: &extra, depth_views: &depth_views };

    let mut draws: Vec<Vec<Prepared>> = Vec::with_capacity(frame.stages.len());
    let mut full_screen: Vec<Option<PreparedFullScreen>> = Vec::with_capacity(frame.stages.len());
    let mut depth_copies: Vec<Option<PreparedDepthCopy>> = Vec::with_capacity(frame.stages.len());
    for ((stage, planned), header) in frame.stages.iter().zip(&plan.stages).zip(&headers) {
        let own_view = stage_view(stage, view, vis).0;
        let lines = stage.state_override.as_ref().is_some_and(|s| s.polygon == PolygonKey::LINE);
        if lines && !gpu.has(wgpu::Features::POLYGON_MODE_LINE) {
            stats.stages_skipped += 1;
        }
        let mut prepared = Vec::new();
        let mut screen = None;
        let mut depth_copy = None;
        match &stage.kind {
            StageKind::Draw => {
                for batch in &planned.batches {
                    let range = batch.first as usize..(batch.first + batch.count) as usize;
                    let inputs = DrawInputs { view: own_view, header, instances: &plan.record_instances[range] };
                    if let Some(draw) = prepare_batch(&cx, stage, batch, &inputs, caches, &mut stats) {
                        prepared.push(draw);
                    }
                }
            }
            StageKind::FullScreen(fragment) => screen = prepare_full_screen(&cx, stage, *fragment, None, caches, &mut stats),
            StageKind::FullScreenWith { fragment, constants } => screen = prepare_full_screen(&cx, stage, *fragment, Some(constants), caches, &mut stats),
            StageKind::Copy { from, to } => {
                let (from, to) = (TargetRef::from_index(*from), TargetRef::from_index(*to));
                if cx.depth_copy(from, to) {
                    depth_copy = prepare_depth_copy(&cx, stage, from, to, caches, &mut stats);
                }
            }
            StageKind::Clear => {}
        }
        draws.push(prepared);
        full_screen.push(screen);
        depth_copies.push(depth_copy);
    }

    stats.uniform_bytes = caches.meshes.frame.uniforms.len() as u64;
    stats.record_bytes = plan.records.len() as u64;
    caches.meshes.frame.uniforms.flush(gpu);
    let records = caches.meshes.frame.write_records(gpu, &plan.records).clone();
    let uniforms = caches.meshes.frame.uniforms.buffer().cloned();
    let binding_size = caches.meshes.frame.uniforms.binding_size();
    let mut shared: HashMap<usize, (wgpu::BindGroup, Option<wgpu::BindGroup>, wgpu::BindGroup)> = HashMap::new();
    if let Some(uniforms) = &uniforms {
        for draw in draws.iter().flatten() {
            shared
                .entry(Arc::as_ptr(&draw.layout) as usize)
                .or_insert_with(|| {
                    stats.bind_groups_made += 2 + u32::from(draw.storage.is_none());
                    shared_groups(gpu, &draw.layout, uniforms, binding_size, &records, draw.storage.is_none())
                });
        }
    }
    stats.bind_groups_made += full_screen.iter().flatten().count() as u32;
    stats.prepare_us = preparing.elapsed().as_micros() as u32;
    let recording = std::time::Instant::now();

    for (s, stage) in frame.stages.iter().enumerate() {
        if let StageKind::Copy { from, to } = stage.kind {
            let (from, to) = (TargetRef::from_index(from), TargetRef::from_index(to));
            if cx.depth_copy(from, to) {
                // Made by render passes; not yet (pipelines pending, counted)
                // or never (the error is reported) without its preparation.
                if let (Some(copy), Some(dest)) = (&depth_copies[s], cx.target(to)) {
                    record_depth_copy(enc, stage.name, dest, copy);
                    stats.stages += 1;
                }
                continue;
            }
            let (from, to) = (cx.target(from), cx.target(to));
            match (from, to) {
                (Some(from), Some(to)) if from.format == to.format && from.size == to.size => {
                    enc.copy_texture_to_texture(
                        from.texture.as_image_copy(),
                        to.texture.as_image_copy(),
                        wgpu::Extent3d { width: from.size[0], height: from.size[1], depth_or_array_layers: 1 },
                    );
                    stats.stages += 1;
                }
                _ => stats.error(format!("stage {} copies between targets that differ or are missing", stage.name)),
            }
            continue;
        }
        // A stage's attachments are one size, and its viewport lies inside.
        let sizes: Vec<[u32; 3]> = stage.targets.color.iter().chain(&stage.targets.depth).filter_map(|t| cx.target(*t)).map(|t| t.size).collect();
        if sizes.windows(2).any(|pair| pair[0] != pair[1]) {
            stats.error(format!("stage {} renders to targets of different sizes", stage.name));
            continue;
        }
        let viewport = stage.view.as_ref().and_then(|own| own.viewport);
        if let (Some([x, y, w, h]), Some(size)) = (viewport, sizes.first()) {
            let inside = w > 0 && h > 0 && u64::from(x) + u64::from(w) <= u64::from(size[0]) && u64::from(y) + u64::from(h) <= u64::from(size[1]);
            if !inside {
                stats.error(format!("stage {}'s viewport {:?} is not inside its {}x{} targets", stage.name, [x, y, w, h], size[0], size[1]));
                continue;
            }
        }
        let clear = stage.clear.unwrap_or_default();
        let read_only = stage.depth_read_only;
        if read_only && stage.targets.depth.is_some() && (clear.depth.is_some() || clear.stencil.is_some()) {
            stats.error(format!("stage {} clears a read-only depth target; the clear is not made", stage.name));
        }
        let color_attachments: Vec<Option<wgpu::RenderPassColorAttachment<'_>>> = stage
            .targets
            .color
            .iter()
            .map(|t| {
                cx.target(*t).map(|texture| wgpu::RenderPassColorAttachment {
                    view: &texture.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: load(clear.color.map(|c| wgpu::Color { r: c[0], g: c[1], b: c[2], a: c[3] })),
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        // Read-only: no depth or stencil operations, so the stage's passes
        // can sample the target while testing against it.
        let depth_stencil_attachment = stage.targets.depth.and_then(|t| cx.target(t)).map(|texture| wgpu::RenderPassDepthStencilAttachment {
            view: &texture.view,
            depth_ops: (!read_only).then(|| wgpu::Operations { load: load(clear.depth), store: wgpu::StoreOp::Store }),
            stencil_ops: (!read_only && texture.format.has_stencil_aspect())
                .then(|| wgpu::Operations { load: load(clear.stencil), store: wgpu::StoreOp::Store }),
        });
        #[cfg(test)]
        let timing = STAGE_TIMER.with_borrow_mut(|timer| timer.as_mut().and_then(|timer| timer.next(stage.name)));
        #[cfg(not(test))]
        let timing: Option<(wgpu::QuerySet, u32)> = None;
        let timestamp_writes = timing.as_ref().map(|(set, at)| wgpu::RenderPassTimestampWrites {
            query_set: set,
            beginning_of_pass_write_index: Some(*at),
            end_of_pass_write_index: Some(at + 1),
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(stage.name),
            color_attachments: &color_attachments,
            depth_stencil_attachment,
            timestamp_writes,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_stencil_reference(stage.stencil_reference);
        let mut reference = stage.stencil_reference;
        // The stage's blend constant, and each material's own where it has
        // one. Always set at the start of the pass: wgpu refuses a draw whose
        // pipeline blends with the constant unless the pass has set one, even
        // to its default 0.
        let stage_constant = stage.blend_constant.unwrap_or([0.0; 4]);
        let colour = |c: [f64; 4]| wgpu::Color { r: c[0], g: c[1], b: c[2], a: c[3] };
        pass.set_blend_constant(colour(stage_constant));
        let mut constant = stage_constant;
        if let Some([x, y, w, h]) = viewport {
            pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
        }
        // The viewport scissors to itself; the stage's own scissor, clamped
        // to the targets, cuts it further. Empty, the pass only clears.
        let scissor = sizes.first().and_then(|size| stage_scissor(stage.scissor, viewport, [size[0], size[1]]));
        let empty = scissor.is_some_and(|[_, _, w, h]| w == 0 || h == 0);
        if let (Some([x, y, w, h]), false) = (scissor, empty) {
            pass.set_scissor_rect(x, y, w, h);
        }
        let stage_draws: &[Prepared] = if empty { &[] } else { &draws[s] };
        let mut last_pipeline: Option<&wgpu::RenderPipeline> = None;
        for draw in stage_draws {
            let Some(groups) = shared.get(&(Arc::as_ptr(&draw.layout) as usize)) else {
                // No uniform buffer was made (no draw pushed a block): the
                // draw cannot bind its groups, so it is reported, not counted
                // as drawn silently.
                stats.error(format!("stage {}: a draw has no uniform group (its block is empty) and is skipped", stage.name));
                continue;
            };
            let wanted = draw.blend_constant.unwrap_or(stage_constant);
            if wanted != constant {
                pass.set_blend_constant(colour(wanted));
                constant = wanted;
            }
            let wanted = draw.stencil_reference.unwrap_or(stage.stencil_reference);
            if wanted != reference {
                pass.set_stencil_reference(wanted);
                reference = wanted;
            }
            if last_pipeline.is_none_or(|last| *last != *draw.pipeline) {
                stats.pipeline_switches += 1;
                last_pipeline = Some(&draw.pipeline);
            }
            pass.set_pipeline(&draw.pipeline);
            let Some(storage) = draw.storage.as_ref().or(groups.1.as_ref()) else {
                stats.error(format!("stage {}: a draw has no storage group and is skipped", stage.name));
                continue;
            };
            pass.set_bind_group(UNIFORM_GROUP, &groups.0, &[draw.offset]);
            pass.set_bind_group(TEXTURE_GROUP, &draw.textures, &[]);
            pass.set_bind_group(STORAGE_GROUP, storage, &[]);
            pass.set_bind_group(INSTANCE_GROUP, &groups.2, &[]);
            pass.set_vertex_buffer(0, draw.mesh.vertices.slice(..));
            for (slot, &stream) in draw.streams.iter().enumerate() {
                if let Some(Some(buffer)) = draw.mesh.streams.get(stream) {
                    pass.set_vertex_buffer(slot as u32 + 1, buffer.slice(..));
                }
            }
            pass.set_index_buffer(draw.mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(draw.indices.clone(), 0, draw.instances.clone());
        }
        if let (Some(screen), false) = (&full_screen[s], empty) {
            stats.pipeline_switches += 1;
            pass.set_pipeline(&screen.pipeline);
            pass.set_bind_group(0, &screen.inputs, &[]);
            pass.draw(0..3, 0..1);
        }
        stats.stages += 1;
    }

    stats.record_us = recording.elapsed().as_micros() as u32;
    let (texture_evictions, mesh_evictions) = caches.end_frame();
    stats.texture_evictions = texture_evictions;
    stats.mesh_evictions = mesh_evictions;
    stats.texture_uploads = caches.textures.uploads - uploads_before.0;
    stats.mesh_uploads = caches.meshes.uploads - uploads_before.1;
    stats.pipelines_pending = caches.pipelines.pending() as u32;
    stats
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
    use crate::app::model_preview::next::gpu::ShaderId;
    use blam_sim::math::bounds::Aabb;
    use blam_sim::math::bounds::scale_translation;
    use crate::app::model_preview::next::scene::instance::{FadeRange, Instance, InstanceLighting, PickId};
    use crate::app::model_preview::next::scene::material::{MaterialEntry, MaterialPasses, SortLayer, VertexKind};
    use crate::app::model_preview::next::scene::mesh::{MeshDesc, MeshEntry, MeshPart, PartKind, SortPoint, VertexLayout};
    use crate::app::model_preview::next::scene::EntryName;
    use crate::app::model_preview::next::stages::desc::{ClearValues, PassFilter, Select, StageView, TargetSet};
    use crate::app::model_preview::next::stages::plain::{PlainColour, PlainMaterial, plain_frame};
    use blam_tags::math::RealPoint3d;

    /// A box of `size` about the origin in the plain layout, one part.
    pub(crate) fn cube(material: MaterialId, kind: PartKind, size: f32) -> MeshEntry {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let h = size * 0.5;
        let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ([-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        ];
        for (n, u, v) in faces {
            let base = (vertices.len() / 32) as u32;
            for (a, b) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let p: [f32; 3] = std::array::from_fn(|i| (n[i] + a * u[i] + b * v[i]) * h);
                let uv = [(a + 1.0) * 0.5, (b + 1.0) * 0.5];
                for value in p.iter().chain(&n).chain(&uv) {
                    vertices.extend_from_slice(&value.to_le_bytes());
                }
            }
            indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        MeshEntry {
            desc: MeshDesc {
                layout: VertexLayout::plain(),
                vertices: Arc::from(vertices),
                indices: Arc::from(indices),
                parts: vec![MeshPart { index_start: 0, index_count: 36, material, kind, sort: None }],
                streams: Vec::new(),
                bounds: Aabb { min: [-h; 3], max: [h; 3] },
            },
        }
    }

    pub(crate) fn place(mesh: u32, transform: [f32; 12], index: u32) -> Instance {
        Instance {
            mesh: MeshId(mesh),
            transform,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: Some((0, (index % 7) as u16)),
            tags: DrawableTags::INSTANCE,
            pick: PickId::instance(index),
        }
    }

    pub(crate) fn material(color: [f32; 4]) -> MaterialEntry {
        MaterialEntry { passes: Arc::new(PlainMaterial::new(color)) }
    }

    fn view_down_x(x: f32) -> View {
        FreeCamera { position: RealPoint3d { x, y: 0.0, z: 0.0 }, fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view([256, 144])
    }

    fn all_visible(scene: &Scene) -> VisibleSet {
        VisibleSet { instances: (0..scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() }
    }

    fn formats() -> TargetFormats {
        TargetFormats::scene(&FrameDesc::default())
    }

    /// A material with no pass for one entry and a custom layout.
    struct Picky {
        layout: VertexLayoutId,
    }

    impl MaterialPasses for Picky {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
            let _ = vertex;
            (entry == plain::MATERIAL).then(|| PassRef {
                vertex: ShaderId(1),
                fragment: Some(ShaderId(2)),
                layout: self.layout,
                interface: None,
                state: PassState::opaque(),
            })
        }

        fn sort_layer(&self) -> SortLayer {
            SortLayer::PRE
        }
    }

    #[test]
    fn pipeline_keys_are_equal_exactly_when_their_inputs_are() {
        let material = PlainMaterial::new([1.0; 4]);
        let a = material.pass(plain::MATERIAL, VertexKind::World).expect("pass");
        let b = PlainMaterial::new([0.0, 1.0, 0.0, 1.0]).pass(plain::MATERIAL, VertexKind::Rigid).expect("pass");
        let targets = TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() }.id(&formats());
        let other_targets = TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: Vec::new() }.id(&formats());
        // Another colour is a uniform, not a pipeline.
        assert_eq!(pipeline_key(&a, targets, None), pipeline_key(&b, targets, None));
        let mut set = std::collections::HashSet::new();
        set.insert(pipeline_key(&a, targets, None));
        assert!(set.contains(&pipeline_key(&b, targets, None)), "equal keys hash alike");
        assert_ne!(pipeline_key(&a, targets, None), pipeline_key(&a, other_targets, None), "targets are part of the key");
        let wire = plain::wire_state();
        let overridden = pipeline_key(&a, targets, Some(&wire));
        assert_ne!(overridden, pipeline_key(&a, targets, None), "an override is part of the key");
        assert_eq!(overridden.state, wire, "the override replaces the pass's state");
        let cluster = material.pass(plain::CLUSTER, VertexKind::World).expect("pass");
        assert_ne!(pipeline_key(&a, targets, None), pipeline_key(&cluster, targets, None), "another fragment stage");
        let culled = PassState { cull: CullKey::BACK, ..a.state };
        assert_ne!(pipeline_key(&a, targets, Some(&culled)), pipeline_key(&a, targets, None), "one state bit differs");
    }

    /// F16-FAN: per-frame readers take a moving instance where its motion
    /// has it now: `Scene::instance_now` and the culling sphere
    /// (`instance_sphere`) follow it. Control: with no motion both read the
    /// instance's own transform.
    #[test]
    fn per_frame_readers_follow_a_moving_instance() {
        struct Away;
        impl crate::app::model_preview::next::scene::InstanceMotion for Away {
            fn transform_at(&self, time: f32) -> Option<[f32; 12]> {
                Some(scale_translation(1.0, [10.0 + time, 0.0, 0.0]))
            }
        }
        let mut scene = Scene {
            materials: vec![material([1.0; 4])],
            meshes: vec![cube(MaterialId(0), PartKind::Opaque, 1.0)],
            instances: vec![place(0, scale_translation(1.0, [10.0, 0.0, 0.0]), 0)],
            ..Scene::default()
        };
        let read = |scene: &Scene| {
            let now = scene.instance_now(0).expect("placed").transform[9];
            let sphere = crate::app::model_preview::next::scene::cull::instance_sphere(scene, 0).expect("a sphere").center[0];
            (now, sphere)
        };
        let (now, sphere) = read(&scene);
        assert_eq!(now, 10.0, "control: its own transform");
        assert!((sphere - 10.0).abs() < 1.0, "{sphere}");
        scene.moving.insert(0, Arc::new(Away));
        scene.constants.view.time = 5.0;
        let (now, sphere) = read(&scene);
        assert_eq!(now, 15.0, "where its motion has it");
        assert!((sphere - 15.0).abs() < 1.0, "{sphere}");
    }

    /// PROJ: an instance that moves with the clock (`Scene::moving`, a
    /// projectile's lens flare) is recorded where its motion has it at the
    /// scene's view time, and not drawn while its motion has it nowhere.
    /// Control: with no motion the record is the instance's own transform.
    #[test]
    fn a_moving_instance_is_recorded_where_its_motion_puts_it() {
        struct Rising;
        impl crate::app::model_preview::next::scene::InstanceMotion for Rising {
            fn transform_at(&self, time: f32) -> Option<[f32; 12]> {
                (time < 5.0).then(|| scale_translation(1.0, [10.0, 0.0, time]))
            }
        }
        let mut scene = Scene {
            materials: vec![material([1.0; 4])],
            meshes: vec![cube(MaterialId(0), PartKind::Opaque, 1.0)],
            instances: vec![place(0, scale_translation(1.0, [10.0, 0.0, -1.0]), 0)],
            ..Scene::default()
        };
        let frame = plain_frame(PlainColour::Material, false);
        // Row 2's w, the record's z translation (`push_record`'s rows).
        let recorded_z = |scene: &Scene| {
            let plan = plan_frame(&frame, scene, &all_visible(scene), &view_down_x(0.0), &formats());
            (plan.record_count() > 0).then(|| f32::from_le_bytes(plan.records[44..48].try_into().expect("four bytes")))
        };
        assert_eq!(recorded_z(&scene), Some(-1.0), "control: its own transform");
        scene.moving.insert(0, Arc::new(Rising));
        scene.constants.view.time = 2.0;
        assert_eq!(recorded_z(&scene), Some(2.0), "where its motion has it now");
        scene.constants.view.time = 6.0;
        assert_eq!(recorded_z(&scene), None, "nowhere: not drawn");
    }

    #[test]
    fn ten_thousand_instances_batch_by_mesh_part_and_material() {
        let scene = Scene {
            materials: (0..4).map(|m| material([m as f32 / 4.0, 0.5, 0.5, 1.0])).collect(),
            meshes: (0..3).map(|m| cube(MaterialId(m % 4), PartKind::Opaque, 1.0)).collect(),
            // Interleave meshes so state sorting has work to do.
            instances: (0..10_000u32).map(|i| place(i % 3, scale_translation(1.0, [10.0 + i as f32, 0.0, 0.0]), i)).collect(),
            ..Scene::default()
        };
        let frame = plain_frame(PlainColour::Material, false);
        let vis = all_visible(&scene);
        let plan = plan_frame(&frame, &scene, &vis, &view_down_x(0.0), &formats());
        let prepass = &plan.stages[0].batches;
        let colour = &plan.stages[1].batches;
        assert_eq!(colour.len(), 3, "one instanced draw per mesh");
        assert_eq!(colour.iter().map(|b| b.count).sum::<u32>(), 10_000);
        assert_eq!(prepass.len(), 3, "the prepass keeps batches whole");
        assert!(plan.stages[2].batches.is_empty(), "no transparent part");
        assert!(plan.stages[3].batches.is_empty(), "the encode draws no instance");
        // Each batch's records are its own instances, contiguous.
        for batch in colour {
            for r in batch.first..batch.first + batch.count {
                assert_eq!(scene.instances[plan.record_instance(r) as usize].mesh, batch.mesh);
            }
        }
        // The prepass draws the batch with the nearest instance first, and
        // within it near to far: mesh 0 holds instance 0 at x = 10.
        assert_eq!(prepass[0].mesh, MeshId(0));
        let first = plan.record_instance(prepass[0].first);
        let second = plan.record_instance(prepass[0].first + 1);
        assert!((first, second) == (0, 3), "near to far within the batch: {first}, {second}");
        assert_eq!(plan.record_count(), 20_000);
    }

    #[test]
    fn selection_filters_by_tag_part_kind_entry_and_layout() {
        let mut scene = Scene::default();
        let other_layout = {
            let mut layout = VertexLayout::plain();
            layout.stride = 44;
            layout.id()
        };
        scene.materials = vec![
            material([1.0; 4]),
            MaterialEntry { passes: Arc::new(Picky { layout: VertexLayout::plain().id() }) },
            MaterialEntry { passes: Arc::new(Picky { layout: other_layout }) },
        ];
        scene.meshes = vec![
            cube(MaterialId(0), PartKind::Opaque, 1.0),
            cube(MaterialId(0), PartKind::Transparent, 1.0),
            cube(MaterialId(1), PartKind::Opaque, 1.0),
            cube(MaterialId(2), PartKind::Opaque, 1.0),
        ];
        scene.instances = (0..4).map(|m| place(m, scale_translation(1.0, [10.0, m as f32, 0.0]), m)).collect();
        scene.instances[0].tags = DrawableTags::STRUCTURE;
        let stage = |entry, pass, tags| StageDesc {
            name: "test",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            clear: Some(ClearValues::default()),
            select: Select { tags, pass },
            entry,
            order: DrawOrder::StateSorted,
            state_override: None,
            stencil_reference: 0,
            depth_read_only: false,
            view: None,
            blend_constant: None,
            scissor: None,
        };
        let vis = all_visible(&scene);
        let run = |s: StageDesc| plan_frame(&FrameDesc { stages: vec![s], ..FrameDesc::default() }, &scene, &vis, &view_down_x(0.0), &formats());
        let plan = run(stage(plain::MATERIAL, PassFilter::Opaque, DrawableTags::ALL));
        let meshes: Vec<u32> = plan.stages[0].batches.iter().map(|b| b.mesh.0).collect();
        assert_eq!(meshes, vec![0, 2], "the transparent part is filtered out, mesh 3's layout does not match");
        assert_eq!(plan.layout_mismatches, 1);
        let plan = run(stage(plain::CLUSTER, PassFilter::All, DrawableTags::INSTANCE));
        let meshes: Vec<u32> = plan.stages[0].batches.iter().map(|b| b.mesh.0).collect();
        assert_eq!(meshes, vec![1], "the structure instance is not selected; Picky has no cluster pass");
        assert_eq!(plan.parts_without_pass, 2);
    }

    /// A mesh with a bound per-instance stream is drawn by passes naming its
    /// layout with the stream ([`MeshDesc::layout_id`]); a pass naming the
    /// bare per-vertex layout is a mismatch (the control), and a cube with
    /// no stream is still matched by its layout's own id.
    #[test]
    fn a_per_instance_stream_is_part_of_the_layout_passes_match() {
        use crate::app::model_preview::next::scene::StreamDesc;
        let mut instanced = cube(MaterialId(1), PartKind::Opaque, 1.0);
        instanced.desc.streams = vec![StreamDesc::per_instance(VertexLayout { stride: 16, attributes: Vec::new() }, Arc::from(vec![0u8; 48]))];
        let with_stream = instanced.desc.layout_id();
        assert_eq!(instanced.desc.stream_instances(), Some(3));
        let bare = cube(MaterialId(2), PartKind::Opaque, 1.0);
        let mut scene = Scene {
            materials: vec![
                material([1.0; 4]),
                MaterialEntry { passes: Arc::new(Picky { layout: with_stream }) },
                MaterialEntry { passes: Arc::new(Picky { layout: VertexLayout::plain().id() }) },
            ],
            ..Scene::default()
        };
        let mut mismatched = instanced.clone();
        mismatched.desc.parts[0].material = MaterialId(2);
        scene.meshes = vec![instanced, bare, mismatched];
        scene.instances = (0..3).map(|m| place(m, scale_translation(1.0, [10.0, m as f32, 0.0]), m)).collect();
        let stage = StageDesc {
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            select: Select { tags: DrawableTags::ALL, pass: PassFilter::All },
            entry: plain::MATERIAL,
            ..StageDesc::default()
        };
        let vis = all_visible(&scene);
        let plan = plan_frame(&FrameDesc { stages: vec![stage], ..FrameDesc::default() }, &scene, &vis, &view_down_x(0.0), &formats());
        let meshes: Vec<u32> = plan.stages[0].batches.iter().map(|b| b.mesh.0).collect();
        assert_eq!(meshes, vec![0, 1], "the instanced mesh and the bare cube draw");
        assert_eq!(plan.layout_mismatches, 1, "the control: the bare layout does not read the stream");
    }

    #[test]
    fn transparents_draw_by_layer_then_far_to_near() {
        let mut scene = Scene {
            materials: vec![material([1.0, 1.0, 1.0, 0.5]), MaterialEntry { passes: Arc::new(Picky { layout: VertexLayout::plain().id() }) }],
            ..Scene::default()
        };
        let mut sorted = cube(MaterialId(0), PartKind::Transparent, 1.0);
        // A sorting record 100 units ahead of the mesh origin.
        sorted.desc.parts[0].sort = Some(SortPoint { position: [100.0, 0.0, 0.0], farther: 0.0, plane: None });
        scene.meshes = vec![cube(MaterialId(0), PartKind::Transparent, 1.0), sorted, cube(MaterialId(1), PartKind::Transparent, 1.0)];
        scene.instances = vec![
            place(0, scale_translation(1.0, [10.0, 0.0, 0.0]), 0),
            place(0, scale_translation(1.0, [30.0, 0.0, 0.0]), 1),
            place(1, scale_translation(1.0, [20.0, 0.0, 0.0]), 2), // sorts at 120
            place(2, scale_translation(1.0, [5.0, 0.0, 0.0]), 3),  // layer PRE: first
            place(0, scale_translation(1.0, [40.0, 0.0, 0.0]), 4),
        ];
        let stage = StageDesc {
            name: "transparents",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            clear: None,
            select: Select { tags: DrawableTags::ALL, pass: PassFilter::Transparent },
            entry: plain::MATERIAL,
            order: DrawOrder::BackToFront,
            state_override: Some(plain::transparent_state()),
            stencil_reference: 0,
            depth_read_only: false,
            view: None,
            blend_constant: None,
            scissor: None,
        };
        let frame = FrameDesc { stages: vec![stage], ..FrameDesc::default() };
        let plan = plan_frame(&frame, &scene, &all_visible(&scene), &view_down_x(0.0), &formats());
        let order: Vec<u32> = (0..plan.record_count()).map(|r| plan.record_instance(r)).collect();
        assert_eq!(order, vec![3, 2, 4, 1, 0]);
        // 4, 1 and 0 are adjacent with the same mesh: one draw of three.
        let counts: Vec<u32> = plan.stages[0].batches.iter().map(|b| b.count).collect();
        assert_eq!(counts, vec![1, 1, 3]);
        assert!(plan.stages[0].batches.iter().all(|b| b.key.state.blend[0] == BlendKey::alpha()));
    }

    /// H3-SPLASH (010_jungle's waterfall pool and its splash): a sheet
    /// below the eye in two structure parts, each with its record's plane,
    /// and an emitter (a point) above the sheet whose distance lies between
    /// the parts'. The engine's plane split draws the emitter after the
    /// whole sheet, as it lies on the eye's side of it; by distance alone
    /// (the control: the same parts without planes) the nearer part drew
    /// over the splash, cutting it along the part's edges. An emitter below
    /// the sheet draws before it. Part B's record is in its mesh's space,
    /// placed 2 down by its instance, so the plane follows the instance.
    #[test]
    fn plane_parts_sort_about_their_planes_with_the_particles() {
        let sheet = |position: [f32; 3], d: f32, plane: bool| {
            let mut mesh = cube(MaterialId(0), PartKind::Transparent, 1.0);
            mesh.desc.parts[0].sort = Some(SortPoint { position, farther: 0.0, plane: plane.then_some(SortPlane { plane: [0.0, 0.0, 1.0, d], radius: 1.0 }) });
            mesh
        };
        let order_with = |planes: bool, emitter_z: f32| {
            let mut emitter = cube(MaterialId(0), PartKind::Transparent, 1.0);
            emitter.desc.parts[0].sort = Some(SortPoint { position: [6.0, 0.0, emitter_z], farther: 0.0, plane: None });
            let mut scene = Scene { materials: vec![material([1.0, 1.0, 1.0, 0.5])], ..Scene::default() };
            scene.meshes = vec![sheet([4.0, 0.0, -2.0], -2.0, planes), sheet([8.0, 0.0, 0.0], 0.0, planes), emitter];
            scene.instances = vec![
                place(0, scale_translation(1.0, [0.0; 3]), 0),         // A, near
                place(1, scale_translation(1.0, [0.0, 0.0, -2.0]), 1), // B, far
                place(2, scale_translation(1.0, [0.0; 3]), 2),         // the emitter
            ];
            let stage = StageDesc {
                name: "transparents",
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                select: Select { tags: DrawableTags::ALL, pass: PassFilter::Transparent },
                entry: plain::MATERIAL,
                order: DrawOrder::BackToFront,
                state_override: Some(plain::transparent_state()),
                ..StageDesc::default()
            };
            let plan = plan_frame(&FrameDesc { stages: vec![stage], ..FrameDesc::default() }, &scene, &all_visible(&scene), &view_down_x(0.0), &formats());
            (0..plan.record_count()).map(|r| plan.record_instance(r)).collect::<Vec<u32>>()
        };
        assert_eq!(order_with(true, -1.0), vec![1, 0, 2], "the splash above the sheet draws after all of it");
        assert_eq!(order_with(false, -1.0), vec![1, 2, 0], "the control: by distance the near part covers the splash");
        assert_eq!(order_with(true, -3.0), vec![2, 1, 0], "a splash below the sheet draws before it");
    }

    /// A plain material that keeps every instance its own draw, coloured
    /// by the parity of the instance drawn (red even, green odd): one
    /// material serving many instances.
    pub(crate) struct ByInstance {
        pub merges: bool,
    }

    impl MaterialPasses for ByInstance {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
            PlainMaterial::new([1.0; 4]).pass(entry, vertex)
        }

        fn textures(&self, entry: EntryName) -> Vec<crate::app::model_preview::next::scene::material::MaterialTexture> {
            PlainMaterial::new([1.0; 4]).textures(entry)
        }

        fn merges_instances(&self, entry: EntryName) -> bool {
            let _ = entry;
            self.merges
        }

        fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
            let color = if draw.instance.is_multiple_of(2) { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0, 1.0] };
            PlainMaterial::new(color).uniforms(entry)
        }
    }

    #[test]
    fn materials_that_keep_instances_apart_draw_each_alone() {
        let mut scene = Scene { materials: vec![MaterialEntry { passes: Arc::new(ByInstance { merges: false }) }], ..Scene::default() };
        scene.meshes = vec![cube(MaterialId(0), PartKind::Opaque, 1.0)];
        scene.instances = (0..3).map(|i| place(0, scale_translation(1.0, [10.0 + i as f32 * 3.0, 0.0, 0.0]), i)).collect();
        let frame = plain_frame(PlainColour::Material, false);
        let plan = plan_frame(&frame, &scene, &all_visible(&scene), &view_down_x(0.0), &formats());
        let colour = &plan.stages[1].batches;
        assert_eq!(colour.len(), 3, "one draw per instance");
        for batch in colour {
            assert_eq!(batch.count, 1);
            assert_eq!(plan.record_instances[batch.first as usize], batch.instance, "the batch names the instance its record places");
        }
        assert_eq!(plan.record_instances.len() as u32, plan.record_count());
        // The control: the same material merging draws them as one.
        scene.materials[0] = MaterialEntry { passes: Arc::new(ByInstance { merges: true }) };
        let plan = plan_frame(&frame, &scene, &all_visible(&scene), &view_down_x(0.0), &formats());
        let counts: Vec<u32> = plan.stages[1].batches.iter().map(|b| b.count).collect();
        assert_eq!(counts, vec![3]);
    }

    fn transparent_stage() -> StageDesc {
        StageDesc {
            name: "transparents",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            select: Select { tags: DrawableTags::ALL, pass: PassFilter::Transparent },
            entry: plain::MATERIAL,
            order: DrawOrder::BackToFront,
            state_override: Some(plain::transparent_state()),
            ..StageDesc::default()
        }
    }

    #[test]
    fn a_stage_with_its_own_view_orders_and_selects_by_it() {
        let mut scene = Scene { materials: vec![material([1.0, 1.0, 1.0, 0.5])], ..Scene::default() };
        scene.meshes = vec![cube(MaterialId(0), PartKind::Transparent, 1.0)];
        scene.instances = (0..3).map(|i| place(0, scale_translation(1.0, [10.0 + i as f32 * 10.0, 0.0, 0.0]), i)).collect();
        let vis = all_visible(&scene);
        let order = |stage: StageDesc| {
            let plan = plan_frame(&FrameDesc { stages: vec![stage], ..FrameDesc::default() }, &scene, &vis, &view_down_x(0.0), &formats());
            (0..plan.record_count()).map(|r| plan.record_instance(r)).collect::<Vec<u32>>()
        };
        assert_eq!(order(transparent_stage()), vec![2, 1, 0], "the frame's view, at 0 looking +x: far to near");
        // From x = 40 looking back (-x) the order turns over.
        let back = FreeCamera { position: RealPoint3d { x: 40.0, y: 0.0, z: 0.0 }, yaw: std::f32::consts::PI, fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view([256, 144]);
        let own = |visible| StageDesc { view: Some(Arc::new(StageView { view: back, visible, viewport: None })), ..transparent_stage() };
        assert_eq!(order(own(None)), vec![0, 1, 2], "the stage's view: far to near from x = 40");
        let only = VisibleSet { instances: vec![(1, 1.0)], objects: Vec::new() };
        assert_eq!(order(own(Some(only))), vec![1], "the stage's own instances");
    }

    #[test]
    fn read_only_stages_draw_without_depth_or_stencil_writes() {
        let scene = Scene {
            materials: vec![material([1.0; 4])],
            meshes: vec![cube(MaterialId(0), PartKind::Opaque, 1.0)],
            instances: vec![place(0, scale_translation(1.0, [10.0, 0.0, 0.0]), 0)],
            ..Scene::default()
        };
        let stage = |read_only| StageDesc {
            name: "opaque",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            select: Select { tags: DrawableTags::ALL, pass: PassFilter::Opaque },
            entry: plain::MATERIAL,
            depth_read_only: read_only,
            ..StageDesc::default()
        };
        let write = |read_only| {
            let plan = plan_frame(&FrameDesc { stages: vec![stage(read_only)], ..FrameDesc::default() }, &scene, &all_visible(&scene), &view_down_x(0.0), &formats());
            plan.stages[0].batches[0].key.state.depth_write
        };
        assert!(write(false), "a plain opaque pass writes depth");
        assert!(!write(true), "not against a read-only depth target");
        let face = wgpu::StencilFaceState { compare: wgpu::CompareFunction::Equal, fail_op: wgpu::StencilOperation::Keep, depth_fail_op: wgpu::StencilOperation::Keep, pass_op: wgpu::StencilOperation::Replace };
        let tested = PassState {
            stencil: StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 32, write_mask: 0xff }),
            ..PassState::opaque()
        };
        let read_only = read_only_state(tested.clone()).stencil.state();
        assert_eq!(read_only.write_mask, 0, "no stencil write");
        assert_eq!((read_only.front.compare, read_only.read_mask), (wgpu::CompareFunction::Equal, 32), "the stencil test stays");
        assert_ne!(read_only_state(tested.clone()), tested);
    }

    #[test]
    fn unfilterable_bindings_make_another_pipeline() {
        let pass = PlainMaterial::new([1.0; 4]).pass(plain::MATERIAL, VertexKind::World).expect("pass");
        let key = pipeline_key(&pass, TargetSet { color: vec![TargetRef::Hdr], depth: None, inputs: Vec::new() }.id(&formats()), None);
        assert_eq!(key_with_layout(&key, 0), key, "all filterable: the pass's own key");
        assert_ne!(key_with_layout(&key, 1), key, "an unfilterable texture is another layout");
        assert_ne!(key_with_layout(&key, 1), key_with_layout(&key, 2));
        assert_eq!(key_with_layout(&key, 2), key_with_layout(&key, 2));
    }

    #[test]
    fn scissors_clamp_to_the_targets_and_meet_the_viewport() {
        let size = [256, 144];
        assert_eq!(stage_scissor(None, None, size), None, "no scissor, no viewport: the whole target");
        assert_eq!(stage_scissor(Some([10, 20, 30, 40]), None, size), Some([10, 20, 30, 40]));
        assert_eq!(stage_scissor(Some([200, 100, 1000, 1000]), None, size), Some([200, 100, 56, 44]), "clamped, as GL's box past the framebuffer clips");
        assert_eq!(stage_scissor(Some([300, 0, 10, 10]), None, size), Some([256, 0, 0, 10]), "wholly outside: empty");
        assert_eq!(stage_scissor(None, Some([0, 0, 32, 32]), size), Some([0, 0, 32, 32]), "the viewport scissors to itself, as before");
        assert_eq!(stage_scissor(Some([16, 16, 64, 64]), Some([0, 0, 32, 32]), size), Some([16, 16, 16, 16]), "met with the viewport");
        assert_eq!(stage_scissor(Some([40, 40, 8, 8]), Some([0, 0, 32, 32]), size), Some([40, 40, 0, 0]), "apart from the viewport: empty");
        assert_eq!(stage_scissor(Some([u32::MAX, 0, u32::MAX, 5]), None, size), Some([256, 0, 0, 5]), "no overflow");
    }
}

/// The GPU gates: a 10,000-instance scene against its golden, a stage
/// reorder that must change the picture, and a 10% texture budget that
/// still draws with evictions counted. They need a windowless adapter and
/// skip (saying so) without one. Goldens are kept per adapter under
/// `stages/goldens/<adapter>/`; an adapter with none records it.
#[cfg(test)]
mod gpu_gates {
    use std::path::PathBuf;

    use super::tests::{ByInstance, cube, material, place};
    use super::*;
    use crate::app::model_preview::next::cache::Budget;
    use crate::app::model_preview::next::cache::textures::{OwnedTexture, TextureKey, TextureSource};
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CompareKey};
    use crate::app::model_preview::next::gpu::{DEPTH_FORMAT, TextureKind, read_back_rgba8, with_error_scope};
    use blam_sim::math::bounds::Aabb;
    use blam_sim::math::bounds::scale_translation;
    use crate::app::model_preview::next::scene::cull::cull;
    use crate::app::model_preview::next::scene::material::{MaterialEntry, MaterialPasses, MaterialTexture};
    use crate::app::model_preview::next::scene::{EntryName, VertexKind};
    use crate::app::model_preview::next::stages::desc::{ClearValues, PassFilter, Select, StageView, TargetDesc, TargetSet};
    use crate::app::model_preview::next::scene::mesh::{MeshDesc, MeshEntry, MeshPart, PartKind, VertexLayout};
    use crate::app::model_preview::next::stages::plain::{PlainColour, PlainMaterial, plain_frame};
    use blam_tags::bitmap::SubresourceOrder;
    use blam_tags::math::RealPoint3d;

    const SIZE: [u32; 2] = [256, 144];

    fn gpu() -> Option<Gpu> {
        match Gpu::windowless() {
            Ok(gpu) => {
                println!("adapter: {} ({})", gpu.info.name, gpu.adapter_key());
                Some(gpu)
            }
            Err(error) => {
                println!("SKIPPED: no windowless adapter ({error})");
                None
            }
        }
    }

    fn targets(gpu: &Gpu) -> SceneTargets {
        let make = |label, format, usage| {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: SIZE[0], height: SIZE[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            GpuTexture { texture, view, format, size: [SIZE[0], SIZE[1], 1], mips: 1 }
        };
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let depth_format = if gpu.has(wgpu::Features::DEPTH32FLOAT_STENCIL8) { DEPTH_FORMAT } else { wgpu::TextureFormat::Depth32Float };
        SceneTargets {
            size: SIZE,
            hdr: make("hdr", wgpu::TextureFormat::Rgba16Float, attach),
            depth: make("depth", depth_format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING),
            ldr: make("ldr", wgpu::TextureFormat::Rgba8Unorm, attach),
        }
    }

    /// Render until every pipeline is built; the picture and the stats of
    /// the frame that drew everything.
    fn render(gpu: &Gpu, caches: &mut ResourceCaches, scene: &Scene, frame: &FrameDesc, view: &View, out: &SceneTargets) -> (Vec<u8>, FrameStats) {
        let vis = cull(scene, view, None);
        for _ in 0..100 {
            let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let stats = run_frame(gpu, frame, scene, &vis, caches, view, &mut enc, out);
            gpu.queue.submit([enc.finish()]);
            if stats.draws_waiting == 0 {
                gpu.wait_idle();
                assert_eq!(stats.pipelines_failed, 0, "{:?}", stats.errors);
                return (read_back_rgba8(gpu, &out.ldr), stats);
            }
            caches.pipelines.wait_idle();
        }
        panic!("pipelines never finished");
    }

    /// Pixels differing by more than `tol` in some channel.
    fn differing(a: &[u8], b: &[u8], tol: u8) -> usize {
        assert_eq!(a.len(), b.len());
        a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x.iter().zip(*y).any(|(p, q)| p.abs_diff(*q) > tol)).count()
    }

    fn golden_path(gpu: &Gpu, name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/app/model_preview/next/stages/goldens")
            .join(gpu.adapter_key())
            .join(format!("{name}.rgba"))
    }

    /// The 10,000-instance scene: a 100 × 100 grid of boxes of three meshes,
    /// each with its own material, varied in height, with a row of eight
    /// transparent panes across the front.
    fn grid_scene() -> Scene {
        let mut scene = Scene {
            materials: (0..8)
                .map(|m| {
                    let t = m as f32 / 7.0;
                    material([0.2 + 0.8 * t, 0.9 - 0.6 * t, 0.3 + 0.4 * (t * 6.0).sin().abs(), 1.0])
                })
                .collect(),
            ..Scene::default()
        };
        scene.materials.push(material([0.9, 0.2, 0.2, 0.5]));
        scene.meshes = vec![
            cube(MaterialId(0), PartKind::Opaque, 1.0),
            cube(MaterialId(3), PartKind::Opaque, 0.7),
            cube(MaterialId(6), PartKind::Opaque, 1.3),
            cube(MaterialId(8), PartKind::Transparent, 2.0),
        ];
        let mut index = 0;
        for gx in 0..100u32 {
            for gy in 0..100u32 {
                let height = 0.5 + ((gx * 7 + gy * 13) % 5) as f32 * 0.5;
                let placed = place((gx + gy) % 3, scale_translation(height, [gx as f32 * 3.0, gy as f32 * 3.0 - 150.0, 0.0]), index);
                scene.instances.push(placed);
                index += 1;
            }
        }
        for pane in 0..8u32 {
            scene.instances.push(place(3, scale_translation(1.0, [-6.0, pane as f32 * 5.0 - 17.5, 1.5]), index));
            index += 1;
        }
        scene.bounds = Aabb { min: [-10.0, -150.0, -2.0], max: [300.0, 150.0, 4.0] };
        scene
    }

    fn grid_view() -> View {
        FreeCamera { position: RealPoint3d { x: -30.0, y: 0.0, z: 12.0 }, yaw: 0.0, pitch: -0.3, fov_y: 1.1, speed: 1.0 }.view(SIZE)
    }

    #[test]
    fn ten_thousand_instances_match_the_golden() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let scene = grid_scene();
        assert_eq!(scene.instances.len(), 10_008);
        let frame = plain_frame(PlainColour::Material, false);
        let view = grid_view();
        let (picture, stats) = render(&gpu, &mut caches, &scene, &frame, &view, &out);
        let visible = cull(&scene, &view, None).instances.len();
        println!("visible {visible}, draws {}, instances {}, triangles {}", stats.draws, stats.instances, stats.triangles);
        assert!(visible > 2_000, "the view sees much of the grid ({visible})");
        // The prepass draws the opaque ones, the colour pass the same, the
        // transparent stage the panes.
        assert!(stats.draws <= 3 + 3 + 8, "instanced: {} draws", stats.draws);
        // The clear colour, sRGB-encoded as the encode stage writes it.
        let encode = |l: f64| {
            let e = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
            (e * 255.0).round() as u8
        };
        let clear = [encode(plain::BACKGROUND[0]), encode(plain::BACKGROUND[1]), encode(plain::BACKGROUND[2]), 255];
        let drawn = differing(&picture, &clear.repeat(picture.len() / 4), 2);
        assert!(drawn > picture.len() / 4 / 5, "the grid covers much of the picture ({drawn} pixels)");
        // A moved camera must disagree with this picture.
        let moved = FreeCamera { position: RealPoint3d { x: -30.0, y: 20.0, z: 12.0 }, yaw: 0.2, pitch: -0.3, fov_y: 1.1, speed: 1.0 }.view(SIZE);
        let (moved_picture, moved_stats) = render(&gpu, &mut caches, &scene, &frame, &moved, &out);
        assert_eq!(moved_stats.mesh_uploads, 0, "each mesh definition was uploaded once");
        assert!(differing(&picture, &moved_picture, 8) > 1_000, "a moved camera changes the picture");
        let path = golden_path(&gpu, "plain_grid_10k");
        match std::fs::read(&path) {
            Ok(golden) => {
                let diff = differing(&picture, &golden, 8);
                assert!(diff <= picture.len() / 4 / 1000, "{diff} pixels differ from {}", path.display());
                assert!(differing(&moved_picture, &golden, 8) > 1_000, "the moved picture must not match the golden");
            }
            Err(_) => {
                std::fs::create_dir_all(path.parent().expect("a folder")).expect("the goldens folder");
                std::fs::write(&path, &picture).expect("the golden");
                println!("RECORDED {} (no golden for this adapter)", path.display());
            }
        }
    }

    #[test]
    fn reordering_stages_changes_the_picture_as_specified() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let scene = grid_scene();
        let view = grid_view();
        let frame = plain_frame(PlainColour::Material, false);
        let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
        assert_eq!(names[1..3], ["unlit colour", "transparents"]);
        // The transparents before the colour stage, which clears: they
        // vanish, leaving exactly the frame without them.
        let mut swapped = frame.clone();
        swapped.stages.swap(1, 2);
        let mut without = frame.clone();
        without.stages.remove(2);
        let (normal, stats) = render(&gpu, &mut caches, &scene, &frame, &view, &out);
        let (reordered, _) = render(&gpu, &mut caches, &scene, &swapped, &view, &out);
        let (opaque_only, _) = render(&gpu, &mut caches, &scene, &without, &view, &out);
        println!("transparent stage draws: {}", stats.draws);
        assert_eq!(differing(&reordered, &opaque_only, 0), 0, "drawn then cleared is not drawn");
        let changed = differing(&normal, &reordered, 8);
        assert!(changed > 200, "the panes are gone: {changed} pixels changed");
    }

    /// A 64 × 64 texture of one colour.
    struct Solid([u8; 4]);

    impl TextureSource for Solid {
        fn load(&self) -> Result<OwnedTexture, String> {
            Ok(OwnedTexture::Raw {
                format: wgpu::TextureFormat::Rgba8Unorm,
                kind: TextureKind::D2,
                width: 64,
                height: 64,
                mips: 1,
                order: SubresourceOrder::ChainMajor,
                bytes: self.0.repeat(64 * 64),
            })
        }
    }

    /// 32 textured boxes ahead (+x) and 32 behind (-x), each its own
    /// material and texture.
    fn textured_scene() -> Scene {
        let mut scene = Scene::default();
        for i in 0..64u32 {
            let texture = MaterialTexture {
                key: TextureKey::new("test\\solid", i),
                sampler: crate::app::model_preview::next::gpu::SamplerState::wrap(),
                source: Arc::new(Solid([(i * 4) as u8, 255 - (i * 4) as u8, 128, 255])),
            };
            scene.materials.push(MaterialEntry { passes: Arc::new(PlainMaterial { color: [1.0; 4], texture: Some(texture) }) });
            scene.meshes.push(cube(MaterialId(i), PartKind::Opaque, 1.0));
            let side = if i < 32 { 1.0 } else { -1.0 };
            let k = (i % 32) as f32;
            scene.instances.push(place(i, scale_translation(1.0, [side * (20.0 + (k % 4.0) * 2.0), (k / 4.0).floor() * 2.0 - 7.0, 0.0]), i));
        }
        scene
    }

    #[test]
    fn a_tenth_of_the_textures_still_draws_with_evictions_counted() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let scene = textured_scene();
        let frame = plain_frame(PlainColour::Material, false);
        let ahead = FreeCamera { fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view(SIZE);
        let behind = FreeCamera { yaw: std::f32::consts::PI, fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view(SIZE);
        assert_eq!(cull(&scene, &ahead, None).instances.len(), 32);
        assert_eq!(cull(&scene, &behind, None).instances.len(), 32);
        let texture_bytes = 64 * 64 * 4 * 64u64;

        let run = |budget: Budget| {
            let mut caches = ResourceCaches::new(&gpu, budget);
            let mut pictures = Vec::new();
            let mut stats = Vec::new();
            for view in [&ahead, &behind, &ahead, &behind, &ahead] {
                let (picture, frame_stats) = render(&gpu, &mut caches, &scene, &frame, view, &out);
                pictures.push(picture);
                stats.push(frame_stats);
            }
            let held = caches.textures.store.bytes();
            (pictures, stats, caches.textures.uploads, caches.meshes.store.bytes(), held)
        };
        // Unlimited first: what the meshes hold, and the control.
        let (control, control_stats, control_uploads, mesh_bytes, _) = run(Budget::UNLIMITED);
        assert!(control_stats.iter().all(|s| s.texture_evictions == 0), "an unlimited budget evicts nothing");
        assert_eq!(control_uploads, 64, "each texture once");
        let limit = mesh_bytes + texture_bytes / 10;
        let (pictures, stats, uploads, _, held) = run(Budget { limit_bytes: limit });
        for s in &stats {
            assert_eq!(s.missing_textures, 0);
            assert_eq!(s.instances, 64, "every box drawn, in the prepass and the colour pass");
        }
        let evictions: u64 = stats.iter().map(|s| s.texture_evictions).sum();
        println!("budget {limit} bytes: {evictions} evictions, {uploads} uploads, {held} texture bytes held at the end");
        assert!(evictions >= 3 * 32, "each turn evicts the half not in view ({evictions})");
        assert!(uploads > control_uploads, "evicted textures were uploaded again ({uploads})");
        assert!(stats[2].texture_uploads > 0);
        for (i, (picture, control)) in pictures.iter().zip(&control).enumerate() {
            assert_eq!(differing(picture, control, 0), 0, "frame {i} draws as the unlimited budget does");
        }
        assert!(differing(&pictures[0], &pictures[1], 8) > 100, "the two views differ");
    }
    /// A 64 × 64 red texture of shape `kind`.
    struct Shaped(TextureKind);

    impl TextureSource for Shaped {
        fn load(&self) -> Result<OwnedTexture, String> {
            let bytes = [255u8, 0, 0, 255].repeat(64 * 64 * self.0.layers() as usize);
            Ok(OwnedTexture::Raw { format: wgpu::TextureFormat::Rgba8Unorm, kind: self.0, width: 64, height: 64, mips: 1, order: SubresourceOrder::ChainMajor, bytes })
        }
    }

    /// A texture of another shape on the plain pass's 2D binding: a cube (as
    /// a Halo 2 BSP switch handed one) binds its face +X as a 2D view and
    /// draws its red, the mismatch still named; a volume binds the zero
    /// stand-in (`TextureCache::zero_of`: MCC binds the view unchanged, a
    /// mismatched view reads 0) and the box draws black, named; wgpu sees no invalid bind group
    /// either way (the frame runs in an error scope). The control, a 2D
    /// texture, draws red with no error.
    #[test]
    fn a_texture_of_another_shape_than_its_binding_binds_layer_0_or_the_stand_in() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let frame = plain_frame(PlainColour::Material, false);
        let view = ahead();
        let run = |kind: TextureKind, key: u32| {
            let mut caches = ResourceCaches::new(&gpu, Budget::default());
            let texture = MaterialTexture { key: TextureKey::new("test\\shaped", key), sampler: crate::app::model_preview::next::gpu::SamplerState::wrap(), source: Arc::new(Shaped(kind)) };
            let scene = Scene {
                materials: vec![MaterialEntry { passes: Arc::new(PlainMaterial { color: [1.0; 4], texture: Some(texture) }) }],
                meshes: vec![cube(MaterialId(0), PartKind::Opaque, 2.0)],
                instances: vec![place(0, scale_translation(1.0, [5.0, 0.0, 0.0]), 0)],
                ..Scene::default()
            };
            let stats = frame_once(&gpu, &mut caches, &scene, &frame, &view, &cull(&scene, &view, None), &out);
            (pixel(&read_back_rgba8(&gpu, &out.ldr), SIZE[0] / 2, SIZE[1] / 2), stats)
        };
        let (red, control) = run(TextureKind::D2, 0);
        println!("2D texture: {red:?}, errors {:?}", control.errors);
        assert_eq!((control.missing_textures, control.bind_groups_refused), (0, 0), "{:?}", control.errors);
        assert!(red[0] > 150 && red[1] < 60 && red[2] < 60, "control: the box samples its red texture: {red:?}");
        let (face, stats) = run(TextureKind::Cube, 1);
        println!("cube texture: {face:?}, errors {:?}", stats.errors);
        assert_eq!((stats.missing_textures, stats.bind_groups_refused), (0, 0), "{:?}", stats.errors);
        assert!(stats.errors.iter().any(|e| e.contains("test\\shaped #1") && e.contains("Cube") && e.contains("layer 0")), "{:?}", stats.errors);
        assert!(face[0] > 150 && face[1] < 60 && face[2] < 60, "the cube's face 0 red: {face:?}");
        let (zero, stats) = run(TextureKind::D3(2), 2);
        println!("volume texture: {zero:?}, errors {:?}", stats.errors);
        assert_eq!((stats.missing_textures, stats.bind_groups_refused), (0, 0), "{:?}", stats.errors);
        assert!(stats.errors.iter().any(|e| e.contains("test\\shaped #2") && e.contains("D3") && e.contains("zero")), "{:?}", stats.errors);
        assert!(zero.iter().take(3).all(|&c| c < 20), "the zero stand-in: {zero:?}");
    }

    /// One frame of `vis` from `view`, run until every pipeline is built,
    /// in a validation error scope (a refused binding or attachment fails
    /// the test rather than aborting).
    fn frame_once(gpu: &Gpu, caches: &mut ResourceCaches, scene: &Scene, frame: &FrameDesc, view: &View, vis: &VisibleSet, out: &SceneTargets) -> FrameStats {
        for _ in 0..100 {
            let stats = with_error_scope(gpu, || {
                let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                let stats = run_frame(gpu, frame, scene, vis, caches, view, &mut enc, out);
                gpu.queue.submit([enc.finish()]);
                stats
            })
            .unwrap_or_else(|error| panic!("wgpu refused the frame: {error}"));
            if stats.draws_waiting == 0 {
                gpu.wait_idle();
                assert_eq!(stats.pipelines_failed, 0, "{:?}", stats.errors);
                return stats;
            }
            caches.pipelines.wait_idle();
        }
        panic!("pipelines never finished");
    }

    fn pixel(picture: &[u8], x: u32, y: u32) -> [u8; 4] {
        let at = ((y * SIZE[0] + x) * 4) as usize;
        picture[at..at + 4].try_into().expect("four bytes")
    }

    /// Pixels where channel `c` exceeds 150 and the other two stay under 100.
    fn dominant(picture: &[u8], c: usize) -> usize {
        picture.chunks(4).filter(|p| p[c] > 150 && (0..3).filter(|&k| k != c).all(|k| p[k] < 100)).count()
    }

    fn encode_stage() -> StageDesc {
        plain_frame(PlainColour::Material, false).stages.pop().expect("the encode")
    }

    fn colour_stage(name: &'static str, tags: DrawableTags, clear: bool) -> StageDesc {
        StageDesc {
            name,
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            clear: clear.then_some(ClearValues { color: Some(plain::BACKGROUND), depth: Some(0.0), stencil: Some(0) }),
            select: Select { tags, pass: PassFilter::Opaque },
            entry: plain::MATERIAL,
            ..StageDesc::default()
        }
    }

    fn ahead() -> View {
        FreeCamera { fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view(SIZE)
    }

    fn sampling(target: TargetRef) -> MaterialEntry {
        let texture = MaterialTexture::frame(target, crate::app::model_preview::next::gpu::SamplerState::point_clamp());
        MaterialEntry { passes: Arc::new(PlainMaterial { color: [1.0; 4], texture: Some(texture) }) }
    }

    /// Two frame targets of one format, cleared red and green, and a box
    /// sampling one of them: it shows that one's colour. Keyed by format
    /// (the old executor) both were one texture, the green clear last, so
    /// the red case fails. Sampling the stage's own colour target is refused.
    #[test]
    fn two_frame_targets_of_one_format_sample_apart_as_material_textures() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let clear = |name, target, color| StageDesc {
            name,
            targets: TargetSet { color: vec![target], depth: None, inputs: Vec::new() },
            clear: Some(ClearValues { color: Some(color), depth: None, stencil: None }),
            ..StageDesc::default()
        };
        let frame = FrameDesc {
            targets: vec![
                TargetDesc { name: "a", format: wgpu::TextureFormat::Rgba16Float, size: None },
                TargetDesc { name: "b", format: wgpu::TextureFormat::Rgba16Float, size: None },
            ],
            stages: vec![
                clear("red", TargetRef::Frame(0), [1.0, 0.0, 0.0, 1.0]),
                clear("green", TargetRef::Frame(1), [0.0, 1.0, 0.0, 1.0]),
                colour_stage("box", DrawableTags::ALL, true),
                encode_stage(),
            ],
            shaders: Vec::new(),
        };
        let view = ahead();
        let run = |caches: &mut ResourceCaches, target: TargetRef| {
            let scene = Scene {
                materials: vec![sampling(target)],
                meshes: vec![cube(MaterialId(0), PartKind::Opaque, 2.0)],
                instances: vec![place(0, scale_translation(1.0, [5.0, 0.0, 0.0]), 0)],
                ..Scene::default()
            };
            let stats = frame_once(&gpu, caches, &scene, &frame, &view, &cull(&scene, &view, None), &out);
            (pixel(&read_back_rgba8(&gpu, &out.ldr), SIZE[0] / 2, SIZE[1] / 2), stats)
        };
        assert_eq!(frame.target_named("b"), Some(TargetRef::Frame(1)));
        let (red, stats) = run(&mut caches, TargetRef::Frame(0));
        println!("sampling a: {red:?}");
        assert_eq!((stats.frame_textures, stats.missing_textures), (1, 0), "{:?}", stats.errors);
        assert!(red[0] > 150 && red[1] < 60, "the box samples target a (red): {red:?}");
        let (green, _) = run(&mut caches, TargetRef::Frame(1));
        println!("sampling b: {green:?}");
        assert!(green[1] > 150 && green[0] < 60, "the box samples target b (green): {green:?}");
        let (own, stats) = run(&mut caches, TargetRef::Hdr);
        assert_eq!((stats.frame_textures, stats.missing_textures), (0, 1), "the stage renders to the HDR target");
        assert!(stats.errors.iter().any(|e| e.contains("renders to")), "{:?}", stats.errors);
        assert!(own.iter().take(3).all(|&c| c > 150), "white instead: {own:?}");
    }

    /// A box drawn in a read-only depth stage samples the depth target a
    /// first stage wrote: tiny reversed depths, so dark where white would
    /// be bright. Without `depth_read_only` the binding is refused (white).
    #[test]
    fn a_read_only_depth_stage_samples_the_depth_it_tests_against() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let mut scene = Scene {
            materials: vec![material([0.0, 0.0, 1.0, 1.0]), sampling(TargetRef::Depth)],
            meshes: vec![cube(MaterialId(0), PartKind::Opaque, 2.0), cube(MaterialId(1), PartKind::Opaque, 2.0)],
            instances: vec![place(0, scale_translation(1.0, [5.0, 2.5, 0.0]), 0), place(1, scale_translation(1.0, [5.0, -2.5, 0.0]), 1)],
            ..Scene::default()
        };
        scene.instances[1].tags = DrawableTags::OBJECT;
        let view = ahead();
        let vis = cull(&scene, &view, None);
        assert_eq!(vis.instances.len(), 2);
        let frame = |read_only| FrameDesc {
            stages: vec![
                colour_stage("depth writer", DrawableTags::INSTANCE, true),
                StageDesc { depth_read_only: read_only, ..colour_stage("depth reader", DrawableTags::OBJECT, false) },
                encode_stage(),
            ],
            ..FrameDesc::default()
        };
        let refused = frame_once(&gpu, &mut caches, &scene, &frame(false), &view, &vis, &out);
        let white = read_back_rgba8(&gpu, &out.ldr);
        assert_eq!(refused.missing_textures, 1);
        assert!(refused.errors.iter().any(|e| e.contains("depth_read_only")), "{:?}", refused.errors);
        let bright: Vec<usize> = white.chunks(4).enumerate().filter(|(_, p)| p[0] > 150).map(|(i, _)| i).collect();
        let stats = frame_once(&gpu, &mut caches, &scene, &frame(true), &view, &vis, &out);
        let depth = read_back_rgba8(&gpu, &out.ldr);
        println!("box pixels {}, read-only stats {:?}", bright.len(), (stats.frame_textures, stats.missing_textures, &stats.errors));
        assert!(bright.len() > 100, "the refused box draws white ({})", bright.len());
        assert_eq!((stats.frame_textures, stats.missing_textures), (1, 0), "{:?}", stats.errors);
        let still_bright = bright.iter().filter(|&&i| depth[i * 4] > 60).count();
        assert_eq!(still_bright, 0, "the box shows the depth target's tiny values, not white");
        assert!(dominant(&depth, 2) > 100, "the first box still draws");
    }

    /// A first stage writes the stencil with its reference (replace); a
    /// second draws a big red box only where the stencil equals 32. With
    /// reference 32 the red shows inside the first box's outline; with the
    /// default 0 it never does.
    #[test]
    fn a_stage_stencil_reference_is_what_its_passes_write_and_test() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        if !out.depth.format.has_stencil_aspect() {
            println!("SKIPPED: the depth target has no stencil ({:?})", out.depth.format);
            return;
        }
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let mut scene = Scene {
            materials: vec![material([0.0, 0.0, 1.0, 1.0]), material([1.0, 0.0, 0.0, 1.0])],
            meshes: vec![cube(MaterialId(0), PartKind::Opaque, 2.0), cube(MaterialId(1), PartKind::Opaque, 8.0)],
            instances: vec![place(0, scale_translation(1.0, [5.0, 0.0, 0.0]), 0), place(1, scale_translation(1.0, [12.0, 0.0, 0.0]), 1)],
            ..Scene::default()
        };
        scene.instances[1].tags = DrawableTags::OBJECT;
        let face = |compare, pass_op| wgpu::StencilFaceState { compare, fail_op: wgpu::StencilOperation::Keep, depth_fail_op: wgpu::StencilOperation::Keep, pass_op };
        let stencil = |compare, pass_op, write_mask| {
            StencilKey::new(&wgpu::StencilState { front: face(compare, pass_op), back: face(compare, pass_op), read_mask: 0xff, write_mask })
        };
        let writer = PassState {
            stencil: stencil(wgpu::CompareFunction::Always, wgpu::StencilOperation::Replace, 0xff),
            ..plain::opaque_state()
        };
        let tested = PassState {
            stencil: stencil(wgpu::CompareFunction::Equal, wgpu::StencilOperation::Keep, 0),
            depth_write: false,
            depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
            ..plain::opaque_state()
        };
        let frame = |reference| FrameDesc {
            stages: vec![
                StageDesc { state_override: Some(writer.clone()), stencil_reference: reference, ..colour_stage("stencil writer", DrawableTags::INSTANCE, true) },
                StageDesc { state_override: Some(tested.clone()), stencil_reference: 32, ..colour_stage("stencil tested", DrawableTags::OBJECT, false) },
                encode_stage(),
            ],
            ..FrameDesc::default()
        };
        let view = ahead();
        let vis = cull(&scene, &view, None);
        frame_once(&gpu, &mut caches, &scene, &frame(0), &view, &vis, &out);
        let zero = read_back_rgba8(&gpu, &out.ldr);
        frame_once(&gpu, &mut caches, &scene, &frame(32), &view, &vis, &out);
        let set = read_back_rgba8(&gpu, &out.ldr);
        let (blue, red_zero, red_set) = (dominant(&zero, 2), dominant(&zero, 0), dominant(&set, 0));
        println!("first box {blue} pixels; red with reference 0: {red_zero}, with 32: {red_set}");
        assert!(blue > 100, "the first box draws ({blue})");
        assert_eq!(red_zero, 0, "reference 0 writes 0: the equal-32 test never passes");
        assert!(red_set * 10 >= blue * 9, "reference 32: red fills the first box ({red_set} of {blue})");
        assert!(red_set <= blue + blue / 20, "and only the first box ({red_set} > {blue})");
    }

    /// A draw's stage, view position and instances.
    type Seen = (&'static str, [f32; 3], Vec<u32>);

    /// A blue material that records what each draw's context saw.
    struct Recording {
        seen: std::sync::Mutex<Vec<Seen>>,
    }

    impl MaterialPasses for Recording {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<crate::app::model_preview::next::scene::PassRef> {
            PlainMaterial::new([1.0; 4]).pass(entry, vertex)
        }

        fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
            PlainMaterial::new([1.0; 4]).textures(entry)
        }

        fn draw_uniforms(&self, entry: EntryName, draw: &crate::app::model_preview::next::scene::DrawContext<'_>) -> Vec<u8> {
            self.seen.lock().expect("not poisoned").push((draw.stage, draw.view.position, draw.instances.to_vec()));
            PlainMaterial::new([0.0, 0.0, 1.0, 1.0]).uniforms(entry)
        }
    }

    /// A light's-eye stage: its own camera (looking back, where the frame's
    /// camera does not), its own instance, a 64² colour and depth target
    /// pair and a 32² viewport. The box behind the frame's camera lands in
    /// the viewport's corner, and the material saw the stage's view. Without
    /// the override the stage draws from the frame's camera: nothing.
    #[test]
    fn a_stage_draws_from_its_own_camera_into_its_own_viewport() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let recording = Arc::new(Recording { seen: std::sync::Mutex::new(Vec::new()) });
        let mut scene = Scene {
            materials: vec![material([0.0, 1.0, 0.0, 1.0]), MaterialEntry { passes: recording.clone() }],
            meshes: vec![cube(MaterialId(0), PartKind::Opaque, 2.0), cube(MaterialId(1), PartKind::Opaque, 2.0)],
            instances: vec![place(0, scale_translation(1.0, [5.0, 0.0, 0.0]), 0), place(1, scale_translation(1.0, [-5.0, 0.0, 0.0]), 1)],
            ..Scene::default()
        };
        scene.instances[1].tags = DrawableTags::OBJECT;
        let view = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 3.0 }, fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view(SIZE);
        let vis = cull(&scene, &view, None);
        assert_eq!(vis.instances.iter().map(|v| v.0).collect::<Vec<_>>(), vec![0], "the frame's camera sees only the box ahead");
        let light = FreeCamera { yaw: std::f32::consts::PI, fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view([32, 32]);
        let only_behind = VisibleSet { instances: vec![(1, 1.0)], objects: Vec::new() };
        let own = Arc::new(StageView { view: light, visible: Some(only_behind), viewport: Some([0, 0, 32, 32]) });
        let frame = |stage_view: Option<Arc<StageView>>| FrameDesc {
            targets: vec![
                TargetDesc { name: "light colour", format: wgpu::TextureFormat::Rgba8Unorm, size: Some([64, 64]) },
                TargetDesc { name: "light depth", format: wgpu::TextureFormat::Depth32Float, size: Some([64, 64]) },
            ],
            stages: vec![StageDesc {
                name: "light",
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![TargetRef::Frame(0)], depth: Some(TargetRef::Frame(1)), inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: Some(0.0), stencil: None }),
                select: Select { tags: DrawableTags::ALL, pass: PassFilter::Opaque },
                entry: plain::MATERIAL,
                view: stage_view,
                ..StageDesc::default()
            }],
            shaders: Vec::new(),
        };
        let light_target = |caches: &ResourceCaches| {
            let (_, _, _, texture) = caches
                .meshes
                .frame
                .targets
                .iter()
                .find(|(format, size, _, _)| *format == wgpu::TextureFormat::Rgba8Unorm && *size == [64, 64])
                .expect("the light's colour target");
            read_back_rgba8(&gpu, texture)
        };
        let blue_at = |picture: &[u8]| -> Vec<(u32, u32)> {
            picture
                .chunks(4)
                .enumerate()
                .filter(|(_, p)| p[2] > 100 && p[1] < 60)
                .map(|(i, _)| ((i % 64) as u32, (i / 64) as u32))
                .collect()
        };
        let stats = frame_once(&gpu, &mut caches, &scene, &frame(Some(own)), &view, &vis, &out);
        assert!(stats.errors.is_empty(), "{:?}", stats.errors);
        let blue = blue_at(&light_target(&caches));
        println!("blue pixels from the light: {}", blue.len());
        assert!(blue.len() > 50, "the box behind shows from the light ({})", blue.len());
        assert!(blue.iter().all(|&(x, y)| x < 32 && y < 32), "only inside the viewport");
        let seen = recording.seen.lock().expect("not poisoned").clone();
        assert!(!seen.is_empty() && seen.iter().all(|(stage, position, instances)| *stage == "light" && *position == [0.0; 3] && *instances == [1]), "the material saw the stage's view and instance: {seen:?}");
        // The control: no override, the frame's camera and visible set.
        let stats = frame_once(&gpu, &mut caches, &scene, &frame(None), &view, &vis, &out);
        assert!(stats.errors.is_empty(), "{:?}", stats.errors);
        assert!(blue_at(&light_target(&caches)).is_empty(), "the frame's camera does not see the box behind");
        // A viewport outside the targets is refused, not recorded.
        let outside = Arc::new(StageView { view: light, visible: None, viewport: Some([48, 48, 32, 32]) });
        let stats = frame_once(&gpu, &mut caches, &scene, &frame(Some(outside)), &view, &vis, &out);
        assert!(stats.errors.iter().any(|e| e.contains("viewport")), "{:?}", stats.errors);
    }

    /// Two boxes share one material that colours by the instance drawn: kept
    /// apart, each draw gets its own block (red, green); merged, both take
    /// the first instance's (red, red).
    #[test]
    fn one_material_serves_many_instances_when_draws_stay_apart() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let view = ahead();
        let run = |caches: &mut ResourceCaches, merges: bool| {
            let scene = Scene {
                materials: vec![MaterialEntry { passes: Arc::new(ByInstance { merges }) }],
                meshes: vec![cube(MaterialId(0), PartKind::Opaque, 2.0)],
                instances: vec![place(0, scale_translation(1.0, [5.0, 2.5, 0.0]), 0), place(0, scale_translation(1.0, [5.0, -2.5, 0.0]), 1)],
                ..Scene::default()
            };
            let stats = frame_once(&gpu, caches, &scene, &plain_frame(PlainColour::Material, false), &view, &cull(&scene, &view, None), &out);
            let picture = read_back_rgba8(&gpu, &out.ldr);
            (dominant(&picture, 0), dominant(&picture, 1), stats.draws)
        };
        let (red, green, draws) = run(&mut caches, false);
        println!("apart: red {red}, green {green}, {draws} draws");
        assert!(red > 100 && green > 100, "each box its own colour");
        assert!(green * 2 > red && red * 2 > green, "the boxes are alike in size");
        let (red, green, merged_draws) = run(&mut caches, true);
        println!("merged: red {red}, green {green}, {merged_draws} draws");
        assert_eq!(green, 0, "merged, both take instance 0's red");
        assert!(merged_draws < draws, "merged draws fewer");
    }

    /// A plain white material with its own blend constant.
    struct OwnConstant([f64; 4]);

    impl MaterialPasses for OwnConstant {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<crate::app::model_preview::next::scene::PassRef> {
            PlainMaterial::new([1.0; 4]).pass(entry, vertex)
        }

        fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
            PlainMaterial::new([1.0; 4]).textures(entry)
        }

        fn uniforms(&self, entry: EntryName) -> Vec<u8> {
            PlainMaterial::new([1.0; 4]).uniforms(entry)
        }

        fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
            let _ = entry;
            Some(self.0)
        }
    }

    /// A white box drawn with colour = source × constant (`Constant`,
    /// `Zero`): green under the stage's constant, black (wgpu's 0) without
    /// one, blue where the material's own constant replaces the stage's.
    /// (The box must be white: a red one times green is black whatever the
    /// constant, which is how this gate once failed with every case black.)
    #[test]
    fn a_stage_blend_constant_is_what_constant_blends_read() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let to_constant = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Constant, dst_factor: wgpu::BlendFactor::Zero, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent::REPLACE,
        };
        let state = PassState { blend: [BlendKey::new(Some(to_constant)); 4], ..plain::opaque_state() };
        let view = ahead();
        let run = |caches: &mut ResourceCaches, material: MaterialEntry, constant: Option<[f64; 4]>| {
            let scene = Scene {
                materials: vec![material],
                meshes: vec![cube(MaterialId(0), PartKind::Opaque, 2.0)],
                instances: vec![place(0, scale_translation(1.0, [5.0, 0.0, 0.0]), 0)],
                ..Scene::default()
            };
            let frame = FrameDesc {
                stages: vec![
                    StageDesc { state_override: Some(state.clone()), blend_constant: constant, ..colour_stage("constant", DrawableTags::ALL, true) },
                    encode_stage(),
                ],
                ..FrameDesc::default()
            };
            frame_once(&gpu, caches, &scene, &frame, &view, &cull(&scene, &view, None), &out);
            pixel(&read_back_rgba8(&gpu, &out.ldr), SIZE[0] / 2, SIZE[1] / 2)
        };
        let green = [0.0, 1.0, 0.0, 1.0];
        let set = run(&mut caches, material([1.0; 4]), Some(green));
        let unset = run(&mut caches, material([1.0; 4]), None);
        let own = run(&mut caches, MaterialEntry { passes: Arc::new(OwnConstant([0.0, 0.0, 1.0, 1.0])) }, Some(green));
        println!("stage constant {set:?}, none {unset:?}, the material's own {own:?}");
        // The plain pass shades the face toward the eye by 0.72 (sRGB 222).
        assert!(set[1] > 150 && set[0] < 30 && set[2] < 30, "the stage's constant (green): {set:?}");
        assert!(unset.iter().take(3).all(|&c| c < 30), "no constant: wgpu's 0 (black): {unset:?}");
        assert!(own[2] > 150 && own[0] < 30 && own[1] < 30, "the material's constant (blue): {own:?}");
    }

    /// A WGSL pass that colours by `colour[0]` of a storage buffer in the
    /// storage group, its interface naming that one buffer.
    struct StorageColour {
        vertex: crate::app::model_preview::next::cache::shaders::ShaderStage,
        fragment: crate::app::model_preview::next::cache::shaders::ShaderStage,
        storage: Option<crate::app::model_preview::next::scene::StorageData>,
    }

    const STORAGE_COLOUR_WGSL: &str = r"
struct Draw { view_proj: mat4x4<f32>, eye: vec4<f32>, params: vec4<f32> };
@group(0) @binding(0) var<uniform> draw: Draw;
@group(2) @binding(0) var<storage, read> colour: array<vec4<f32>>;
struct Record { row0: vec4<f32>, row1: vec4<f32>, row2: vec4<f32>, fade: vec4<f32>, ids: vec4<u32> };
@group(3) @binding(0) var<storage, read> records: array<Record>;
@vertex fn vs(@location(0) p: vec3<f32>, @builtin(instance_index) i: u32) -> @builtin(position) vec4<f32> {
    let r = records[i];
    let q = vec4<f32>(p, 1.0);
    var c = draw.view_proj * vec4<f32>(dot(r.row0, q), dot(r.row1, q), dot(r.row2, q), 1.0);
    if (draw.params.x > 0.5) { c.z = (c.z + c.w) * 0.5; }
    c.y = -c.y;
    return c;
}
@fragment fn fs() -> @location(0) vec4<f32> { return colour[0]; }
";

    impl StorageColour {
        fn new(rgba: Option<[f32; 4]>) -> Self {
            use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
            let source: Arc<str> = Arc::from(STORAGE_COLOUR_WGSL);
            let stage = |entry: &str| ShaderStage { label: "storage colour", source: StageSource::Wgsl(source.clone()), entry: entry.to_owned() };
            let storage = rgba.map(|c| {
                let bytes: Vec<u8> = c.iter().flat_map(|v| v.to_le_bytes()).collect();
                crate::app::model_preview::next::scene::StorageData::new(Arc::from(bytes))
            });
            Self { vertex: stage("vs"), fragment: stage("fs"), storage }
        }
    }

    impl MaterialPasses for StorageColour {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<crate::app::model_preview::next::scene::PassRef> {
            let _ = vertex;
            let interface = crate::core::shader_interface::WgpuInterface {
                buffers: vec![crate::core::shader_interface::StorageBinding { name: "colour".into(), binding: 0 }],
                ..Default::default()
            };
            (entry == plain::MATERIAL).then(|| crate::app::model_preview::next::scene::PassRef {
                vertex: self.vertex.id(),
                fragment: Some(self.fragment.id()),
                layout: crate::app::model_preview::next::scene::VertexLayout::plain().id(),
                interface: Some(Arc::new(interface)),
                state: plain::opaque_state(),
            })
        }

        fn stage(&self, id: crate::app::model_preview::next::gpu::ShaderId) -> Option<crate::app::model_preview::next::cache::shaders::ShaderStage> {
            [&self.vertex, &self.fragment].into_iter().find(|s| s.id() == id).cloned()
        }

        fn draw_storage(&self, entry: EntryName, draw: &crate::app::model_preview::next::scene::DrawContext<'_>) -> Vec<crate::app::model_preview::next::scene::StorageData> {
            let _ = (entry, draw);
            self.storage.iter().cloned().collect()
        }
    }

    /// A material's storage buffer reaches its pass (group 2): the box is
    /// the buffer's green, then its blue from a second material. Control: a
    /// material that gives no buffer to a pass naming one is not drawn (the
    /// background stays) and the frame says why.
    #[test]
    fn a_materials_storage_buffer_is_what_its_pass_reads() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let view = ahead();
        let run = |caches: &mut ResourceCaches, rgba: Option<[f32; 4]>| {
            let scene = Scene {
                materials: vec![MaterialEntry { passes: Arc::new(StorageColour::new(rgba)) }],
                meshes: vec![cube(MaterialId(0), PartKind::Opaque, 2.0)],
                instances: vec![place(0, scale_translation(1.0, [5.0, 0.0, 0.0]), 0)],
                ..Scene::default()
            };
            let frame = FrameDesc { stages: vec![colour_stage("storage", DrawableTags::ALL, true), encode_stage()], ..FrameDesc::default() };
            let stats = frame_once(&gpu, caches, &scene, &frame, &view, &cull(&scene, &view, None), &out);
            (pixel(&read_back_rgba8(&gpu, &out.ldr), SIZE[0] / 2, SIZE[1] / 2), stats)
        };
        let (green, stats) = run(&mut caches, Some([0.0, 1.0, 0.0, 1.0]));
        let (blue, _) = run(&mut caches, Some([0.0, 0.0, 1.0, 1.0]));
        let (none, refused) = run(&mut caches, None);
        println!("storage: green {green:?} ({} draws), blue {blue:?}, none {none:?} errors {:?}", stats.draws, refused.errors);
        assert!(stats.errors.is_empty(), "{:?}", stats.errors);
        assert!(green[1] > 200 && green[0] < 30 && green[2] < 30, "the buffer's green: {green:?}");
        assert!(blue[2] > 200 && blue[0] < 30 && blue[1] < 30, "the second material's blue: {blue:?}");
        assert!(none[1] < 100 && none[2] < 100, "control: not drawn without its buffer: {none:?}");
        assert!(refused.errors.iter().any(|e| e.contains("storage buffers")), "{:?}", refused.errors);
    }

    /// A WGSL pass that places each vertex by the patch's `bc` (location 0)
    /// over its triangle's corners (1-3, `get_vertex`'s blend) and colours it
    /// by location 4: what the water vertex reads, small. The same source
    /// serves a mesh carrying everything per vertex and a patch mesh with a
    /// per-instance stream; `layout` is the one its meshes have.
    struct PatchColour {
        vertex: crate::app::model_preview::next::cache::shaders::ShaderStage,
        fragment: crate::app::model_preview::next::cache::shaders::ShaderStage,
        layout: VertexLayoutId,
    }

    const PATCH_COLOUR_WGSL: &str = r"
struct Draw { view_proj: mat4x4<f32>, eye: vec4<f32>, params: vec4<f32> };
@group(0) @binding(0) var<uniform> draw: Draw;
struct Out { @builtin(position) clip: vec4<f32>, @location(0) colour: vec4<f32> };
@vertex fn vs(@location(0) bc: vec3<f32>, @location(1) a: vec3<f32>, @location(2) b: vec3<f32>, @location(3) c: vec3<f32>, @location(4) colour: vec4<f32>) -> Out {
    let p = a * bc.z + b * bc.y + c * bc.x;
    var clip = draw.view_proj * vec4<f32>(p, 1.0);
    if (draw.params.x > 0.5) { clip.z = (clip.z + clip.w) * 0.5; }
    clip.y = -clip.y;
    var o: Out;
    o.clip = clip;
    o.colour = colour;
    return o;
}
@fragment fn fs(i: Out) -> @location(0) vec4<f32> { return i.colour; }
";

    impl PatchColour {
        fn new(layout: VertexLayoutId) -> Self {
            use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
            let source: Arc<str> = Arc::from(PATCH_COLOUR_WGSL);
            let stage = |entry: &str| ShaderStage { label: "patch colour", source: StageSource::Wgsl(source.clone()), entry: entry.to_owned() };
            Self { vertex: stage("vs"), fragment: stage("fs"), layout }
        }
    }

    impl MaterialPasses for PatchColour {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<crate::app::model_preview::next::scene::PassRef> {
            let _ = vertex;
            (entry == plain::MATERIAL).then(|| crate::app::model_preview::next::scene::PassRef {
                vertex: self.vertex.id(),
                fragment: Some(self.fragment.id()),
                layout: self.layout,
                interface: None,
                state: plain::opaque_state(),
            })
        }

        fn stage(&self, id: crate::app::model_preview::next::gpu::ShaderId) -> Option<crate::app::model_preview::next::cache::shaders::ShaderStage> {
            [&self.vertex, &self.fragment].into_iter().find(|s| s.id() == id).cloned()
        }
    }

    /// Two triangles in front of the camera, red and green: each one's three
    /// corners and colour (13 floats).
    fn patch_triangles() -> Vec<[f32; 13]> {
        let triangle = |corners: [[f32; 3]; 3], colour: [f32; 4]| {
            let mut t = [0.0f32; 13];
            for (k, c) in corners.iter().enumerate() {
                t[3 * k..3 * k + 3].copy_from_slice(c);
            }
            t[9..].copy_from_slice(&colour);
            t
        };
        vec![
            triangle([[5.0, -2.0, -1.0], [5.0, -0.2, -1.0], [5.0, -1.1, 1.0]], [1.0, 0.0, 0.0, 1.0]),
            triangle([[5.0, 0.2, -1.0], [5.0, 2.0, -1.0], [5.0, 1.1, 1.0]], [0.0, 1.0, 0.0, 1.0]),
        ]
    }

    /// The corners and colour at locations 1-4, from byte `at`.
    fn triangle_attributes(at: u32) -> Vec<crate::app::model_preview::next::scene::mesh::VertexAttribute> {
        use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat};
        let mut attributes: Vec<VertexAttribute> = (0..3).map(|k| VertexAttribute { location: 1 + k, format: VertexFormat::Float32x3, offset: at + 12 * k }).collect();
        attributes.push(VertexAttribute { location: 4, format: VertexFormat::Float32x4, offset: at + 36 });
        attributes
    }

    fn floats(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// One scene of one mesh drawn with a [`PatchColour`] of its layout id.
    fn patch_scene(desc: MeshDesc) -> Scene {
        let layout = desc.layout_id();
        Scene {
            materials: vec![MaterialEntry { passes: Arc::new(PatchColour::new(layout)) }],
            meshes: vec![MeshEntry { desc }],
            instances: vec![place(0, scale_translation(1.0, [0.0; 3]), 0)],
            ..Scene::default()
        }
    }

    /// The engine's water patch per triangle, expanded on the CPU: each patch
    /// vertex carries its triangle's corners and colour, then its `bc`.
    fn expanded_patches(triangles: &[[f32; 13]]) -> MeshDesc {
        use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat};
        let (patch, patch_indices) = crate::app::model_preview::next::games::halo3::water::water_patch();
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for (t, triangle) in triangles.iter().enumerate() {
            let first = (t * patch.len()) as u32;
            for bc in &patch {
                vertices.extend(floats(triangle));
                vertices.extend(floats(bc));
            }
            indices.extend(patch_indices.iter().map(|&i| first + u32::from(i)));
        }
        let mut attributes = triangle_attributes(0);
        attributes.push(VertexAttribute { location: 0, format: VertexFormat::Float32x3, offset: 52 });
        let index_count = indices.len() as u32;
        MeshDesc {
            layout: VertexLayout { stride: 64, attributes },
            vertices: Arc::from(vertices),
            indices: Arc::from(indices),
            parts: vec![MeshPart { index_start: 0, index_count, material: MaterialId(0), kind: PartKind::Opaque, sort: None }],
            streams: Vec::new(),
            bounds: Aabb { min: [4.9, -2.1, -1.1], max: [5.1, 2.1, 1.1] },
        }
    }

    /// One shared patch (`bc` per vertex) and the triangles as a
    /// per-instance stream.
    fn instanced_patches(triangles: &[[f32; 13]]) -> MeshDesc {
        use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat};
        use crate::app::model_preview::next::scene::StreamDesc;
        let (patch, patch_indices) = crate::app::model_preview::next::games::halo3::water::water_patch();
        let vertices: Vec<u8> = patch.iter().flat_map(|bc| floats(&bc[..])).collect();
        let indices: Vec<u32> = patch_indices.iter().map(|&i| u32::from(i)).collect();
        let stream: Vec<u8> = triangles.iter().flat_map(|t| floats(&t[..])).collect();
        let index_count = indices.len() as u32;
        MeshDesc {
            layout: VertexLayout { stride: 12, attributes: vec![VertexAttribute { location: 0, format: VertexFormat::Float32x3, offset: 0 }] },
            vertices: Arc::from(vertices),
            indices: Arc::from(indices),
            parts: vec![MeshPart { index_start: 0, index_count, material: MaterialId(0), kind: PartKind::Opaque, sort: None }],
            streams: vec![StreamDesc::per_instance(VertexLayout { stride: 52, attributes: triangle_attributes(0) }, Arc::from(stream))],
            bounds: Aabb { min: [4.9, -2.1, -1.1], max: [5.1, 2.1, 1.1] },
        }
    }

    /// The per-instance stream draws what the CPU expansion draws: two
    /// triangles of water patches, as 272 vertices carrying everything, and
    /// as one 136-vertex patch with a two-element per-instance stream, give
    /// the same picture to the bit, and both triangles show. Must-fail
    /// controls: the stream holding only the first triangle (an executor
    /// that drew one GPU instance per record, the scene's one, would draw
    /// that) differs, and so does the expansion with the second triangle
    /// recoloured.
    #[test]
    fn instanced_patches_draw_what_expanded_patches_draw() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let view = ahead();
        let frame = FrameDesc { stages: vec![colour_stage("patches", DrawableTags::ALL, true), encode_stage()], ..FrameDesc::default() };
        let mut run = |desc: MeshDesc| {
            let scene = patch_scene(desc);
            let stats = frame_once(&gpu, &mut caches, &scene, &frame, &view, &cull(&scene, &view, None), &out);
            (read_back_rgba8(&gpu, &out.ldr), stats)
        };
        let triangles = patch_triangles();
        let (expanded, expanded_stats) = run(expanded_patches(&triangles));
        let (instanced, instanced_stats) = run(instanced_patches(&triangles));
        let (one, _) = run(instanced_patches(&triangles[..1]));
        let mut recoloured = triangles;
        recoloured[1][9..].copy_from_slice(&[0.0, 0.0, 1.0, 1.0]);
        let (other, _) = run(expanded_patches(&recoloured));
        let (red, green) = (dominant(&expanded, 0), dominant(&expanded, 1));
        println!(
            "patches: expanded {red} red, {green} green px ({} triangles); instanced {} triangles, {} px differ; one-instance control {} px, recoloured control {} px; errors {:?}",
            expanded_stats.triangles,
            instanced_stats.triangles,
            differing(&expanded, &instanced, 0),
            differing(&expanded, &one, 0),
            differing(&expanded, &other, 0),
            instanced_stats.errors
        );
        assert!(instanced_stats.errors.is_empty(), "{:?}", instanced_stats.errors);
        assert!(red > 200 && green > 200, "both triangles show: {red} red, {green} green");
        assert_eq!(instanced_stats.triangles, expanded_stats.triangles, "675 indices a patch, two patches either way");
        assert_eq!(instanced_stats.triangles, 2 * 225);
        assert_eq!(differing(&expanded, &instanced, 0), 0, "the instanced patches draw the expanded picture");
        assert!(differing(&expanded, &one, 0) > 200, "control: one GPU instance leaves the green triangle out");
        assert!(differing(&expanded, &other, 0) > 200, "control: the comparison sees a recoloured triangle");
    }

    /// H3-ORBS: a full-screen stage whose constant is written into its
    /// source (as Halo 3's bloom threshold holds the metered exposure) asks
    /// for a new pipeline when the constant moves, and in that frame the
    /// pipeline is still pending. The frame is the scene cleared to a
    /// colour, a stage scaling it by the constant into a frame target, and a
    /// copy of that target to the LDR. Drawn red at ×1 until built, then
    /// once green at ×0.5 (the live view's next frame): the scaling stage
    /// draws this frame's green with the pipeline it last drew with (×1),
    /// where it once left the red of the frame before in its target, stuck
    /// under every later view. The control draws the green frame until its
    /// own pipeline is built: half green, so the constant is the source's.
    #[test]
    fn a_full_screen_stage_waiting_on_its_pipeline_draws_this_frame_with_its_last() {
        use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
        use crate::app::model_preview::next::stages::desc::TargetDesc;
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let scene = Scene::default();
        let view = ahead();
        let vis = cull(&scene, &view, None);
        let shader = |label: &'static str, scale: f32| ShaderStage {
            label,
            source: StageSource::Wgsl(Arc::from(format!(
                "@group(0) @binding(0) var input0: texture_2d<f32>;\n\
                 @fragment fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{\n\
                     let c = textureLoad(input0, vec2<i32>(frag.xy), 0);\n\
                     return vec4<f32>(c.rgb * {scale:?}, 1.0);\n\
                 }}\n"
            ))),
            entry: "fs_main".to_owned(),
        };
        let frame = |colour: [f64; 4], scale: f32| {
            let (scaled, copy) = (shader("scaled", scale), shader("copy", 1.0));
            FrameDesc {
                targets: vec![TargetDesc { name: "scaled", format: wgpu::TextureFormat::Rgba16Float, size: None }],
                stages: vec![
                    StageDesc {
                        name: "clear",
                        targets: TargetSet { color: vec![TargetRef::Hdr], depth: None, inputs: Vec::new() },
                        clear: Some(ClearValues { color: Some(colour), depth: None, stencil: None }),
                        ..StageDesc::default()
                    },
                    StageDesc {
                        name: "scale",
                        kind: StageKind::FullScreen(scaled.id()),
                        targets: TargetSet { color: vec![TargetRef::Frame(0)], depth: None, inputs: vec![TargetRef::Hdr] },
                        ..StageDesc::default()
                    },
                    StageDesc {
                        name: "copy",
                        kind: StageKind::FullScreen(copy.id()),
                        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: vec![TargetRef::Frame(0)] },
                        ..StageDesc::default()
                    },
                ],
                shaders: vec![scaled, copy],
            }
        };
        let centre = || pixel(&read_back_rgba8(&gpu, &out.ldr), SIZE[0] / 2, SIZE[1] / 2);
        frame_once(&gpu, &mut caches, &scene, &frame([1.0, 0.0, 0.0, 1.0], 1.0), &view, &vis, &out);
        let red = centre();
        let green = frame([0.0, 1.0, 0.0, 1.0], 0.5);
        let next = with_error_scope(&gpu, || {
            let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let stats = run_frame(&gpu, &green, &scene, &vis, &mut caches, &view, &mut enc, &out);
            gpu.queue.submit([enc.finish()]);
            stats
        })
        .unwrap_or_else(|error| panic!("wgpu refused the frame: {error}"));
        gpu.wait_idle();
        let waiting = centre();
        frame_once(&gpu, &mut caches, &scene, &green, &view, &vis, &out);
        let built = centre();
        println!("first frame {red:?}; next frame, its pipeline waiting ({} waiting): {waiting:?}; built: {built:?}", next.draws_waiting);
        assert_eq!(red, [255, 0, 0, 255], "the first frame draws red at ×1");
        assert!(next.draws_waiting > 0, "the next frame's scaling pipeline was still being built");
        assert_eq!(waiting, [0, 255, 0, 255], "the waiting frame shows this frame's green (at the last pipeline's ×1), not the red before");
        assert!(built[0] == 0 && (120..=136).contains(&built[1]), "control: built, the stage scales by its own ×0.5: {built:?}");
    }

    /// A box filling the view, drawn by a stage with a scissor: red exactly
    /// inside the rectangle and the clear colour outside (the clear is not
    /// scissored). The control, no scissor, is red outside too. A rectangle
    /// running past the targets is clamped to them, not refused.
    #[test]
    fn a_scissored_stage_writes_only_inside_its_rectangle() {
        let Some(gpu) = gpu() else { return };
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let scene = Scene {
            materials: vec![material([1.0, 0.0, 0.0, 1.0])],
            meshes: vec![cube(MaterialId(0), PartKind::Opaque, 20.0)],
            instances: vec![place(0, scale_translation(1.0, [12.0, 0.0, 0.0]), 0)],
            ..Scene::default()
        };
        let view = ahead();
        let vis = cull(&scene, &view, None);
        let frame = |scissor| FrameDesc {
            stages: vec![StageDesc { scissor, ..colour_stage("scissored box", DrawableTags::ALL, true) }, encode_stage()],
            ..FrameDesc::default()
        };
        // Red pixels inside and outside `[x, y, w, h]`.
        let red = |picture: &[u8], [x, y, w, h]: [u32; 4]| {
            let (mut inside, mut outside) = (0usize, 0usize);
            for py in 0..SIZE[1] {
                for px in 0..SIZE[0] {
                    let p = pixel(picture, px, py);
                    if p[0] > 150 && p[1] < 100 && p[2] < 100 {
                        if (x..x + w).contains(&px) && (y..y + h).contains(&py) {
                            inside += 1;
                        } else {
                            outside += 1;
                        }
                    }
                }
            }
            (inside, outside)
        };
        let rect = [64, 32, 96, 48];
        let cut_stats = frame_once(&gpu, &mut caches, &scene, &frame(Some(rect)), &view, &vis, &out);
        let cut = read_back_rgba8(&gpu, &out.ldr);
        frame_once(&gpu, &mut caches, &scene, &frame(None), &view, &vis, &out);
        let whole = read_back_rgba8(&gpu, &out.ldr);
        let clamped_stats = frame_once(&gpu, &mut caches, &scene, &frame(Some([200, 100, 1000, 1000])), &view, &vis, &out);
        let clamped = read_back_rgba8(&gpu, &out.ldr);
        let ((cut_in, cut_out), (whole_in, whole_out)) = (red(&cut, rect), red(&whole, rect));
        let (clamped_in, clamped_out) = red(&clamped, [200, 100, SIZE[0] - 200, SIZE[1] - 100]);
        println!(
            "scissored: {cut_in} red inside, {cut_out} outside; control (no scissor): {whole_in} inside, {whole_out} outside; clamped: {clamped_in} inside, {clamped_out} outside; errors {:?} {:?}",
            cut_stats.errors, clamped_stats.errors
        );
        assert!(cut_stats.errors.is_empty() && clamped_stats.errors.is_empty(), "{:?} {:?}", cut_stats.errors, clamped_stats.errors);
        assert_eq!(cut_in, 96 * 48, "red fills the rectangle");
        assert_eq!(cut_out, 0, "and nothing outside it");
        assert_eq!(whole_in, 96 * 48, "control: the box covers the rectangle");
        assert!(whole_out > 20_000, "control: without the scissor the box fills the view ({whole_out})");
        assert_eq!((clamped_in, clamped_out), (56 * 44, 0), "a rectangle past the targets is cut to them");
    }

    /// A box writes depth and stencil 32 into a `Depth32FloatStencil8` frame
    /// target; copy stages carry it into a `Depth32Float` target and into
    /// another `Depth32FloatStencil8` one, which read back bit for bit equal
    /// to it (the depth, and the stencil where both have one). The control
    /// replaces the copies with clears: the uncopied targets differ. A copy
    /// into a depth target of another size is still refused.
    #[test]
    fn a_depth_copy_round_trips_the_written_depth_and_stencil() {
        use crate::app::model_preview::next::gpu::readback::read_back;
        let Some(gpu) = gpu() else { return };
        if !gpu.has(wgpu::Features::DEPTH32FLOAT_STENCIL8) {
            println!("SKIPPED: the adapter has no Depth32FloatStencil8");
            return;
        }
        let out = targets(&gpu);
        let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
        let scene = Scene {
            materials: vec![material([0.0, 0.0, 1.0, 1.0])],
            meshes: vec![cube(MaterialId(0), PartKind::Opaque, 2.0)],
            instances: vec![place(0, scale_translation(1.0, [5.0, 0.0, 0.0]), 0)],
            ..Scene::default()
        };
        let view = ahead();
        let vis = cull(&scene, &view, None);
        let (source, depth_copy, stencil_copy, small) = (TargetRef::Frame(0), TargetRef::Frame(1), TargetRef::Frame(2), TargetRef::Frame(3));
        let targets = vec![
            TargetDesc { name: "source depth", format: DEPTH_FORMAT, size: None },
            TargetDesc { name: "depth copy", format: wgpu::TextureFormat::Depth32Float, size: None },
            TargetDesc { name: "depth and stencil copy", format: DEPTH_FORMAT, size: None },
            TargetDesc { name: "small depth", format: wgpu::TextureFormat::Depth32Float, size: Some([64, 64]) },
        ];
        let face = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Always,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op: wgpu::StencilOperation::Replace,
        };
        let writer = StageDesc {
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(source), inputs: Vec::new() },
            state_override: Some(PassState {
                stencil: StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 0xff }),
                ..plain::opaque_state()
            }),
            stencil_reference: 32,
            ..colour_stage("depth and stencil writer", DrawableTags::ALL, true)
        };
        let copy = |name: &'static str, to: TargetRef| StageDesc { name, kind: StageKind::Copy { from: source.index(), to: to.index() }, ..StageDesc::default() };
        let clear = |name: &'static str, to: TargetRef| StageDesc {
            name,
            targets: TargetSet { color: Vec::new(), depth: Some(to), inputs: Vec::new() },
            clear: Some(ClearValues { color: None, depth: Some(0.0), stencil: Some(0) }),
            ..StageDesc::default()
        };
        let frame = |stages: Vec<StageDesc>| FrameDesc { targets: targets.clone(), stages, shaders: Vec::new() };
        let ordinals = frame(Vec::new()).target_ordinals(SIZE);
        let read = |caches: &mut ResourceCaches, index: usize, aspect| {
            let t = &targets[index];
            let texture = caches.meshes.frame.target_nth(&gpu, t.format, t.size_at(SIZE), ordinals[index]);
            read_back(&gpu, &texture.texture, aspect, 0, 0)
        };
        let differ = |a: &[u8], b: &[u8]| {
            assert_eq!(a.len(), b.len());
            a.iter().zip(b).filter(|(x, y)| x != y).count()
        };
        let (depth, stencil) = (wgpu::TextureAspect::DepthOnly, wgpu::TextureAspect::StencilOnly);

        let control = frame_once(&gpu, &mut caches, &scene, &frame(vec![writer.clone(), clear("uncopied", depth_copy), clear("uncopied with stencil", stencil_copy)]), &view, &vis, &out);
        let uncopied = [read(&mut caches, 1, depth), read(&mut caches, 2, depth), read(&mut caches, 2, stencil)];
        let stats = frame_once(&gpu, &mut caches, &scene, &frame(vec![writer.clone(), copy("copy", depth_copy), copy("copy with stencil", stencil_copy)]), &view, &vis, &out);
        let (source_depth, source_stencil) = (read(&mut caches, 0, depth), read(&mut caches, 0, stencil));
        let copied = [read(&mut caches, 1, depth), read(&mut caches, 2, depth), read(&mut caches, 2, stencil)];
        let refused = frame_once(&gpu, &mut caches, &scene, &frame(vec![writer, copy("too small", small)]), &view, &vis, &out);

        let box_depth = source_depth.chunks(4).filter(|d| d.iter().any(|&b| b != 0)).count();
        let box_stencil = source_stencil.iter().filter(|&&s| s == 32).count();
        let diffs = |set: &[Vec<u8>; 3]| [differ(&set[0], &source_depth), differ(&set[1], &source_depth), differ(&set[2], &source_stencil)];
        println!(
            "source: {box_depth} depth texels written, {box_stencil} stencil 32; bytes differing (depth, depth+stencil depth, stencil): copied {:?}, uncopied {:?}; stages {} (errors {:?}), control errors {:?}, refused {:?}",
            diffs(&copied),
            diffs(&uncopied),
            stats.stages,
            stats.errors,
            control.errors,
            refused.errors
        );
        assert!(stats.errors.is_empty() && control.errors.is_empty(), "{:?} {:?}", stats.errors, control.errors);
        assert_eq!(stats.stages, 3, "the writer and both copies ran");
        assert!(box_depth > 100 && box_depth < (SIZE[0] * SIZE[1]) as usize, "the box writes depth over part of the target ({box_depth})");
        assert_eq!(box_stencil, box_depth, "and stencil 32 where it writes depth");
        assert_eq!(diffs(&copied), [0, 0, 0], "Depth32FloatStencil8 into Depth32Float and into itself: depth and stencil bit for bit");
        let [depth_left, both_left, stencil_left] = diffs(&uncopied);
        assert!(depth_left > 100 && both_left > 100, "control: the uncopied targets keep their cleared depth ({depth_left}, {both_left})");
        assert_eq!(stencil_left, box_stencil, "control: and their cleared stencil");
        assert!(refused.errors.iter().any(|e| e.contains("too small") && e.contains("differ")), "a copy between sizes is refused: {:?}", refused.errors);
    }
}
