//! A frame's description: its targets and stages. Owned by B-2.
//!
//! A frame is data: an ordered list of stages, each naming the targets it
//! renders to, what it clears, which drawables it selects (by tag and part
//! kind), the material entry point their passes come from, and the order
//! it draws them in. Reordering the list reorders the frame.

use std::hash::{Hash, Hasher};

use crate::app::model_preview::next::gpu::{DEPTH_FORMAT, PassState, ShaderId, TargetSetId};
use crate::app::model_preview::next::scene::{DrawableTags, EntryName, PartKind};

/// A target a stage reads or writes: one of [`SceneTargets`](crate::app::model_preview::next::gpu::SceneTargets)'
/// three, or one of the frame's own ([`FrameDesc::targets`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetRef {
    Hdr,
    Ldr,
    Depth,
    Frame(u32),
}

impl TargetRef {
    /// The target's number in [`StageKind::Copy`]: 0 HDR, 1 LDR, 2 depth,
    /// then the frame's own from 3.
    pub fn index(self) -> u32 {
        match self {
            Self::Hdr => 0,
            Self::Ldr => 1,
            Self::Depth => 2,
            Self::Frame(i) => 3 + i,
        }
    }

    pub fn from_index(index: u32) -> Self {
        match index {
            0 => Self::Hdr,
            1 => Self::Ldr,
            2 => Self::Depth,
            i => Self::Frame(i - 3),
        }
    }
}

/// A target the frame makes for itself, the size of the scene targets.
#[derive(Debug, Clone)]
pub struct TargetDesc {
    pub name: &'static str,
    pub format: wgpu::TextureFormat,
}

impl Default for TargetDesc {
    fn default() -> Self {
        Self { name: "frame target", format: wgpu::TextureFormat::Rgba16Float }
    }
}

/// The formats every [`TargetRef`] has in one frame.
#[derive(Debug, Clone)]
pub struct TargetFormats {
    pub hdr: wgpu::TextureFormat,
    pub ldr: wgpu::TextureFormat,
    pub depth: wgpu::TextureFormat,
    pub frame: Vec<wgpu::TextureFormat>,
}

impl TargetFormats {
    /// The scene targets' formats (`SceneTargets`: `Rgba16Float`,
    /// `Rgba8Unorm`, [`DEPTH_FORMAT`]) and `frame`'s own.
    pub fn scene(frame: &FrameDesc) -> Self {
        Self {
            hdr: wgpu::TextureFormat::Rgba16Float,
            ldr: wgpu::TextureFormat::Rgba8Unorm,
            depth: DEPTH_FORMAT,
            frame: frame.targets.iter().map(|t| t.format).collect(),
        }
    }

    pub fn of(&self, target: TargetRef) -> Option<wgpu::TextureFormat> {
        match target {
            TargetRef::Hdr => Some(self.hdr),
            TargetRef::Ldr => Some(self.ldr),
            TargetRef::Depth => Some(self.depth),
            TargetRef::Frame(i) => self.frame.get(i as usize).copied(),
        }
    }
}

/// The targets one stage renders to, and those it reads (a full-screen
/// stage's inputs, bound as textures 0, 1, ... in its group 0).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetSet {
    pub color: Vec<TargetRef>,
    pub depth: Option<TargetRef>,
    pub inputs: Vec<TargetRef>,
}

impl TargetSet {
    /// The colour and depth formats, as a pipeline sees them.
    pub fn formats(&self, formats: &TargetFormats) -> (Vec<Option<wgpu::TextureFormat>>, Option<wgpu::TextureFormat>) {
        (self.color.iter().map(|t| formats.of(*t)).collect(), self.depth.and_then(|t| formats.of(t)))
    }

    /// The id of the set's formats: sets with the same formats share
    /// pipelines.
    pub fn id(&self, formats: &TargetFormats) -> TargetSetId {
        let mut hasher = std::hash::DefaultHasher::new();
        self.formats(formats).hash(&mut hasher);
        TargetSetId(hasher.finish() as u32)
    }
}

/// What a stage clears its targets to; `None` keeps what is there.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ClearValues {
    pub color: Option<[f64; 4]>,
    pub depth: Option<f32>,
    pub stencil: Option<u32>,
}

/// Which parts a stage draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PassFilter {
    #[default]
    All,
    Opaque,
    Transparent,
}

impl PassFilter {
    pub fn admits(self, kind: PartKind) -> bool {
        match self {
            Self::All => true,
            Self::Opaque => kind == PartKind::Opaque,
            Self::Transparent => kind == PartKind::Transparent,
        }
    }
}

/// What a stage draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Select {
    pub tags: DrawableTags,
    pub pass: PassFilter,
}

/// What a stage does.
#[derive(Debug, Clone)]
pub enum StageKind {
    /// Draw the selected parts with their materials' passes for the entry.
    Draw,
    /// One full-screen triangle with this fragment shader, reading the
    /// target set's inputs.
    FullScreen(ShaderId),
    /// Copy target `from` to `to` ([`TargetRef::index`] numbers).
    Copy { from: u32, to: u32 },
    /// Only clear.
    Clear,
}

/// The order a stage draws in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawOrder {
    /// Grouped by pipeline, material and mesh: fewest state changes.
    StateSorted,
    /// Sort layer, then far to near (`stages/sort.rs`).
    BackToFront,
    /// Near to far, for a depth prepass.
    FrontToBack,
}

/// One stage.
#[derive(Debug, Clone)]
pub struct StageDesc {
    pub name: &'static str,
    pub kind: StageKind,
    pub targets: TargetSet,
    pub clear: Option<ClearValues>,
    pub select: Select,
    pub entry: EntryName,
    pub order: DrawOrder,
    /// State that replaces every pass's own (a wireframe, a prepass).
    pub state_override: Option<PassState>,
}

/// A frame: its targets and stages, in order.
#[derive(Debug, Clone, Default)]
pub struct FrameDesc {
    pub targets: Vec<TargetDesc>,
    pub stages: Vec<StageDesc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_numbers_round_trip_and_sets_hash_by_format() {
        for target in [TargetRef::Hdr, TargetRef::Ldr, TargetRef::Depth, TargetRef::Frame(4)] {
            assert_eq!(TargetRef::from_index(target.index()), target);
        }
        let frame = FrameDesc {
            targets: vec![TargetDesc { name: "extra", format: wgpu::TextureFormat::Rgba16Float }],
            stages: Vec::new(),
        };
        let formats = TargetFormats::scene(&frame);
        let hdr = TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() };
        let extra = TargetSet { color: vec![TargetRef::Frame(0)], ..hdr.clone() };
        let ldr = TargetSet { color: vec![TargetRef::Ldr], ..hdr.clone() };
        assert_eq!(hdr.id(&formats), extra.id(&formats), "the same formats share pipelines");
        assert_ne!(hdr.id(&formats), ldr.id(&formats));
        let no_depth = TargetSet { depth: None, ..hdr.clone() };
        assert_ne!(hdr.id(&formats), no_depth.id(&formats));
        assert!(PassFilter::Opaque.admits(PartKind::Opaque) && !PassFilter::Opaque.admits(PartKind::Transparent));
    }
}
