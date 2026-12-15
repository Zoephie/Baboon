//! Meshes: vertex bytes in a layout, indices, parts and extra streams.
//! A mesh is one definition, uploaded once however many instances place it
//! (Reach m50: 29,482 instances of 3,497 definitions, 02-kit-census §3).
//! Owned by B-2.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::BoundingSphere;
use super::material::MaterialId;
use crate::app::model_preview::next::gpu::VertexLayoutId;
use crate::app::model_preview::next::gpu::pipeline::VertexBufferDesc;

/// A mesh's index in [`Scene::meshes`](super::Scene::meshes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MeshId(pub u32);

/// A vertex attribute's format. The renderer's own list, so layouts hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VertexFormat {
    Float32,
    Float32x2,
    Float32x3,
    Float32x4,
    Unorm8x4,
    Snorm8x4,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    Snorm16x2,
    #[allow(dead_code)]
    Snorm16x4,
    #[allow(dead_code)]
    Unorm16x2,
    #[allow(dead_code)]
    Unorm16x4,
    #[allow(dead_code)]
    Uint8x4,
    #[allow(dead_code)]
    Uint16x4,
    Uint32,
}

impl VertexFormat {
    pub fn wgpu(self) -> wgpu::VertexFormat {
        match self {
            Self::Float32 => wgpu::VertexFormat::Float32,
            Self::Float32x2 => wgpu::VertexFormat::Float32x2,
            Self::Float32x3 => wgpu::VertexFormat::Float32x3,
            Self::Float32x4 => wgpu::VertexFormat::Float32x4,
            Self::Unorm8x4 => wgpu::VertexFormat::Unorm8x4,
            Self::Snorm8x4 => wgpu::VertexFormat::Snorm8x4,
            Self::Snorm16x2 => wgpu::VertexFormat::Snorm16x2,
            Self::Snorm16x4 => wgpu::VertexFormat::Snorm16x4,
            Self::Unorm16x2 => wgpu::VertexFormat::Unorm16x2,
            Self::Unorm16x4 => wgpu::VertexFormat::Unorm16x4,
            Self::Uint8x4 => wgpu::VertexFormat::Uint8x4,
            Self::Uint16x4 => wgpu::VertexFormat::Uint16x4,
            Self::Uint32 => wgpu::VertexFormat::Uint32,
        }
    }

    #[cfg(test)]
    pub fn size(self) -> u32 {
        self.wgpu().size() as u32
    }
}

/// One attribute of a vertex buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VertexAttribute {
    /// The shader location.
    pub location: u32,
    pub format: VertexFormat,
    /// Byte offset in the vertex.
    pub offset: u32,
}

/// A vertex layout: one interleaved buffer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct VertexLayout {
    pub stride: u32,
    pub attributes: Vec<VertexAttribute>,
}

impl VertexLayout {
    /// The layout every Phase 1 mesh uses and `stages/plain.rs` reads:
    /// position (0), normal (1) and lightmap coordinate (2), all floats,
    /// 32 bytes (the level scene's `LEVEL_VERTEX_STRIDE` records).
    pub fn plain() -> Self {
        let attribute = |location, format, offset| VertexAttribute { location, format, offset };
        Self {
            stride: 32,
            attributes: vec![
                attribute(0, VertexFormat::Float32x3, 0),
                attribute(1, VertexFormat::Float32x3, 12),
                attribute(2, VertexFormat::Float32x2, 24),
            ],
        }
    }

    /// The layout's id: a stable hash of its stride and attributes.
    pub fn id(&self) -> VertexLayoutId {
        let mut hasher = std::hash::DefaultHasher::new();
        self.hash(&mut hasher);
        VertexLayoutId(hasher.finish() as u32)
    }

    /// The layout as a pipeline's vertex buffer.
    pub fn buffer_desc(&self) -> VertexBufferDesc {
        self.buffer_desc_stepped(StreamStep::Vertex)
    }

    /// The layout as a pipeline's vertex buffer read once per `step`.
    pub fn buffer_desc_stepped(&self, step: StreamStep) -> VertexBufferDesc {
        VertexBufferDesc {
            stride: u64::from(self.stride),
            step: step.wgpu(),
            attributes: self
                .attributes
                .iter()
                .map(|a| wgpu::VertexAttribute {
                    format: a.format.wgpu(),
                    offset: u64::from(a.offset),
                    shader_location: a.location,
                })
                .collect(),
        }
    }
}

/// What an extra stream carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamKind {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    LightmapUv,
    #[allow(dead_code)]
    PerVertexProbe,
    Prt,
    /// A baked colour a vertex (Halo 3's `mesh has vertex color`).
    VertexColor,
}

/// How often a bound stream advances: once a vertex, or once an instance
/// of the draw (`D3DSTREAMSOURCE_INSTANCEDATA`, `D3D11_INPUT_PER_INSTANCE_DATA`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamStep {
    Vertex,
    Instance,
}

impl StreamStep {
    pub fn wgpu(self) -> wgpu::VertexStepMode {
        match self {
            Self::Vertex => wgpu::VertexStepMode::Vertex,
            Self::Instance => wgpu::VertexStepMode::Instance,
        }
    }
}

/// An extra vertex stream: lightmap UV, per-vertex probe, PRT, or a
/// per-instance stream, in its own buffer beside the mesh's vertices.
///
/// A stream with a `step` is bound: draws set it at vertex buffer slot
/// 1, 2, ... in [`MeshDesc::streams`] order among the bound ones, its
/// attributes join the pipeline's (their locations must not repeat the
/// mesh layout's), and it is part of the mesh's layout id
/// ([`MeshDesc::layout_id`]). A stream with no step is uploaded only.
///
/// A mesh with a bound [`StreamStep::Instance`] stream draws each part as
/// that many GPU instances ([`MeshDesc::stream_instances`]: the engine's
/// `DrawIndexedInstanced(index count, instances)`), not one per instance
/// record: its passes must not read the instance records (group 3) by
/// `instance_index`, which then counts the stream's elements.
#[derive(Debug, Clone, Default)]
pub struct StreamDesc {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub kind: Option<StreamKind>,
    pub layout: VertexLayout,
    pub bytes: Option<Arc<[u8]>>,
    pub step: Option<StreamStep>,
}

impl StreamDesc {
    /// A bound per-instance stream of `bytes` in `layout`.
    pub fn per_instance(layout: VertexLayout, bytes: Arc<[u8]>) -> Self {
        Self { kind: None, layout, bytes: Some(bytes), step: Some(StreamStep::Instance) }
    }
}

/// The id of a mesh layout `layout` with `streams` beside it: the layout's
/// own id when none is bound (every mesh without a bound stream keeps the id
/// it had), else a hash of the layout and each bound stream's layout and
/// step, in order. A pass names it as its `PassRef::layout`.
pub fn layout_id_with<'a>(layout: &VertexLayout, streams: impl IntoIterator<Item = &'a StreamDesc>) -> VertexLayoutId {
    let bound: Vec<(&VertexLayout, StreamStep)> = streams.into_iter().filter_map(|s| s.step.map(|step| (&s.layout, step))).collect();
    if bound.is_empty() {
        return layout.id();
    }
    let mut hasher = std::hash::DefaultHasher::new();
    layout.hash(&mut hasher);
    bound.hash(&mut hasher);
    VertexLayoutId(hasher.finish() as u32)
}

/// What a part draws as.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PartKind {
    #[default]
    Opaque,
    Transparent,
}

/// A part's sorting point, for transparents: the position of the
/// geometry's `part sorting position` record, which 1-h3-level §2.2 hands
/// to `c_transparency_renderer::add_element`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SortPoint {
    pub position: [f32; 3],
    /// How much farther than `position` the part sorts: Halo 3's and
    /// ODST's object parts a tenth per region (`add_transparent_mesh_part`'s
    /// `region_index × 0.1`, Ares `render_objects.cpp:687`), else 0.
    pub farther: f32,
    /// The record's plane and radius, in the mesh's space, where the game
    /// hands them to `add_element` (Halo 3's and ODST's structure cluster
    /// and instance parts, Ares `render_structure.cpp:483, 586`): the plane
    /// split orders the part against the other transparents of its layer
    /// ([`crate::app::model_preview::next::stages::sort`]). `None` sorts as
    /// a point.
    pub plane: Option<SortPlane>,
}

/// A transparent's sorting plane: `s_positioning`'s `plane` (`n·p − d`)
/// and `radius`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SortPlane {
    pub plane: [f32; 4],
    pub radius: f32,
}

/// One draw range.
#[derive(Debug, Clone)]
pub struct MeshPart {
    pub index_start: u32,
    pub index_count: u32,
    pub material: MaterialId,
    pub kind: PartKind,
    pub sort: Option<SortPoint>,
}

/// A mesh, on the CPU.
#[derive(Debug, Clone)]
pub struct MeshDesc {
    pub layout: VertexLayout,
    pub vertices: Arc<[u8]>,
    pub indices: Arc<[u32]>,
    pub parts: Vec<MeshPart>,
    /// Lightmap UV, per-vertex probe, PRT.
    pub streams: Vec<StreamDesc>,
    pub bounds: Aabb,
}

impl MeshDesc {
    /// The bound streams ([`StreamDesc::step`]), in slot order (slot 1 first),
    /// with their index in [`Self::streams`].
    pub fn bound_streams(&self) -> impl Iterator<Item = (usize, &StreamDesc)> {
        self.streams.iter().enumerate().filter(|(_, s)| s.step.is_some())
    }

    /// The layout id its passes must name: [`layout_id_with`] of its layout
    /// and streams.
    pub fn layout_id(&self) -> VertexLayoutId {
        layout_id_with(&self.layout, &self.streams)
    }

    /// The pipeline's vertex buffers: the layout's (per vertex), then each
    /// bound stream's at its step.
    pub fn buffer_descs(&self) -> Vec<VertexBufferDesc> {
        let mut buffers = vec![self.layout.buffer_desc()];
        buffers.extend(self.bound_streams().filter_map(|(_, s)| s.step.map(|step| s.layout.buffer_desc_stepped(step))));
        buffers
    }

    /// The GPU instances each part draws when a per-instance stream is
    /// bound: the fewest whole elements any such stream holds (`None` with
    /// none bound: one GPU instance per instance record).
    pub fn stream_instances(&self) -> Option<u32> {
        self.bound_streams()
            .filter(|(_, s)| s.step == Some(StreamStep::Instance))
            .map(|(_, s)| {
                let bytes = s.bytes.as_ref().map_or(0, |b| b.len());
                (bytes / s.layout.stride.max(1) as usize) as u32
            })
            .min()
    }
}

/// A scene's mesh.
#[derive(Debug, Clone)]
pub struct MeshEntry {
    pub desc: MeshDesc,
}

impl MeshEntry {
    /// The local bounding sphere instances cull and fade by: the box's.
    /// (The tags' per-instance `world bounding sphere` is the tool's tighter
    /// fit; a box's sphere is never smaller, so it fades a little later.)
    pub fn local_sphere(&self) -> BoundingSphere {
        self.desc.bounds.sphere()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_with_the_same_attributes_share_an_id() {
        let a = VertexLayout::plain();
        let mut b = VertexLayout::plain();
        assert_eq!(a.id(), b.id());
        b.attributes[2].format = VertexFormat::Unorm16x2;
        assert_ne!(a.id(), b.id(), "a different attribute format is a different layout");
        let desc = a.buffer_desc();
        assert_eq!(desc.stride, 32);
        assert_eq!(desc.attributes[2].offset, 24);
        let sum: u32 = a.attributes.iter().map(|x| x.format.size()).sum();
        assert_eq!(sum, a.stride, "the plain layout is packed");
    }

    fn corners_layout() -> VertexLayout {
        let attribute = |location, offset| VertexAttribute { location, format: VertexFormat::Float32x3, offset };
        VertexLayout { stride: 36, attributes: vec![attribute(1, 0), attribute(2, 12), attribute(3, 24)] }
    }

    fn bc_mesh(streams: Vec<StreamDesc>) -> MeshDesc {
        MeshDesc {
            layout: VertexLayout { stride: 12, attributes: vec![VertexAttribute { location: 0, format: VertexFormat::Float32x3, offset: 0 }] },
            vertices: Arc::from(vec![0u8; 36]),
            indices: Arc::from(vec![0u32, 1, 2]),
            parts: Vec::new(),
            streams,
            bounds: Aabb { min: [0.0; 3], max: [1.0; 3] },
        }
    }

    /// A mesh with no bound stream keeps its layout's id and one vertex
    /// buffer (every mesh before streams were bound); a bound per-instance
    /// stream changes the id, adds a per-instance buffer, and counts its
    /// whole elements. Controls: the same stream per vertex is another id;
    /// an unbound stream changes nothing and draws per record.
    #[test]
    fn bound_streams_join_the_layout_id_and_the_buffers() {
        let plain = bc_mesh(Vec::new());
        assert_eq!(plain.layout_id(), plain.layout.id());
        assert_eq!(plain.buffer_descs().len(), 1);
        assert_eq!(plain.stream_instances(), None);
        let unbound = bc_mesh(vec![StreamDesc { kind: Some(StreamKind::Prt), layout: corners_layout(), bytes: Some(Arc::from(vec![0u8; 72])), step: None }]);
        assert_eq!(unbound.layout_id(), plain.layout_id(), "an unbound stream is not read");
        assert_eq!((unbound.buffer_descs().len(), unbound.stream_instances()), (1, None));
        // Two whole elements and a stray byte.
        let instanced = bc_mesh(vec![StreamDesc::per_instance(corners_layout(), Arc::from(vec![0u8; 73]))]);
        assert_ne!(instanced.layout_id(), plain.layout_id());
        assert_eq!(instanced.layout_id(), layout_id_with(&instanced.layout, &[StreamDesc { bytes: None, ..StreamDesc::per_instance(corners_layout(), Arc::from(Vec::new())) }]), "the id needs no bytes");
        let buffers = instanced.buffer_descs();
        assert_eq!(buffers.len(), 2);
        assert_eq!((buffers[0].step, buffers[1].step), (wgpu::VertexStepMode::Vertex, wgpu::VertexStepMode::Instance));
        assert_eq!((buffers[1].stride, buffers[1].attributes.len()), (36, 3));
        assert_eq!(instanced.stream_instances(), Some(2));
        let per_vertex = bc_mesh(vec![StreamDesc { step: Some(StreamStep::Vertex), ..StreamDesc::per_instance(corners_layout(), Arc::from(vec![0u8; 72])) }]);
        assert_ne!(per_vertex.layout_id(), instanced.layout_id(), "the step is part of the id");
        assert_eq!(per_vertex.stream_instances(), None);
    }
}
