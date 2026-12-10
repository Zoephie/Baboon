//! The constant sets shaders read: view, per BSP, cluster, instance and
//! object. Owned by B-2.

/// Fields: B-2.
#[derive(Debug, Clone, Default)]
pub struct ViewConstants {}

/// Fields: B-2.
#[derive(Debug, Clone, Default)]
pub struct BspConstants {}

/// Fields: B-2.
#[derive(Debug, Clone, Default)]
pub struct ClusterConstants {}

/// Fields: B-2.
#[derive(Debug, Clone, Default)]
pub struct InstanceConstants {}

/// Fields: B-2.
#[derive(Debug, Clone, Default)]
pub struct ObjectConstants {}

/// Every constant set of a scene.
#[derive(Debug, Clone, Default)]
pub struct ConstantSets {
    pub view: ViewConstants,
    pub bsps: Vec<BspConstants>,
    pub clusters: Vec<ClusterConstants>,
    pub instances: Vec<InstanceConstants>,
    pub objects: Vec<ObjectConstants>,
}
