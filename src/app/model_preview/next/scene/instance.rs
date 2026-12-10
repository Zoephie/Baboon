//! Instances of meshes: structure, instanced geometry, sky, decals, water,
//! decorators. Owned by B-2.

use super::mesh::MeshId;

/// What picking names. Encoding: B-2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PickId(pub u32);

/// What kind of drawable an instance is, for stage selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DrawableTags(pub u32);

impl DrawableTags {
    pub const STRUCTURE: DrawableTags = DrawableTags(1 << 0);
    pub const INSTANCE: DrawableTags = DrawableTags(1 << 1);
    pub const SKY: DrawableTags = DrawableTags(1 << 2);
    pub const OBJECT: DrawableTags = DrawableTags(1 << 3);
    pub const DECAL: DrawableTags = DrawableTags(1 << 4);
    pub const WATER: DrawableTags = DrawableTags(1 << 5);
    pub const DECORATOR: DrawableTags = DrawableTags(1 << 6);

    pub const fn union(self, other: DrawableTags) -> DrawableTags {
        DrawableTags(self.0 | other.0)
    }

    pub const fn intersects(self, other: DrawableTags) -> bool {
        self.0 & other.0 != 0
    }
}

/// How an instance is lit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InstanceLighting {
    #[default]
    None,
    PerPixel { bsp: u8 },
    PerVertex { bsp: u8, offset: u32 },
    Probe(u32),
    Prt,
}

/// Where an instance fades, in projected pixels. Fields: B-2.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FadeRange {
    pub start_px: f32,
    pub end_px: f32,
}

/// One placed mesh.
#[derive(Debug, Clone)]
pub struct Instance {
    pub mesh: MeshId,
    /// A 4x3 matrix, column major.
    pub transform: [f32; 12],
    pub lighting: InstanceLighting,
    pub cubemap: Option<u16>,
    pub fade: FadeRange,
    /// BSP and cluster.
    pub cluster: Option<(u8, u16)>,
    pub tags: DrawableTags,
    pub pick: PickId,
}
