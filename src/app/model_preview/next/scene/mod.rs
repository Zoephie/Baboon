//! What a frame draws: meshes, their instances, objects, materials and
//! constant sets, as plain data. Owned by B-2.

pub mod constants;
pub mod cull;
pub mod instance;
pub mod material;
pub mod mesh;
pub mod object;

#[allow(unused_imports)]
use blam_sim::math::bounds::Aabb;
pub use constants::ConstantSets;
pub use cull::{VisibilityRegionView, VisibleSet, cull};
pub use instance::{DrawableTags, FadeRange, Instance, InstanceLighting, PickId};
pub use material::{DrawContext, EntryName, MaterialEntry, MaterialId, MaterialPasses, PassRef, StorageData, VertexKind};
pub use mesh::{MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, SortPlane, SortPoint, StreamDesc, StreamStep, VertexLayout};
pub use object::{ObjectInstance, RegionMask};

/// A frame's whole scene.
#[derive(Default)]
pub struct Scene {
    pub meshes: Vec<MeshEntry>,
    pub instances: Vec<Instance>,
    pub objects: Vec<ObjectInstance>,
    pub materials: Vec<MaterialEntry>,
    pub constants: ConstantSets,
    pub bounds: Aabb,
    /// The instances that move with the clock, by index: each frame's
    /// record takes the motion's transform at the view's time in place of
    /// the instance's own, and an instance whose motion has none then is not
    /// drawn (PROJ: a projectile's lens flare). Empty for most scenes.
    pub moving: std::collections::HashMap<u32, std::sync::Arc<dyn InstanceMotion>>,
}

/// Where an instance that moves with the clock is ([`Scene::moving`]).
pub trait InstanceMotion: Send + Sync {
    /// Its transform at `time` (the scene's view time), or none while it
    /// is not there.
    fn transform_at(&self, time: f32) -> Option<[f32; 12]>;
}

impl Scene {
    /// Instance `index` as it stands this frame: a moving one
    /// ([`Self::moving`]) with the transform its motion gives now, else
    /// itself; none for one missing, or whose motion has it nowhere now.
    /// What per-draw code reads instead of the instance's own transform.
    pub fn instance_now(&self, index: u32) -> Option<std::borrow::Cow<'_, Instance>> {
        let instance = self.instances.get(index as usize)?;
        match self.moving.get(&index) {
            Some(motion) => Some(std::borrow::Cow::Owned(Instance { transform: motion.transform_at(self.constants.view.time)?, ..instance.clone() })),
            None => Some(std::borrow::Cow::Borrowed(instance)),
        }
    }

    /// Instance `index`'s transform this frame: its motion's at the view's
    /// time where it moves ([`Self::moving`]), else its own; none for one
    /// missing, or whose motion has it nowhere now.
    pub fn placed(&self, index: u32) -> Option<[f32; 12]> {
        let instance = self.instances.get(index as usize)?;
        match self.moving.get(&index) {
            Some(motion) => motion.transform_at(self.constants.view.time),
            None => Some(instance.transform),
        }
    }
}
