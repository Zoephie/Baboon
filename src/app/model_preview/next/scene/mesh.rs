//! Meshes: vertex bytes in a layout, indices, parts and extra streams.
//! A mesh is one definition, uploaded once however many instances place it
//! (Reach m50: 29,482 instances of 3,497 definitions, 02-kit-census §3).
//! Owned by B-2.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use super::bounds::{Aabb, BoundingSphere};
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
    Snorm16x2,
    Snorm16x4,
    Unorm16x2,
    Unorm16x4,
    Uint8x4,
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
            Self::Snorm16x2 => wgpu::VertexFormat::Snorm16x2,
            Self::Snorm16x4 => wgpu::VertexFormat::Snorm16x4,
            Self::Unorm16x2 => wgpu::VertexFormat::Unorm16x2,
            Self::Unorm16x4 => wgpu::VertexFormat::Unorm16x4,
            Self::Uint8x4 => wgpu::VertexFormat::Uint8x4,
            Self::Uint16x4 => wgpu::VertexFormat::Uint16x4,
            Self::Uint32 => wgpu::VertexFormat::Uint32,
        }
    }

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
        VertexBufferDesc {
            stride: u64::from(self.stride),
            step: wgpu::VertexStepMode::Vertex,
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
    LightmapUv,
    PerVertexProbe,
    Prt,
}

/// An extra vertex stream: lightmap UV, per-vertex probe, PRT, in its own
/// buffer beside the mesh's vertices.
#[derive(Debug, Clone, Default)]
pub struct StreamDesc {
    pub kind: Option<StreamKind>,
    pub layout: VertexLayout,
    pub bytes: Option<Arc<[u8]>>,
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
/// to `c_transparency_renderer::add_element`. (The record's plane and
/// radius feed only the plane split, which is not ported.)
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SortPoint {
    pub position: [f32; 3],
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
}
