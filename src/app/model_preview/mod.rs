//! The model preview: loading a tag's geometry and features, choosing its
//! variant, and drawing it in a depth-tested viewport. Tag mutation and
//! general editor presentation belong elsewhere.

pub(in crate::app) mod animation;
#[cfg(test)]
mod antennas;
pub(in crate::app) mod campaign_evolved;
mod ce;
pub(crate) mod cloth;
mod common;
mod data;
mod decorators;
pub(in crate::app) mod dx9;
#[cfg(test)]
mod effects;
mod frame;
pub(in crate::app) mod functions;
#[cfg(test)]
mod gates;
pub(crate) mod gen3;
pub(in crate::app) mod h2;
pub(crate) mod h3;
pub(crate) mod h4;
#[cfg(test)]
mod harness;
pub(in crate::app) mod load;
pub(in crate::app) mod materials;
pub(in crate::app) mod material_editor;
mod panel;
pub(crate) mod particles;
pub(crate) mod pose;
mod reach;
mod selection;
pub(in crate::app) mod snapshot;
pub(in crate::app) mod state;
#[cfg(test)]
mod tests;
mod viewport;
pub(in crate::app) mod weapons;
pub(in crate::app) mod next;

// Re-exported up to `crate::app` for the animation worker's messages.
#[allow(unused_imports)]
use blam_sim::animations::animation_pose::DecodedAnimationPose;
#[allow(unused_imports)]
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
// Re-exported for the Model Library (`model_browser`), whose worker rasterizes
// the same geometry with the same flat palette into grid thumbnails.
pub(in crate::app) use load::build_render_preview;
// Carried by the overlay worker's message, which `crate::app::shell` defines.
pub(in crate::app) use load::MergedOverlays;
// Started by the source loader when a Campaign Evolved install mounts.
pub(in crate::app) use campaign_evolved::prewarm_ce_mesh_sync_index;
pub(in crate::app) use blam_render::render::render_debug::material_color;
pub(in crate::app) use panel::{
    ModelPreviewSectionPart, PreviewedTag, SectionKind, draw_model_preview_panel,
    draw_model_preview_section_with_header_wrap, draw_standalone_mesh_preview, preview_panel_title,
    standalone_mesh_preview,
};
#[cfg(test)]
pub(in crate::app) use panel::SETUP_PANEL_PADDING;
#[cfg(test)]
pub(in crate::app) use panel::snapshot_chevron_id;
pub(in crate::app) use data::ModelPreviewData;
pub(in crate::app) use blam_sim::models::models::RenderModelLayer;
pub(in crate::app) use blam_sim::models::models::LoadedRenderModel;
pub(in crate::app) use blam_sim::models::models::RenderModelBatch;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
pub(in crate::app) use blam_sim::models::models::RenderModelVertex;
pub(in crate::app) use blam_render::render_methods::render_method_submit::ResolvedMaterial;
pub(in crate::app) use state::DEFAULT_MODEL_SETUP_WIDTH;
pub(in crate::app) use state::MAX_MODEL_SETUP_WIDTH;
pub(in crate::app) use state::MIN_MODEL_SETUP_WIDTH;
pub(in crate::app) use state::ModelPreviewState;
pub(in crate::app) use state::ModelPreviewBackground;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::ModelRegionSelection;
pub(in crate::app) use state::ModelShading;
pub(in crate::app) use state::ModelTagPanelTab;
