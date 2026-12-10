//! Meshes: vertex bytes in a layout, indices, parts and extra streams.
//! Owned by B-2.

use std::sync::Arc;

use super::bounds::Aabb;
use super::material::MaterialId;

/// A mesh's index in [`Scene::meshes`](super::Scene::meshes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MeshId(pub u32);

/// A vertex layout. Fields: B-2.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct VertexLayout {}

/// An extra vertex stream: lightmap UV, per-vertex probe, PRT. Fields: B-2.
#[derive(Debug, Clone, Default)]
pub struct StreamDesc {}

/// What a part draws as. Variants: B-2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PartKind {
    #[default]
    Opaque,
    Transparent,
}

/// A part's sorting point, for transparents. Fields: B-2.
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

/// A scene's mesh. Fields beyond these: B-2.
#[derive(Debug, Clone)]
pub struct MeshEntry {
    pub desc: MeshDesc,
}
