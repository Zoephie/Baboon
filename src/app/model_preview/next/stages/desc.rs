//! A frame's description: its targets and stages. Owned by B-2.

use crate::app::model_preview::next::gpu::{PassState, ShaderId};
use crate::app::model_preview::next::scene::{DrawableTags, EntryName};

/// A target a frame renders to. Fields: B-2.
#[derive(Debug, Clone, Default)]
pub struct TargetDesc {}

/// The targets one stage renders to. Fields: B-2.
#[derive(Debug, Clone, Default)]
pub struct TargetSet {}

/// What a stage clears its targets to. Fields: B-2.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ClearValues {}

/// Which passes a stage draws. Variants: B-2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PassFilter {
    #[default]
    All,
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
    Draw,
    FullScreen(ShaderId),
    Copy { from: u32, to: u32 },
    Clear,
}

/// The order a stage draws in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawOrder {
    StateSorted,
    BackToFront,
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
    pub state_override: Option<PassState>,
}

/// A frame: its targets and stages, in order.
#[derive(Debug, Clone, Default)]
pub struct FrameDesc {
    pub targets: Vec<TargetDesc>,
    pub stages: Vec<StageDesc>,
}
