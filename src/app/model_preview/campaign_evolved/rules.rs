//! Halo: Campaign Evolved's load rules.

use crate::app::model_preview::load::GameRules;

/// A Campaign Evolved model previews through its Unreal meshes, with none of
/// the later games' readers.
pub(in crate::app::model_preview) const RULES: GameRules = GameRules::DEFAULT;
