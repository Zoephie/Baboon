//! The memory budget: unreferenced textures and meshes are evicted least
//! recently used first. Owned by B-2.

/// The budget, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Budget {
    pub limit_bytes: u64,
}
