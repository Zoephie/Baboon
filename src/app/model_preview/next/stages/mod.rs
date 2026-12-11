//! Frames as data: stages that select drawables by tag and pass, and the
//! executor that runs them. `plain` is Phase 1's frame, which needs no game
//! shader. Owned by B-2.

pub mod desc;
pub mod executor;
pub mod overlay;
pub mod plain;
pub mod plain_object;
pub mod sort;

pub use desc::{ClearValues, DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, StageView, TargetDesc, TargetRef, TargetSet};
pub use executor::{FrameStats, run_frame};
