//! The constant sets shaders read: view, per BSP, cluster, instance and
//! object. The executor writes the view's and the per-draw header itself
//! (`stages/executor.rs`); these are the scene's own values, which game
//! passes read in Phase 2. The plain frame reads only the view's exposure.
//! Owned by B-2.

/// Per view.
#[derive(Debug, Clone)]
pub struct ViewConstants {
    /// Exposure the sRGB encode multiplies by.
    pub exposure: f32,
    /// Seconds, for animated passes.
    pub time: f32,
}

impl Default for ViewConstants {
    fn default() -> Self {
        Self { exposure: 1.0, time: 0.0 }
    }
}

/// Per BSP.
#[derive(Debug, Clone, Default)]
pub struct BspConstants {
    /// RGBA.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub tint: [f32; 4],
}

/// Per cluster.
#[derive(Debug, Clone, Default)]
pub struct ClusterConstants {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub cluster: (u8, u16),
    #[allow(dead_code)]
    pub tint: [f32; 4],
}

/// Per instance.
#[derive(Debug, Clone, Default)]
pub struct InstanceConstants {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub tint: [f32; 4],
}

/// Per object.
#[derive(Debug, Clone, Default)]
pub struct ObjectConstants {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub change_colors: [[f32; 4]; 4],
    #[allow(dead_code)]
    pub tint: [f32; 4],
}

/// Every constant set of a scene.
#[derive(Debug, Clone, Default)]
pub struct ConstantSets {
    pub view: ViewConstants,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub bsps: Vec<BspConstants>,
    #[allow(dead_code)]
    pub clusters: Vec<ClusterConstants>,
    #[allow(dead_code)]
    pub instances: Vec<InstanceConstants>,
    #[allow(dead_code)]
    pub objects: Vec<ObjectConstants>,
}
