//! Objects: a model with pose, regions, colours, functions and lighting.
//! Owned by B-2.

use super::instance::PickId;

/// A model in the mesh cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModelId(pub u32);

/// An animation pose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PoseId(pub u32);

/// An object's index in [`Scene::objects`](super::Scene::objects).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObjectId(pub u32);

/// Which regions and permutations draw. Fields: B-2.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegionMask {}

/// An object's function values. Fields: B-2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FunctionSlot(pub u32);

/// How an object is lit. Variants: B-2.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ObjectLighting {
    #[default]
    None,
}

/// One placed object.
#[derive(Debug, Clone)]
pub struct ObjectInstance {
    pub model: ModelId,
    pub transform: [f32; 12],
    pub pose: Option<PoseId>,
    pub regions: RegionMask,
    pub change_colors: [[f32; 3]; 4],
    pub functions: FunctionSlot,
    pub lighting: ObjectLighting,
    pub attachments: Vec<ObjectId>,
    pub pick: PickId,
}
