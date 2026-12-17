//! Halo: Campaign Evolved's Unreal models in the preview. ("ce" in these
//! names is Campaign Evolved, not the classic Halo CE in `ce/`.) Finding a
//! `.model`'s meshes through its mesh synchronization assets and MetaHuman
//! heads is blam-tags' (`iostore::world`); the load and the Chimp JMS export
//! are blam-sim's (`models::models_campaign_evolved`). The preview keeps its
//! load settings, the mount's index prewarm and the wrapper into its data.

use crate::core::source::MountedContainer;

mod export;
pub(in crate::app) use export::*;
pub(in crate::app::model_preview) mod rules;
mod settings;
pub(in crate::app::model_preview) use settings::VIEW_SETTINGS;
pub(in crate::app) use settings::{CampaignEvolvedLoad, CampaignEvolvedState};
#[cfg(test)]
mod tests;

/// Build a Campaign Evolved container set's mesh-sync index in the background
/// as soon as it is mounted.
///
/// Building it scans every package header in the install, about five
/// seconds. Built here, the first preview finds it ready (or waits on this
/// build rather than starting its own).
pub(in crate::app) fn prewarm_ce_mesh_sync_index(containers: Vec<MountedContainer>) {
    use blam_tags::iostore::world::mesh_sync_index::{cev_mesh_sync_index, cev_path_index};
    crate::app::shell::spawn_background("Campaign Evolved mesh index prewarm", move || {
        cev_path_index(&containers);
        cev_mesh_sync_index(&containers);
    });
}
