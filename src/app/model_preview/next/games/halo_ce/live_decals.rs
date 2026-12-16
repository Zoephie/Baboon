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

use blam_sim::structures::structure_runtime_decals_halo1::{Halo1DecalInputs, Halo1DecalMesh};

use super::decals::{decal_alpha_reference, decal_branch, decal_entry, decal_state};
use super::level_view::CeLevelView;
use super::materials::{image_texture, solid};
use super::structure::CeStructureBuilder;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use crate::app::model_preview::next::effects::layer::placeholder_mesh;
use crate::app::model_preview::next::effects::scenery::CeScenerySet;
use crate::app::model_preview::next::effects::shader::particle_layout;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_shade::interface::TextureKind as InterfaceTextureKind;
use blam_tags::bitmap::SamplerKind;

/// Floats of one decal vertex record: position (w 1), colour (RGBA), uv.
pub const LIVE_DECAL_FLOATS: usize = 12;

/// The most decals standing at once: the `decals` data array's size
/// (`decals_initialize` MCC tag_test `0x5238D0`: 0x2000). When it is full
/// `decal_insert` (`0x5206E0`) fails and the new decal is not made.
pub const MOST_DECALS: usize = 0x2000;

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

/// How old a decal is at its set's time, and the alpha byte its fade gives:
/// `decals_update` (`0x523D10`) fades over the last `decay` seconds of its
/// `lifetime` (none for a lifetime of 0, which stands for good), and
/// `rasterizer_decals_draw_unbatched` (`0x842CD0`) takes `255 − ((A × fade +
/// 127) >> 8)`. `None` past its lifetime.
pub fn live_decal_alpha((lifetime, decay, intensity): (f32, f32, u8), age: f32) -> Option<u8> {
    if lifetime != 0.0 && lifetime <= age {
        return None;
    }
    let fade = if lifetime > 0.0 && decay > 0.0 && decay > lifetime - age { (((lifetime - age) / decay) * 255.0) as u32 } else { 255 };
    Some((255 - ((u32::from(intensity) * fade + 127) >> 8)) as u8)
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

/// The level's decal vertex cache and `decals` array (blam-sim
/// [`Halo1DecalCache`]), shared by the sets' decal makers and the live
/// decals: `capacity` pages (10240, `0x843070`) and [`MOST_DECALS`] datums,
/// the scenario's permanent decals holding theirs for good. A decal that
/// does not fit evicts the least recently drawn decal neither locked nor
/// permanent (`lruv_cache` with `sub_843970`'s locked test: flags & 3);
/// recency is the step a decal was made or its batch last drew, whichever
/// is later. The cache's pages are counted, not placed: the game's are
/// contiguous runs, so it can also fail for want of a run.
#[derive(Debug, Default)]
pub struct CeDecalCache {
    state: Mutex<CacheState>,
}

/// Pages of the `decal vertex cache` (`0x843070`: 10240 of 64 bytes).
pub const DECAL_CACHE_PAGES: u32 = 10240;

#[derive(Debug, Default)]
struct CacheState {
    capacity: u32,
    datums: usize,
    permanent_pages: u32,
    permanent_datums: usize,
    used: u32,
    inserted: usize,
    next: u64,
    step: u64,
    entries: Vec<CacheEntry>,
    drawn: HashMap<Option<(u8, u16)>, u64>,
    cells: std::collections::HashSet<(u8, u16)>,
    evicted: usize,
}

#[derive(Debug, Clone, Copy)]
struct CacheEntry {
    id: u64,
    pages: u32,
    inserted: bool,
    locked: bool,
    made: u64,
    cell: (u8, u16),
}

impl CeDecalCache {
    /// A cache of `capacity` pages and `datums` datums, with the scenario's
    /// decals (`permanent`) in it for good.
    pub fn new(capacity: u32, datums: usize, permanent: &[Halo1DecalMesh]) -> Self {
        let permanent_pages = permanent.iter().map(|mesh| mesh.pages).sum::<u32>().min(capacity);
        let permanent_datums = permanent.len().min(datums);
        Self { state: Mutex::new(CacheState { capacity, datums, permanent_pages, permanent_datums, used: permanent_pages, inserted: permanent_datums, next: 1, ..CacheState::default() }) }
    }

    /// The game's: [`DECAL_CACHE_PAGES`] and [`MOST_DECALS`].
    pub fn game(permanent: &[Halo1DecalMesh]) -> Self {
        Self::new(DECAL_CACHE_PAGES, MOST_DECALS, permanent)
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, CacheState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Empty of effect decals (the sets started again).
    pub fn reset(&self) {
        let mut s = self.lock_state();
        s.entries.clear();
        s.drawn.clear();
        s.used = s.permanent_pages;
        s.inserted = s.permanent_datums;
        s.evicted = 0;
    }

    /// The clusters that have batches of their own (others draw with a key's batch of none).
    pub fn set_cells(&self, cells: impl IntoIterator<Item = (u8, u16)>) {
        self.lock_state().cells = cells.into_iter().collect();
    }

    /// One more step of the level clock.
    pub fn step(&self) {
        self.lock_state().step += 1;
    }

    /// The batch of `cell` drew now.
    pub fn touch(&self, cell: Option<(u8, u16)>) {
        let mut s = self.lock_state();
        let step = s.step;
        s.drawn.insert(cell, step);
    }

    pub fn alive(&self, id: u64) -> bool {
        self.lock_state().entries.iter().any(|entry| entry.id == id)
    }

    /// Let decal `id` go (past its lifetime).
    pub fn free(&self, id: u64) {
        let mut s = self.lock_state();
        if let Some(at) = s.entries.iter().position(|entry| entry.id == id) {
            let entry = s.entries.remove(at);
            s.used -= entry.pages;
            if entry.inserted {
                s.inserted -= 1;
            }
        }
    }

    /// Decals evicted for room since the last reset.
    pub fn evicted(&self) -> usize {
        self.lock_state().evicted
    }

    /// Pages in use.
    pub fn used(&self) -> u32 {
        self.lock_state().used
    }
}

impl CacheState {
    fn recency(&self, entry: &CacheEntry) -> u64 {
        let batch = if self.cells.contains(&entry.cell) { Some(entry.cell) } else { None };
        entry.made.max(self.drawn.get(&batch).copied().unwrap_or(0))
    }
}

impl blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalCache for &CeDecalCache {
    fn allocate(&mut self, pages: u32, cell: (u8, u16)) -> Option<u64> {
        let mut s = self.lock_state();
        if pages > s.capacity - s.permanent_pages {
            return None;
        }
        while s.used + pages > s.capacity {
            let victim = s.entries.iter().enumerate().filter(|(_, entry)| !entry.locked).min_by_key(|(at, entry)| (s.recency(entry), *at)).map(|(at, _)| at)?;
            let entry = s.entries.remove(victim);
            s.used -= entry.pages;
            if entry.inserted {
                s.inserted -= 1;
            }
            s.evicted += 1;
        }
        let id = s.next;
        s.next += 1;
        let made = s.step;
        s.used += pages;
        // Unlocked until `decal_insert` says (the game's datum is not yet there).
        s.entries.push(CacheEntry { id, pages, inserted: false, locked: false, made, cell });
        Some(id)
    }

    fn insert(&mut self, id: u64) -> bool {
        let mut s = self.lock_state();
        let Some(at) = s.entries.iter().position(|entry| entry.id == id) else { return false };
        if s.inserted >= s.datums {
            let entry = s.entries.remove(at);
            s.used -= entry.pages;
            return false;
        }
        s.inserted += 1;
        s.entries[at].inserted = true;
        true
    }

    fn lock(&mut self, id: u64, locked: bool) {
        let mut s = self.lock_state();
        if let Some(entry) = s.entries.iter_mut().find(|entry| entry.id == id) {
            entry.locked = locked;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CE-FX-AUDIT: the decal vertex cache, full, evicts the least recently
    /// drawn decal neither locked nor permanent (`lruv_cache`, locked test
    /// `sub_843970`): of two old unlocked decals, the one whose cluster drew
    /// since keeps its pages and the other goes. Controls: a locked decal is
    /// never evicted (with only it left, a new decal does not fit and is not
    /// made), and the `decals` array refuses a datum past its size.
    #[test]
    fn the_decal_cache_evicts_the_least_recently_drawn_unlocked_decal() {
        use blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalCache;
        let cache = CeDecalCache::new(10, 8, &[]);
        cache.set_cells([(0, 1), (0, 2), (0, 3)]);
        let mut handle: &CeDecalCache = &cache;
        let make = |handle: &mut &CeDecalCache, pages: u32, cell: (u8, u16), locked: bool| -> Option<u64> {
            let id = handle.allocate(pages, cell)?;
            assert!(handle.insert(id));
            handle.lock(id, locked);
            Some(id)
        };
        let locked = make(&mut handle, 4, (0, 3), true).expect("room");
        let a = make(&mut handle, 3, (0, 1), false).expect("room");
        cache.step();
        let b = make(&mut handle, 3, (0, 2), false).expect("room");
        cache.step();
        cache.touch(Some((0, 1)));
        cache.step();
        let c = make(&mut handle, 3, (0, 1), false).expect("room once one goes");
        assert!(cache.alive(a), "cluster 1 drew since: kept");
        assert!(!cache.alive(b), "the least recently drawn goes");
        assert!(cache.alive(c) && cache.alive(locked));
        assert_eq!(cache.used(), 10);
        // Controls: only the locked one would be left to evict.
        cache.free(a);
        cache.free(c);
        assert!(make(&mut handle, 7, (0, 1), false).is_none(), "a locked decal is never evicted");
        let small = CeDecalCache::new(100, 1, &[]);
        let mut small_handle: &CeDecalCache = &small;
        let first = small_handle.allocate(1, (0, 1)).expect("room");
        assert!(small_handle.insert(first));
        let second = small_handle.allocate(1, (0, 1)).expect("pages");
        assert!(!small_handle.insert(second), "the decals array is full");
        assert!(!small.alive(second) && small.used() == 1);
    }

    /// CE-FX-AUDIT: a decal on the clock stands at its full alpha until its
    /// last `decay` seconds, fades through them, and is gone at its
    /// lifetime; control: a lifetime of 0 stands for good, whatever its age.
    #[test]
    fn a_live_decal_fades_over_its_decay_and_goes_at_its_lifetime() {
        let decal = (10.0, 4.0, 255);
        assert_eq!(live_decal_alpha(decal, 1.0), Some(1), "full intensity: alpha byte !254, wholly drawn");
        let half = live_decal_alpha(decal, 8.0).expect("still there");
        assert!((100..=160).contains(&half), "halfway through its decay: {half}");
        assert_eq!(live_decal_alpha(decal, 10.0), None, "gone at its lifetime");
        let lasting = (0.0, 4.0, 255);
        assert_eq!(live_decal_alpha(lasting, 1.0e6), Some(1), "control: lifetime 0 stands for good");
    }
}
