//! What a frame draws: meshes, their instances, objects, materials and
//! constant sets, as plain data. Owned by B-2.

pub mod bounds;
pub mod constants;
pub mod cull;
pub mod instance;
pub mod material;
pub mod mesh;
pub mod object;

pub use bounds::Aabb;
pub use constants::{BspConstants, ClusterConstants, ConstantSets, InstanceConstants, ObjectConstants, ViewConstants};
pub use cull::{VisibilityRegionView, VisibleSet, cull};
pub use instance::{DrawableTags, FadeRange, Instance, InstanceLighting, PickId};
pub use material::{DrawContext, EntryName, MaterialEntry, MaterialId, MaterialPasses, PassRef, StorageData, VertexKind};
pub use mesh::{MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, SortPlane, SortPoint, StreamDesc, StreamStep, VertexLayout};
pub use object::{FunctionSlot, ModelId, ObjectId, ObjectInstance, ObjectLighting, PoseId, RegionMask};

/// A frame's whole scene.
#[derive(Default)]
pub struct Scene {
    pub meshes: Vec<MeshEntry>,
    pub instances: Vec<Instance>,
    pub objects: Vec<ObjectInstance>,
    pub materials: Vec<MaterialEntry>,
    pub constants: ConstantSets,
    pub bounds: Aabb,
}
