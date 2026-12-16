//! Halo CE's effect decals on the level clock (CE-FX-AUDIT): the decals the
//! effect scenery's `decal` parts make as they run (`decal_new` with `a5` 0,
//! MCC tag_test `0x5209D0`, made inline from the effects' own random by the
//! sets' [`CeDecalMaker`](crate::app::model_preview::ce::effects::CeDecalMaker)),
//! each aged and faded as `decals_update` (`0x523D10`) does and dropped
//! past its lifetime, drawn as the structure's decal batches are
//! ([`super::decals`]: `decal.vsh` + `decal_shader.psh`, by blend function,
//! map and image, in the layer's stage).
//!
//! The decals change every step, so a batch is a storage-fed part
//! ([`LIVE_DECAL_WGSL`], the two shaders as WGSL reading the batch's
//! triangles from a storage buffer by vertex index), one per batch key any
//! of the level's effect decal definitions can make.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::structures::structure_runtime_decals_halo1::{CeDecalCache, Halo1DecalInputs, Halo1DecalMesh, MOST_DECALS, live_decal_alpha};

use super::decals::{decal_alpha_reference, decal_branch, decal_entry, decal_state};
use super::level_view::CeLevelView;
use super::materials::{image_texture, solid};
use super::structure::CeStructureBuilder;
use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::effects::layer::placeholder_mesh;
use crate::app::model_preview::next::effects::scenery::CeScenerySet;
use crate::app::model_preview::next::effects::shader::particle_layout;
use crate::app::model_preview::next::gpu::{Filter, SamplerState, ShaderId};
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{
    DrawContext, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshEntry, MeshId, PartKind,
    PassRef, PickId, Scene, StorageData, VertexKind,
};
use blam_shade::interface::TextureKind as InterfaceTextureKind;
use blam_tags::bitmap::SamplerKind;

/// Floats of one decal vertex record: position (w 1), colour (RGBA), uv.
pub const LIVE_DECAL_FLOATS: usize = 12;


/// The most triangle corners one batch draws a frame: a batch of no cluster
/// (decals in a cluster no probe found), and one of a cluster.
const BATCH_CORNERS: u32 = 3 * 16384;
const CLUSTER_BATCH_CORNERS: u32 = 3 * 4096;

/// A batch: its key, and the cluster it is drawn with (`(bsp, cluster)`;
/// none for the batch that takes decals of clusters no probe found).
pub type LiveDecalCell = (LiveDecalKey, Option<(u8, u16)>);

/// `vsh/decal.vsh` and `fx/decal_shader.psh` as WGSL, reading the batch's
/// triangles (three records each) from the part's storage buffer. The
/// header is the stage's (view-projection, eye, params); `branch` is pixel
/// c0 ([`decal_branch`]), `reference.x` c1.x ([`decal_alpha_reference`]).
pub const LIVE_DECAL_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    branch: vec4<f32>,
    reference: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var map: texture_2d<f32>;
@group(1) @binding(1) var map_sampler: sampler;

struct Record {
    position: vec4<f32>,
    color: vec4<f32>,
    uv: vec4<f32>,
};
@group(2) @binding(0) var<storage, read> records: array<Record>;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_decal(@location(0) unused: f32, @builtin(vertex_index) index: u32) -> VsOut {
    var out: VsOut;
    out.position = vec4<f32>(0.0, 0.0, 0.0, 1.0) + vec4<f32>(unused * 0.0);
    if (index >= arrayLength(&records)) {
        return out;
    }
    let r = records[index];
    var p = draw.view_proj * vec4<f32>(r.position.xyz, 1.0);
    if (draw.params.x > 0.5) {
        p.z = (p.z + p.w) * 0.5;
    }
    p.y = -p.y;
    out.position = p;
    out.uv = r.uv.xy;
    out.color = r.color;
    return out;
}

@fragment
fn fs_decal(i: VsOut) -> @location(0) vec4<f32> {
    let tex = textureSample(map, map_sampler, i.uv);
    let col = i.color;
    var res = vec4<f32>(1.0, 0.0, 0.0, 1.0);
    let b = draw.branch;
    if (b.x > 0.0) {
        res = vec4<f32>(tex.rgb * col.rgb * (1.0 - col.a), tex.a);
    }
    if (b.y > 0.0) {
        var rgb = (vec3<f32>(1.0) - tex.rgb) * (vec3<f32>(1.0) - col.rgb) + tex.rgb;
        rgb = (1.0 - col.a) * rgb + vec3<f32>(col.a);
        res = vec4<f32>(rgb, (1.0 - col.a) * tex.a + col.a);
    }
    if (b.z > 0.0) {
        var rgb = (vec3<f32>(0.5) - max(vec3<f32>(0.0), tex.rgb)) * (vec3<f32>(1.0) - col.rgb) + tex.rgb;
        rgb = (1.0 - col.a) * rgb + vec3<f32>(col.a * 0.5);
        res = vec4<f32>(rgb, (1.0 - col.a) * tex.a + col.a * 0.5);
    }
    if (b.w > 0.0) {
        res = vec4<f32>(tex.rgb * col.rgb, tex.a * (1.0 - col.a));
    }
    if (dot(b, vec4<f32>(1.0)) <= 0.0) {
        res = vec4<f32>((1.0 - col.a) * tex.rgb * col.rgb, (1.0 - col.a) * tex.a);
    }
    // `AlphaTest_GreaterREF`: `clip(a - ref)`.
    if (res.a - draw.reference.x < 0.0) {
        discard;
    }
    return res;
}
"#;

fn stage(entry: &str) -> ShaderStage {
    ShaderStage { label: "ce live decal", source: StageSource::Wgsl(Arc::from(LIVE_DECAL_WGSL)), entry: entry.to_owned() }
}

/// What a decal batch is keyed by (`rasterizer_decals_batch_add_decal`:
/// blend function, map and image; the layer picks the stage).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LiveDecalKey {
    pub layer: u8,
    pub blend_function: u8,
    pub map: Option<String>,
    pub bitmap_index: usize,
}

impl LiveDecalKey {
    pub fn of(mesh: &Halo1DecalMesh) -> Self {
        Self { layer: mesh.layer, blend_function: mesh.blend_function, map: mesh.map.as_ref().map(|m| m.path.to_ascii_lowercase()), bitmap_index: mesh.bitmap_index }
    }
}

/// Every batch key `inputs`' definitions can make: each definition's layer,
/// blend and map with each image of the map (one without a map).
pub fn live_decal_keys(inputs: &Halo1DecalInputs) -> Vec<LiveDecalKey> {
    let mut keys: Vec<LiveDecalKey> = Vec::new();
    let mut names: Vec<&String> = inputs.definitions.keys().collect();
    names.sort();
    for name in names {
        let d = &inputs.definitions[name];
        if d.water_effect {
            continue;
        }
        let images = d.bitmap_sizes.len().max(1);
        for bitmap_index in 0..images {
            let key = LiveDecalKey { layer: d.layer, blend_function: d.blend_function, map: d.map.as_ref().map(|m| m.path.to_ascii_lowercase()), bitmap_index };
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

/// The level's effect decals on its clock (module doc).
#[derive(Debug, Default)]
pub struct CeLiveDecals {
    keys: HashMap<LiveDecalCell, usize>,
    state: Mutex<LiveState>,
    /// The level's decal vertex cache and `decals` array, which the sets'
    /// decal makers allocate from as they run.
    cache: Arc<CeDecalCache>,
}

#[derive(Debug, Default)]
struct LiveState {
    data: Vec<StorageData>,
    /// Decals standing at the last step, and those past their lifetime or
    /// beyond the pool.
    standing: usize,
    gone: usize,
    /// Meshes whose batch no key covers.
    unkeyed: usize,
}

impl CeLiveDecals {
    /// A batch for each key with no cluster, and one for each of `cells`.
    pub fn new(keys: Vec<LiveDecalKey>, cells: Vec<(LiveDecalKey, (u8, u16))>, cache: Arc<CeDecalCache>) -> Self {
        cache.set_cells(cells.iter().map(|(_, cell)| *cell));
        let all: Vec<LiveDecalCell> = keys.into_iter().map(|key| (key, None)).chain(cells.into_iter().map(|(key, cell)| (key, Some(cell)))).collect();
        let count = all.len();
        let keys = all.into_iter().enumerate().map(|(at, key)| (key, at)).collect();
        Self { keys, state: Mutex::new(LiveState { data: (0..count).map(|_| StorageData::new(Arc::from(Vec::new()))).collect(), ..LiveState::default() }), cache }
    }

    /// The cache it shares with the sets' decal makers.
    pub fn cache(&self) -> &Arc<CeDecalCache> {
        &self.cache
    }

    pub fn keys(&self) -> Vec<(LiveDecalCell, usize)> {
        let mut keys: Vec<(LiveDecalCell, usize)> = self.keys.iter().map(|(key, &at)| (key.clone(), at)).collect();
        keys.sort_by_key(|(_, at)| *at);
        keys
    }

    /// The decals the sets' effects have made, as they stand at each set's
    /// time, each faded by its age: one past its lifetime is let go
    /// (`decals_update` frees its pages and datum), one the cache evicted is
    /// gone. A batch draws its decals newest first, as a cluster's list
    /// holds them (`decal_reinsert` `0x523220` puts a new decal at the
    /// head).
    pub fn advance(&self, sets: &[CeScenerySet]) {
        self.cache.step();
        let mut records: Vec<Vec<f32>> = (0..self.keys.len()).map(|_| Vec::new()).collect();
        let (mut standing, mut gone, mut unkeyed) = (0usize, 0usize, 0usize);
        // Newest first: by the request's clock time, the latest first.
        let mut made: Vec<(f32, f32, &Halo1DecalMesh)> = Vec::new();
        for set in sets {
            for request in set.effects.decal_requests() {
                let Some(meshes) = &request.made else { continue };
                let born = set.effects.time_of_tick(request.tick);
                let age = set.time() - born;
                made.extend(meshes.iter().map(|mesh| (born, age, mesh)));
            }
        }
        made.sort_by(|a, b| b.0.total_cmp(&a.0));
        {
            for &(_, age, mesh) in &made {
                    let alive = mesh.cache_id.is_none_or(|id| self.cache.alive(id));
                    let alpha = if alive { live_decal_alpha((mesh.lifetime, mesh.decay, mesh.intensity), age) } else { None };
                    let Some(alpha) = alpha else {
                        if let Some(id) = mesh.cache_id {
                            self.cache.free(id);
                        }
                        gone += 1;
                        continue;
                    };
                    if mesh.cache_id.is_none() && standing >= MOST_DECALS {
                        gone += 1;
                        continue;
                    }
                    // Its cluster's batch (`rasterizer_decals_draw`: a
                    // cluster's decals draw when the cluster does), else
                    // the key's batch of no cluster.
                    let key = LiveDecalKey::of(mesh);
                    let cell = (key.clone(), Some((mesh.bsp, mesh.cluster)));
                    let Some(&at) = self.keys.get(&cell).or_else(|| self.keys.get(&(key, None))) else {
                        unkeyed += 1;
                        continue;
                    };
                    standing += 1;
                    // `decal_color`'s `(a, r, g, b)` bytes as RGBA, the alpha faded.
                    let [_, r, g, b] = mesh.color;
                    let color = [r, g, b, alpha].map(|byte| f32::from(byte) / 255.0);
                    let out = &mut records[at];
                    if out.len() / LIVE_DECAL_FLOATS + mesh.indices.len() > self.capacity(at) as usize {
                        continue;
                    }
                    for &index in &mesh.indices {
                        let Some(v) = mesh.vertices.get(index as usize) else { continue };
                        out.extend_from_slice(&[v.position[0], v.position[1], v.position[2], 1.0]);
                        out.extend_from_slice(&color);
                        out.extend_from_slice(&[v.texcoord[0], v.texcoord[1], 0.0, 0.0]);
                    }
            }
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.data = records.iter().map(|floats| StorageData::new(Arc::from(floats.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()))).collect();
        state.standing = standing;
        state.gone = gone;
        state.unkeyed = unkeyed;
    }

    /// How many corners batch `at` draws at most.
    fn capacity(&self, at: usize) -> u32 {
        let clustered = self.keys.iter().any(|((_, cell), &slot)| slot == at && cell.is_some());
        if clustered { CLUSTER_BATCH_CORNERS } else { BATCH_CORNERS }
    }

    /// The (key, cluster) cells the decals `sets` hold stand in.
    pub fn cells_of(sets: &[CeScenerySet]) -> Vec<(LiveDecalKey, (u8, u16))> {
        let mut out: Vec<(LiveDecalKey, (u8, u16))> = Vec::new();
        for set in sets {
            for request in set.effects.decal_requests() {
                for mesh in request.made.iter().flat_map(|made| made.iter()) {
                    let cell = (LiveDecalKey::of(mesh), (mesh.bsp, mesh.cluster));
                    if !out.contains(&cell) {
                        out.push(cell);
                    }
                }
            }
        }
        out
    }

    /// The records of batch `at`.
    pub fn records(&self, at: usize) -> StorageData {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.data.get(at).cloned().unwrap_or_else(|| StorageData::new(Arc::from(Vec::new())))
    }

    /// Decals standing, gone (past their lifetime or the pool) and unkeyed at the last step.
    pub fn counts(&self) -> (usize, usize, usize) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        (state.standing, state.gone, state.unkeyed)
    }
}

/// One batch of live decals: its layer's stage, blend and image.
pub struct CeLiveDecalBatch {
    entry: EntryName,
    layer: u8,
    blend_function: u8,
    image: Option<Arc<Image>>,
    live: Arc<CeLiveDecals>,
    at: usize,
    /// The cluster it draws with (none: a key's batch of no cluster).
    cell: Option<(u8, u16)>,
    view: Option<Arc<CeLevelView>>,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl std::fmt::Debug for CeLiveDecalBatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CeLiveDecalBatch").field("entry", &self.entry).field("layer", &self.layer).field("at", &self.at).finish()
    }
}

impl MaterialPasses for CeLiveDecalBatch {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == self.entry).then(|| PassRef {
            vertex: self.vertex.id(),
            fragment: Some(self.fragment.id()),
            layout: particle_layout().id(),
            interface: None,
            state: decal_state(self.blend_function),
        })
    }

    fn draw_textures(&self, entry: EntryName, _draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry != self.entry {
            return Vec::new();
        }
        let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] };
        vec![match &self.image {
            Some(image) => MaterialTexture { sampler, ..image_texture(image) },
            None => solid(InterfaceTextureKind::D2, None),
        }]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != self.entry {
            return Vec::new();
        }
        let density = self.view.as_ref().map_or(0.0, |view| view.fog(draw.view).atmospheric_density);
        decal_branch(self.blend_function).into_iter().chain([decal_alpha_reference(self.layer, density), 0.0, 0.0, 0.0]).flat_map(f32::to_le_bytes).collect()
    }

    /// The batch's records; none gets one zero record (the binding needs
    /// one; its corners make no triangle).
    fn draw_storage(&self, entry: EntryName, _draw: &DrawContext<'_>) -> Vec<StorageData> {
        if entry != self.entry {
            return Vec::new();
        }
        // Drawn: its decals are the cache's most recently used
        // (`lruv_block_touch` as the cluster's decals draw).
        self.live.cache.touch(self.cell);
        let records = self.live.records(self.at);
        if records.bytes.len() >= LIVE_DECAL_FLOATS * 4 {
            return vec![records];
        }
        vec![StorageData::new(Arc::from(vec![0u8; LIVE_DECAL_FLOATS * 4]))]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// `live`'s batches into `scene`, each a storage-fed part over `bounds`
/// drawn in its layer's stage as a [`DrawableTags::DECAL`] instance of its
/// cluster, so a cluster's decals draw when the cluster does, as the
/// structure's decals do (`rasterizer_decals_draw`, per rendered cluster);
/// a key's batch of no cluster takes decals of clusters no probe found.
/// The instances added.
pub(in crate::app::model_preview) fn ce_place_live_decals(builder: &mut CeStructureBuilder, live: &Arc<CeLiveDecals>, scene: &mut Scene, bounds: Aabb, mut pick: impl FnMut(u32) -> PickId) -> std::ops::Range<u32> {
    let first = scene.instances.len() as u32;
    for ((key, cell), at) in live.keys() {
        let image = key.map.as_ref().and_then(|map| builder.image(map, SamplerKind::Texture2D, key.bitmap_index));
        let material = Arc::new(CeLiveDecalBatch {
            entry: decal_entry(key.layer),
            layer: key.layer,
            blend_function: key.blend_function,
            image,
            live: Arc::clone(live),
            at,
            cell,
            view: builder.fog.clone(),
            vertex: stage("vs_decal"),
            fragment: stage("fs_decal"),
        });
        let id = MaterialId(scene.materials.len() as u32);
        scene.materials.push(MaterialEntry { passes: material });
        let center = std::array::from_fn(|k| (bounds.min[k] + bounds.max[k]) * 0.5);
        let mut desc = placeholder_mesh(live.capacity(at), id, center, bounds);
        for part in &mut desc.parts {
            part.kind = PartKind::Opaque;
            part.sort = None;
        }
        let mesh = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry { desc });
        let index = scene.instances.len() as u32;
        scene.instances.push(Instance {
            mesh,
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: cell,
            tags: DrawableTags::DECAL,
            pick: pick(index - first),
        });
    }
    first..scene.instances.len() as u32
}
