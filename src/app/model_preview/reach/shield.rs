//! Reach's shield impact: the model's `shield_impact` settings. The settings
//! and constants it shares with Halo 4 are in `gen3::shield`.

use crate::app::model_preview::load::TagReader;
use std::sync::Arc;

use blam_tags::TagFile;

use crate::app::model_preview::gen3::shield::{ShieldSettings, shield_impact_path};

/// A model's shield impact: the settings that pick between explicit shaders
/// 61 (`shield_impact`) and 119 (`shield_impact_procedural_uv`), which the
/// wgpu draw translates (`next::games::reach::object_shield`).
#[derive(Debug)]
pub(crate) struct ReachShield {
    pub(crate) settings: ShieldSettings,
}

/// The model's shield, if it has one.
pub(crate) fn read_reach_shield(reader: &TagReader, model: &TagFile) -> Option<Arc<ReachShield>> {
    read_reach_shield_at(reader, &shield_impact_path(model)?)
}

/// The `shield_impact` at `path` (an effect's `shit` part names one).
pub(crate) fn read_reach_shield_at(reader: &TagReader, path: &str) -> Option<Arc<ReachShield>> {
    let settings = ShieldSettings::read(reader, path)?;
    Some(Arc::new(ReachShield { settings }))
}
