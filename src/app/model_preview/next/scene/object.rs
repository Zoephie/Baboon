//! Objects: a model with pose, regions, colours, functions, lighting and
//! attachments. Owned by B-2.
//!
//! Phase 1 draws no object directly: a scene builder places an object's
//! meshes as [`Instance`](super::Instance)s tagged `OBJECT` (with the
//! object's [`PickId`]). Objects are culled here all the same, so the
//! object half of a level is ready for Phase 2's posed draw.

use blam_sim::math::bounds::BoundingSphere;
use super::instance::{FadeRange, PickId};

/// A model in the mesh cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModelId(pub u32);

/// An animation pose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PoseId(pub u32);

/// An object's index in [`Scene::objects`](super::Scene::objects).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObjectId(pub u32);

/// Which permutation each region draws (`None`: the region draws nothing),
/// by the render model's region index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegionMask {
    pub permutations: Vec<Option<u16>>,
}

/// Where an object's function values sit in the scene's function table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FunctionSlot(pub u32);

/// How an object is lit.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ObjectLighting {
    #[default]
    None,
    /// A sampled light probe, by index in the scene's probe table.
    Probe(u32),
}

/// One placed object.
#[derive(Debug, Clone)]
pub struct ObjectInstance {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub model: ModelId,
    pub transform: [f32; 12],
    #[allow(dead_code)]
    pub pose: Option<PoseId>,
    #[allow(dead_code)]
    pub regions: RegionMask,
    #[allow(dead_code)]
    pub change_colors: [[f32; 3]; 4],
    #[allow(dead_code)]
    pub functions: FunctionSlot,
    #[allow(dead_code)]
    pub lighting: ObjectLighting,
    pub attachments: Vec<ObjectId>,
    pub pick: PickId,
    /// The object's bounding sphere, world space.
    pub sphere: BoundingSphere,
    /// Its model's fade. An attachment fades by its ultimate parent's
    /// (2-h3-placed §11).
    pub fade: FadeRange,
}
