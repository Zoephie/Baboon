//! Meshes on the GPU, one upload per definition however many instances
//! place it, under the budget; and the buffers a frame streams (its uniform
//! ring and instance records). Owned by B-2.

use std::collections::HashMap;
use std::sync::Arc;

use wgpu::util::DeviceExt;

use super::budget::LruStore;
use crate::app::model_preview::next::gpu::{FrameUniforms, Gpu, GpuTexture};
use crate::app::model_preview::next::scene::MeshDesc;

/// A mesh definition's identity: the address and length of its shared
/// vertex and index arrays, and of its streams' bytes (meshes that share one
/// patch's vertices and indices, each with its own per-instance stream, are
/// different meshes). The cache entry holds every array, so no address can
/// be reused while the entry lives.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MeshKey {
    vertices: usize,
    indices: usize,
    len: usize,
    /// Each stream's (address, length); 0, 0 for one with no bytes. Empty for
    /// a mesh with no streams.
    streams: Vec<(usize, usize)>,
}

impl MeshKey {
    pub fn of(desc: &MeshDesc) -> Self {
        Self {
            vertices: desc.vertices.as_ptr() as usize,
            indices: desc.indices.as_ptr() as usize,
            len: desc.vertices.len() ^ (desc.indices.len() << 1),
            streams: desc.streams.iter().map(|s| s.bytes.as_ref().map_or((0, 0), |b| (b.as_ptr() as usize, b.len()))).collect(),
        }
    }
}

/// A mesh's vertex, index and stream bytes, kept alive with its GPU buffers.
type KeptBytes = (Arc<[u8]>, Arc<[u32]>, Vec<Arc<[u8]>>);

/// A mesh's buffers.
pub struct GpuMesh {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    /// The extra streams, in `MeshDesc::streams` order (`None` where the
    /// stream has no bytes).
    pub streams: Vec<Option<wgpu::Buffer>>,
    pub bytes: u64,
    _keep: KeptBytes,
}

/// What a frame streams to the GPU, kept from frame to frame.
#[derive(Default)]
pub struct FrameBuffers {
    pub uniforms: FrameUniforms,
    /// The instance records (`stages/executor.rs`), grown as needed.
    pub records: Option<wgpu::Buffer>,
    /// The frame's own targets, by format, size and ordinal (the how-manyth
    /// target of that format and size in the frame: `FrameDesc::target_ordinals`).
    pub targets: Vec<(wgpu::TextureFormat, [u32; 2], u32, Arc<GpuTexture>)>,
    /// FRAME-PERF: draws' texture bind groups, kept from frame to frame.
    pub texture_groups: TextureGroups,
}

/// A texture bind group's key: its layout and samplers by address, and the
/// texture view of each binding (a view keeps its texture). The entry holds
/// the layout and samplers, so no address is reused while its key lives.
pub type TextureGroupKey = (usize, Vec<wgpu::TextureView>, Vec<usize>);

struct TextureGroup {
    group: wgpu::BindGroup,
    last_used: u64,
    _held: (Arc<wgpu::BindGroupLayout>, Vec<Arc<wgpu::Sampler>>),
}

/// FRAME-PERF: the texture bind groups draws made, by what they bind. A
/// draw binding the same textures and samplers through the same layout as
/// in a recent frame takes the group made then instead of making its own
/// (a bind group is immutable, so the two are the same binding). Groups not
/// used for [`TextureGroups::KEPT_FRAMES`] frames are let go, and with them
/// the textures they held.
#[derive(Default)]
pub struct TextureGroups {
    groups: HashMap<TextureGroupKey, TextureGroup>,
    /// Each depth-stencil target's depth-only view, kept as the groups are,
    /// so a group sampling it is the same group next frame.
    depth_views: HashMap<wgpu::Texture, (wgpu::TextureView, u64)>,
    frame: u64,
    /// Groups made, and groups taken from the cache, since it was made.
    pub made: u64,
    pub reused: u64,
}

impl TextureGroups {
    /// Frames (`run_frame` calls, over every view) a group is kept unused.
    pub const KEPT_FRAMES: u64 = 8;

    /// The key of a group binding `textures` and `samplers` through
    /// `layout`.
    pub fn key(layout: &Arc<wgpu::BindGroupLayout>, views: Vec<wgpu::TextureView>, samplers: &[Arc<wgpu::Sampler>]) -> TextureGroupKey {
        (Arc::as_ptr(layout) as usize, views, samplers.iter().map(|s| Arc::as_ptr(s) as usize).collect())
    }

    /// `texture`'s depth-only view (what sampling a depth-stencil target
    /// binds), made once and kept while used.
    pub fn depth_view(&mut self, texture: &wgpu::Texture) -> wgpu::TextureView {
        let frame = self.frame;
        let entry = self.depth_views.entry(texture.clone()).or_insert_with(|| {
            let view = texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("sampled depth"),
                aspect: wgpu::TextureAspect::DepthOnly,
                ..wgpu::TextureViewDescriptor::default()
            });
            (view, frame)
        });
        entry.1 = frame;
        entry.0.clone()
    }

    /// The group made for `key`, marked used this frame.
    pub fn get(&mut self, key: &TextureGroupKey) -> Option<wgpu::BindGroup> {
        let frame = self.frame;
        let found = self.groups.get_mut(key)?;
        found.last_used = frame;
        self.reused += 1;
        Some(found.group.clone())
    }

    /// Keep `group`, made for `key` from `layout`, `textures` and `samplers`.
    pub fn insert(&mut self, key: TextureGroupKey, group: wgpu::BindGroup, layout: Arc<wgpu::BindGroupLayout>, samplers: Vec<Arc<wgpu::Sampler>>) {
        self.made += 1;
        self.groups.insert(key, TextureGroup { group, last_used: self.frame, _held: (layout, samplers) });
    }

    /// The next frame: groups unused for [`Self::KEPT_FRAMES`] go.
    pub fn next_frame(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        self.groups.retain(|_, group| frame - group.last_used <= Self::KEPT_FRAMES);
        self.depth_views.retain(|_, (_, used)| frame - *used <= Self::KEPT_FRAMES);
    }

    /// Let every group go (a tab closed: what it held is freed now).
    pub fn clear(&mut self) {
        self.groups.clear();
        self.depth_views.clear();
    }

    pub fn len(&self) -> usize {
        self.groups.len()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

impl FrameBuffers {
    /// A buffer holding `bytes` for the records, made larger when needed.
    pub fn write_records(&mut self, gpu: &Gpu, bytes: &[u8]) -> &wgpu::Buffer {
        let needed = (bytes.len() as u64).max(256).next_multiple_of(256);
        if self.records.as_ref().is_none_or(|b| b.size() < needed) {
            self.records = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("instance records"),
                size: needed.next_power_of_two(),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let buffer = self.records.as_ref().expect("made above");
        if !bytes.is_empty() {
            gpu.queue.write_buffer(buffer, 0, bytes);
        }
        buffer
    }

    /// A frame target of `format` at `size`, made on first use: the first of
    /// that format and size ([`Self::target_nth`] with 0).
    pub fn target(&mut self, gpu: &Gpu, format: wgpu::TextureFormat, size: [u32; 2]) -> Arc<GpuTexture> {
        self.target_nth(gpu, format, size, 0)
    }

    /// The `nth` frame target of `format` at `size`, made on first use. Two
    /// targets of one format in one frame are two `nth`, so two textures.
    pub fn target_nth(&mut self, gpu: &Gpu, format: wgpu::TextureFormat, size: [u32; 2], nth: u32) -> Arc<GpuTexture> {
        if let Some((_, _, _, texture)) = self.targets.iter().find(|(f, s, n, _)| *f == format && *s == size && *n == nth) {
            return texture.clone();
        }
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("frame target"),
            size: wgpu::Extent3d { width: size[0].max(1), height: size[1].max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let made = Arc::new(GpuTexture { texture, view, format, size: [size[0], size[1], 1], mips: 1 });
        // Keep at most 24, dropping another size's first (a window resized
        // leaves the old size behind; a frame has many targets of its own).
        if self.targets.len() >= 24 {
            let at = self.targets.iter().position(|(_, s, _, _)| *s != size).unwrap_or(0);
            self.targets.remove(at);
        }
        self.targets.push((format, size, nth, made.clone()));
        made
    }
}

/// Meshes on the GPU.
#[derive(Default)]
pub struct MeshCache {
    pub store: LruStore<MeshKey, Arc<GpuMesh>>,
    /// Uploads made, re-uploads after an eviction included.
    pub uploads: u64,
    pub frame: FrameBuffers,
}

impl MeshCache {
    /// `desc` on the GPU, uploaded if it is not.
    pub fn get_or_upload(&mut self, gpu: &Gpu, desc: &MeshDesc) -> Arc<GpuMesh> {
        let key = MeshKey::of(desc);
        if let Some(found) = self.store.get(&key) {
            return found.clone();
        }
        let buffer = |label: &str, contents: &[u8], usage: wgpu::BufferUsages| {
            // A zero-sized buffer cannot be bound, and sizes go in 4-byte steps.
            let mut padded = contents.to_vec();
            padded.resize(padded.len().max(4).next_multiple_of(4), 0);
            gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: &padded, usage })
        };
        let index_bytes: Vec<u8> = desc.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let vertices = buffer("mesh vertices", &desc.vertices, wgpu::BufferUsages::VERTEX);
        let indices = buffer("mesh indices", &index_bytes, wgpu::BufferUsages::INDEX);
        let streams: Vec<Option<wgpu::Buffer>> = desc
            .streams
            .iter()
            .map(|stream| stream.bytes.as_ref().map(|bytes| buffer("mesh stream", bytes, wgpu::BufferUsages::VERTEX)))
            .collect();
        let bytes = vertices.size() + indices.size() + streams.iter().flatten().map(wgpu::Buffer::size).sum::<u64>();
        self.uploads += 1;
        let kept_streams: Vec<Arc<[u8]>> = desc.streams.iter().filter_map(|s| s.bytes.clone()).collect();
        let mesh = Arc::new(GpuMesh { vertices, indices, streams, bytes, _keep: (desc.vertices.clone(), desc.indices.clone(), kept_streams) });
        self.store.insert(key, mesh, bytes).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::scene::bounds::Aabb;
    use crate::app::model_preview::next::scene::{StreamDesc, VertexLayout};

    /// Two meshes sharing one patch's vertices and indices, each with its
    /// own per-instance stream, are two keys; the same arrays and stream are
    /// one. The control: a mesh with no streams keys as before (the arrays
    /// alone), so it still equals its clone.
    #[test]
    fn meshes_sharing_a_patch_key_apart_by_their_streams() {
        let vertices: Arc<[u8]> = Arc::from(vec![0u8; 36]);
        let indices: Arc<[u32]> = Arc::from(vec![0u32, 1, 2]);
        let mesh = |streams: Vec<StreamDesc>| MeshDesc {
            layout: VertexLayout::plain(),
            vertices: vertices.clone(),
            indices: indices.clone(),
            parts: Vec::new(),
            streams,
            bounds: Aabb { min: [0.0; 3], max: [1.0; 3] },
        };
        let a: Arc<[u8]> = Arc::from(vec![1u8; 72]);
        let b: Arc<[u8]> = Arc::from(vec![1u8; 72]);
        let with_a = mesh(vec![StreamDesc::per_instance(VertexLayout::plain(), a.clone())]);
        let with_b = mesh(vec![StreamDesc::per_instance(VertexLayout::plain(), b)]);
        assert_ne!(MeshKey::of(&with_a), MeshKey::of(&with_b), "one patch, two streams: two meshes");
        assert_eq!(MeshKey::of(&with_a), MeshKey::of(&mesh(vec![StreamDesc::per_instance(VertexLayout::plain(), a)])));
        assert_eq!(MeshKey::of(&mesh(Vec::new())), MeshKey::of(&mesh(Vec::new())));
        assert_ne!(MeshKey::of(&mesh(Vec::new())), MeshKey::of(&with_a));
    }
}
