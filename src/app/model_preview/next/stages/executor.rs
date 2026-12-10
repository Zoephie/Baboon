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

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use super::desc::{DrawOrder, FrameDesc, StageDesc, StageKind, TargetFormats, TargetRef};
use super::plain;
use super::sort::{SortKey, back_to_front};
use crate::app::model_preview::next::cache::ResourceCaches;
use crate::app::model_preview::next::cache::meshes::GpuMesh;
use crate::app::model_preview::next::cache::shaders::StandardLayout;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::gpu::pipeline::PolygonKey;
use crate::app::model_preview::next::gpu::{
    Gpu, GpuTexture, PassState, PipelineDesc, PipelineKey, PipelineState, SamplerState, SceneTargets, TargetSetId,
    VertexLayoutId,
};
use crate::app::model_preview::next::scene::bounds::transform_point;
use crate::app::model_preview::next::scene::cull::instance_sphere;
use crate::app::model_preview::next::scene::{DrawableTags, MaterialId, MeshId, PassRef, Scene, VertexKind, VisibleSet};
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
    /// Pipeline requests not yet built, after this frame.
    pub pipelines_pending: u32,
    /// Draws skipped because their pipeline failed.
    pub pipelines_failed: u32,
    /// Parts whose material has no pass for the stage's entry.
    pub parts_without_pass: u32,
    /// Parts whose mesh layout is not the one their pass reads.
    pub layout_mismatches: u32,
    /// Textures that could not be made, drawn white instead.
    pub missing_textures: u32,
    pub texture_uploads: u64,
    pub texture_evictions: u64,
    pub mesh_uploads: u64,
    pub mesh_evictions: u64,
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
    pub fn record_instance(&self, index: u32) -> u32 {
        let at = index as usize * RECORD_BYTES + 64 + 8;
        u32::from_le_bytes(self.records[at..at + 4].try_into().expect("four bytes"))
    }
}

struct Item {
    key: PipelineKey,
    pass: PassRef,
    instance: u32,
    fade: f32,
    mesh: MeshId,
    part: u32,
    material: MaterialId,
}

fn push_record(records: &mut Vec<u8>, scene: &Scene, item: &Item) {
    let instance = &scene.instances[item.instance as usize];
    let t = &instance.transform;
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

fn gather(stage: &StageDesc, scene: &Scene, vis: &VisibleSet, target: TargetSetId, layouts: &[VertexLayoutId], plan: &mut FramePlan) -> Vec<Item> {
    let mut items = Vec::new();
    for &(index, fade) in &vis.instances {
        let Some(instance) = scene.instances.get(index as usize) else { continue };
        if !instance.tags.intersects(stage.select.tags) {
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
            if pass.layout != layouts[instance.mesh.0 as usize] {
                plan.layout_mismatches += 1;
                continue;
            }
            let key = pipeline_key(&pass, target, stage.state_override.as_ref());
            items.push(Item { key, pass, instance: index, fade, mesh: instance.mesh, part: p as u32, material: part.material });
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
    match mesh.desc.parts[item.part as usize].sort {
        Some(sort) => transform_point(&instance.transform, sort.position),
        None if instance.tags.intersects(DrawableTags::STRUCTURE) => transform_point(&instance.transform, mesh.desc.bounds.center()),
        None => [instance.transform[9], instance.transform[10], instance.transform[11]],
    }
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
            let keys: Vec<SortKey> = items
                .iter()
                .map(|item| {
                    let material = &scene.materials[item.material.0 as usize].passes;
                    SortKey::new(view, material.sort_layer(), sort_centroid(scene, item), material.sort_offset())
                })
                .collect();
            order = back_to_front(&keys);
        }
    }
    take_in_order(items, &order)
}

fn take_in_order(items: Vec<Item>, order: &[usize]) -> Vec<Item> {
    let mut slots: Vec<Option<Item>> = items.into_iter().map(Some).collect();
    order.iter().filter_map(|&i| slots[i].take()).collect()
}

/// Plan `frame`'s draws of `vis` from `view` into targets of `formats`.
pub fn plan_frame(frame: &FrameDesc, scene: &Scene, vis: &VisibleSet, view: &View, formats: &TargetFormats) -> FramePlan {
    let mut plan = FramePlan::default();
    let layouts: Vec<VertexLayoutId> = scene.meshes.iter().map(|mesh| mesh.desc.layout.id()).collect();
    for stage in &frame.stages {
        let mut planned = PlannedStage::default();
        if matches!(stage.kind, StageKind::Draw) {
            let items = gather(stage, scene, vis, stage.targets.id(formats), &layouts, &mut plan);
            for item in order(stage, items, scene, view) {
                let first = plan.record_count();
                push_record(&mut plan.records, scene, &item);
                let merged = planned.batches.last_mut().is_some_and(|last| {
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
    instances: Range<u32>,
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
    header: &'a [u8],
    out: &'a SceneTargets,
    extra: &'a [Arc<GpuTexture>],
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
}

/// The pipeline for `key`, requesting it with `build` if it is unknown.
fn pipeline(
    caches: &ResourceCaches,
    key: &PipelineKey,
    stats: &mut FrameStats,
    build: impl FnOnce() -> PipelineDesc + Send + 'static,
) -> Option<Arc<wgpu::RenderPipeline>> {
    let state = caches.pipelines.peek(key).unwrap_or_else(|| caches.pipelines.get_or_request(key, build));
    match state {
        PipelineState::Ready(pipeline) => Some(pipeline),
        PipelineState::Pending => {
            stats.draws_waiting += 1;
            None
        }
        PipelineState::Failed(why) => {
            stats.pipelines_failed += 1;
            stats.error(why);
            None
        }
    }
}

fn prepare_batch(cx: &Context<'_>, stage: &StageDesc, batch: &PlannedBatch, caches: &mut ResourceCaches, stats: &mut FrameStats) -> Option<Prepared> {
    let gpu = cx.gpu;
    if batch.key.state.polygon == PolygonKey::LINE && !gpu.has(wgpu::Features::POLYGON_MODE_LINE) {
        return None;
    }
    let mesh_entry = &cx.scene.meshes[batch.mesh.0 as usize];
    let part = &mesh_entry.desc.parts[batch.part as usize];
    let material = &cx.scene.materials[batch.material.0 as usize].passes;
    let textures = material.textures(stage.entry);
    let kinds: Vec<InterfaceTextureKind> = match &batch.pass.interface {
        Some(interface) => interface.textures.iter().map(|t| t.kind).collect(),
        None => vec![InterfaceTextureKind::D2; textures.len()],
    };
    let layout = caches.shaders.standard_layout(gpu, &kinds);
    let pipeline = if caches.pipelines.peek(&batch.key).is_some() {
        pipeline(caches, &batch.key, stats, PipelineDesc::default)?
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
        let buffers = vec![mesh_entry.desc.layout.buffer_desc()];
        let groups = layout.groups.clone();
        let label = format!("{}: {}", stage.name, vertex.label);
        pipeline(caches, &batch.key, stats, move || PipelineDesc {
            label,
            vertex: vertex.desc(),
            fragment: fragment.map(|f| f.desc()),
            buffers,
            bind_group_layouts: groups.iter().map(|g| Some(g.clone())).collect(),
            color_formats,
            depth_format,
            state: PassState::default(),
            sample_count: 1,
        })?
    };
    let mesh = caches.meshes.get_or_upload(gpu, &mesh_entry.desc);
    // Textures, white where one cannot be made or the pass declares more.
    let mut bound: Vec<(Arc<GpuTexture>, Arc<wgpu::Sampler>)> = Vec::with_capacity(kinds.len());
    for i in 0..kinds.len() {
        let (texture, sampler) = match textures.get(i) {
            Some(texture) => (caches.textures.get_or_upload(gpu, texture), texture.sampler),
            None => (None, SamplerState::wrap()),
        };
        let texture = match texture {
            Some(texture) => texture,
            None => {
                stats.missing_textures += 1;
                caches.textures.white(gpu)?
            }
        };
        bound.push((texture, caches.samplers.get(gpu, sampler)));
    }
    let entries: Vec<wgpu::BindGroupEntry<'_>> = bound
        .iter()
        .enumerate()
        .flat_map(|(i, (texture, sampler))| {
            let i = i as u32;
            [
                wgpu::BindGroupEntry {
                    binding: crate::core::shader_interface::texture_binding(i),
                    resource: wgpu::BindingResource::TextureView(&texture.view),
                },
                wgpu::BindGroupEntry {
                    binding: crate::core::shader_interface::sampler_binding(i),
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ]
        })
        .collect();
    let texture_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("pass textures"),
        layout: &layout.groups[1],
        entries: &entries,
    });
    let mut block = cx.header.to_vec();
    block.extend_from_slice(&material.uniforms(stage.entry));
    let offset = caches.meshes.frame.uniforms.push(&block);
    stats.draws += 1;
    stats.instances += u64::from(batch.count);
    stats.triangles += u64::from(part.index_count / 3) * u64::from(batch.count);
    Some(Prepared {
        pipeline,
        layout,
        mesh,
        textures: texture_group,
        offset,
        indices: part.index_start..part.index_start + part.index_count,
        instances: batch.first..batch.first + batch.count,
    })
}

fn prepare_full_screen(cx: &Context<'_>, stage: &StageDesc, fragment: crate::app::model_preview::next::gpu::ShaderId, caches: &mut ResourceCaches, stats: &mut FrameStats) -> Option<PreparedFullScreen> {
    let gpu = cx.gpu;
    let key = PipelineKey {
        vertex: plain::full_screen_vertex(),
        fragment: Some(fragment),
        layout: VertexLayoutId(0),
        targets: stage.targets.id(cx.formats),
        state: stage.state_override.clone().unwrap_or_else(plain::full_screen_state),
    };
    let layout = caches.shaders.full_screen_layout(gpu, stage.targets.inputs.len());
    let (Some(vertex), Some(fragment_stage)) = (caches.shaders.stage(key.vertex).cloned(), caches.shaders.stage(fragment).cloned()) else {
        stats.pipelines_failed += 1;
        stats.error(format!("full-screen stage {} has an unregistered shader", stage.name));
        return None;
    };
    let (color_formats, depth_format) = stage.targets.formats(cx.formats);
    let group = layout.clone();
    let label = stage.name.to_owned();
    let pipeline = pipeline(caches, &key, stats, move || PipelineDesc {
        label,
        vertex: vertex.desc(),
        fragment: Some(fragment_stage.desc()),
        buffers: Vec::new(),
        bind_group_layouts: vec![Some(group)],
        color_formats,
        depth_format,
        state: PassState::default(),
        sample_count: 1,
    })?;
    let views: Vec<&GpuTexture> = stage.targets.inputs.iter().filter_map(|t| cx.target(*t)).collect();
    if views.len() != stage.targets.inputs.len() {
        stats.error(format!("full-screen stage {} reads a target the frame does not have", stage.name));
        return None;
    }
    let entries: Vec<wgpu::BindGroupEntry<'_>> = views
        .iter()
        .enumerate()
        .map(|(i, t)| wgpu::BindGroupEntry { binding: i as u32, resource: wgpu::BindingResource::TextureView(&t.view) })
        .collect();
    let inputs = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("full-screen inputs"), layout: &layout, entries: &entries });
    Some(PreparedFullScreen { pipeline, inputs })
}

/// Groups 0, 2 and 3 of a standard layout: the uniform ring at a dynamic
/// offset, the empty storage group, the records.
fn shared_groups(gpu: &Gpu, layout: &StandardLayout, uniforms: &wgpu::Buffer, binding_size: u64, records: &wgpu::Buffer) -> [wgpu::BindGroup; 3] {
    let make = |label: &str, layout: &wgpu::BindGroupLayout, entries: &[wgpu::BindGroupEntry<'_>]| {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(label), layout, entries })
    };
    [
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
        make("pass storage", &layout.groups[2], &[]),
        make("instance records", &layout.groups[3], &[wgpu::BindGroupEntry { binding: 0, resource: records.as_entire_binding() }]),
    ]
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
    // Caches made without `ResourceCaches::new` lack the built-in stages.
    if caches.shaders.stage(plain::full_screen_vertex()).is_none() {
        plain::register(&mut caches.shaders);
    }
    let mut stats = FrameStats::default();
    let formats = TargetFormats {
        hdr: out.hdr.format,
        ldr: out.ldr.format,
        depth: out.depth.format,
        frame: frame.targets.iter().map(|t| t.format).collect(),
    };
    let plan = plan_frame(frame, scene, vis, view, &formats);
    stats.parts_without_pass = plan.parts_without_pass;
    stats.layout_mismatches = plan.layout_mismatches;
    let uploads_before = (caches.textures.uploads, caches.meshes.uploads);
    let extra: Vec<Arc<GpuTexture>> = frame.targets.iter().map(|t| caches.meshes.frame.target(gpu, t.format, out.size)).collect();
    let header = header(view, scene);
    let cx = Context { gpu, scene, formats: &formats, header: &header, out, extra: &extra };

    let mut draws: Vec<Vec<Prepared>> = Vec::with_capacity(frame.stages.len());
    let mut full_screen: Vec<Option<PreparedFullScreen>> = Vec::with_capacity(frame.stages.len());
    for (stage, planned) in frame.stages.iter().zip(&plan.stages) {
        let lines = stage.state_override.as_ref().is_some_and(|s| s.polygon == PolygonKey::LINE);
        if lines && !gpu.has(wgpu::Features::POLYGON_MODE_LINE) {
            stats.stages_skipped += 1;
        }
        let mut prepared = Vec::new();
        let mut screen = None;
        match &stage.kind {
            StageKind::Draw => {
                for batch in &planned.batches {
                    if let Some(draw) = prepare_batch(&cx, stage, batch, caches, &mut stats) {
                        prepared.push(draw);
                    }
                }
            }
            StageKind::FullScreen(fragment) => screen = prepare_full_screen(&cx, stage, *fragment, caches, &mut stats),
            StageKind::Copy { .. } | StageKind::Clear => {}
        }
        draws.push(prepared);
        full_screen.push(screen);
    }

    caches.meshes.frame.uniforms.flush(gpu);
    let records = caches.meshes.frame.write_records(gpu, &plan.records).clone();
    let uniforms = caches.meshes.frame.uniforms.buffer().cloned();
    let binding_size = caches.meshes.frame.uniforms.binding_size();
    let mut shared: HashMap<usize, [wgpu::BindGroup; 3]> = HashMap::new();
    if let Some(uniforms) = &uniforms {
        for draw in draws.iter().flatten() {
            shared
                .entry(Arc::as_ptr(&draw.layout) as usize)
                .or_insert_with(|| shared_groups(gpu, &draw.layout, uniforms, binding_size, &records));
        }
    }

    for (s, stage) in frame.stages.iter().enumerate() {
        if let StageKind::Copy { from, to } = stage.kind {
            let (from, to) = (cx.target(TargetRef::from_index(from)), cx.target(TargetRef::from_index(to)));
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
        let clear = stage.clear.unwrap_or_default();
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
        let depth_stencil_attachment = stage.targets.depth.and_then(|t| cx.target(t)).map(|texture| wgpu::RenderPassDepthStencilAttachment {
            view: &texture.view,
            depth_ops: Some(wgpu::Operations { load: load(clear.depth), store: wgpu::StoreOp::Store }),
            stencil_ops: texture
                .format
                .has_stencil_aspect()
                .then(|| wgpu::Operations { load: load(clear.stencil), store: wgpu::StoreOp::Store }),
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(stage.name),
            color_attachments: &color_attachments,
            depth_stencil_attachment,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for draw in &draws[s] {
            let Some(groups) = shared.get(&(Arc::as_ptr(&draw.layout) as usize)) else { continue };
            pass.set_pipeline(&draw.pipeline);
            pass.set_bind_group(UNIFORM_GROUP, &groups[0], &[draw.offset]);
            pass.set_bind_group(TEXTURE_GROUP, &draw.textures, &[]);
            pass.set_bind_group(STORAGE_GROUP, &groups[1], &[]);
            pass.set_bind_group(INSTANCE_GROUP, &groups[2], &[]);
            pass.set_vertex_buffer(0, draw.mesh.vertices.slice(..));
            pass.set_index_buffer(draw.mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(draw.indices.clone(), 0, draw.instances.clone());
        }
        if let Some(screen) = &full_screen[s] {
            pass.set_pipeline(&screen.pipeline);
            pass.set_bind_group(0, &screen.inputs, &[]);
            pass.draw(0..3, 0..1);
        }
        stats.stages += 1;
    }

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
    use crate::app::model_preview::next::scene::bounds::{Aabb, scale_translation};
    use crate::app::model_preview::next::scene::instance::{FadeRange, Instance, InstanceLighting, PickId};
    use crate::app::model_preview::next::scene::material::{MaterialEntry, MaterialPasses, SortLayer, VertexKind};
    use crate::app::model_preview::next::scene::mesh::{MeshDesc, MeshEntry, MeshPart, PartKind, SortPoint, VertexLayout};
    use crate::app::model_preview::next::scene::EntryName;
    use crate::app::model_preview::next::stages::desc::{ClearValues, PassFilter, Select, TargetSet};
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
        };
        let vis = all_visible(&scene);
        let run = |s: StageDesc| plan_frame(&FrameDesc { targets: Vec::new(), stages: vec![s] }, &scene, &vis, &view_down_x(0.0), &formats());
        let plan = run(stage(plain::MATERIAL, PassFilter::Opaque, DrawableTags::ALL));
        let meshes: Vec<u32> = plan.stages[0].batches.iter().map(|b| b.mesh.0).collect();
        assert_eq!(meshes, vec![0, 2], "the transparent part is filtered out, mesh 3's layout does not match");
        assert_eq!(plan.layout_mismatches, 1);
        let plan = run(stage(plain::CLUSTER, PassFilter::All, DrawableTags::INSTANCE));
        let meshes: Vec<u32> = plan.stages[0].batches.iter().map(|b| b.mesh.0).collect();
        assert_eq!(meshes, vec![1], "the structure instance is not selected; Picky has no cluster pass");
        assert_eq!(plan.parts_without_pass, 2);
    }

    #[test]
    fn transparents_draw_by_layer_then_far_to_near() {
        let mut scene = Scene {
            materials: vec![material([1.0, 1.0, 1.0, 0.5]), MaterialEntry { passes: Arc::new(Picky { layout: VertexLayout::plain().id() }) }],
            ..Scene::default()
        };
        let mut sorted = cube(MaterialId(0), PartKind::Transparent, 1.0);
        // A sorting record 100 units ahead of the mesh origin.
        sorted.desc.parts[0].sort = Some(SortPoint { position: [100.0, 0.0, 0.0] });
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
        };
        let frame = FrameDesc { targets: Vec::new(), stages: vec![stage] };
        let plan = plan_frame(&frame, &scene, &all_visible(&scene), &view_down_x(0.0), &formats());
        let order: Vec<u32> = (0..plan.record_count()).map(|r| plan.record_instance(r)).collect();
        assert_eq!(order, vec![3, 2, 4, 1, 0]);
        // 4, 1 and 0 are adjacent with the same mesh: one draw of three.
        let counts: Vec<u32> = plan.stages[0].batches.iter().map(|b| b.count).collect();
        assert_eq!(counts, vec![1, 1, 3]);
        assert!(plan.stages[0].batches.iter().all(|b| b.key.state.blend[0] == BlendKey::alpha()));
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

    use super::tests::{cube, material, place};
    use super::*;
    use crate::app::model_preview::next::cache::Budget;
    use crate::app::model_preview::next::cache::textures::{OwnedTexture, TextureKey, TextureSource};
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::gpu::{DEPTH_FORMAT, TextureKind, read_back_rgba8};
    use crate::app::model_preview::next::scene::bounds::{Aabb, scale_translation};
    use crate::app::model_preview::next::scene::cull::cull;
    use crate::app::model_preview::next::scene::material::{MaterialEntry, MaterialTexture};
    use crate::app::model_preview::next::scene::mesh::PartKind;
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
            depth: make("depth", depth_format, wgpu::TextureUsages::RENDER_ATTACHMENT),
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
}
