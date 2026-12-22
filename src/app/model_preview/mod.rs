//! The model preview: loading a tag's geometry and features, choosing its
//! variant, and drawing it in a depth-tested viewport. Tag mutation and
//! general editor presentation belong elsewhere.

pub(in crate::app) mod animation;
pub(in crate::app) mod campaign_evolved;
mod ce;
mod data;
mod decorators;
mod frame;
pub(in crate::app) mod functions;
pub(in crate::app) mod hud;
pub(in crate::app) mod load;
pub(in crate::app) mod material_editor;
pub(in crate::app) mod panel;
pub(crate) mod pose;
pub(in crate::app) mod prefs;
pub(in crate::app) mod snapshot;
pub(in crate::app) mod state;
mod viewport;
pub(in crate::app) mod next;

// Started by the source loader when a Campaign Evolved install mounts.
pub(in crate::app) use campaign_evolved::prewarm_ce_mesh_sync_index;
pub(in crate::app) use panel::{
    ModelPreviewSectionPart, PreviewPage, SectionKind, draw_model_preview_panel,
    draw_model_preview_section_with_header_wrap, draw_standalone_mesh_preview, preview_panel_title,
    standalone_mesh_preview,
};
#[cfg(test)]
pub(in crate::app) use panel::SETUP_PANEL_PADDING;
#[cfg(test)]
pub(in crate::app) use panel::snapshot_chevron_id;
pub(in crate::app) use state::DEFAULT_MODEL_SETUP_WIDTH;
pub(in crate::app) use state::MAX_MODEL_SETUP_WIDTH;
pub(in crate::app) use state::MIN_MODEL_SETUP_WIDTH;
pub(in crate::app) use state::ModelPreviewState;
pub(in crate::app) use state::ModelPreviewBackground;
pub(in crate::app) use state::ModelShading;
pub(in crate::app) use state::ModelTagPanelTab;
