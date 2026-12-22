//! The HUD Preview: a HUD definition drawn as the game draws it, with the
//! kit's own HUD shaders and bitmaps. The engine reads, lays out and draws
//! it (`interface::chud` in blam-sim and blam-render); this is the tab
//! around it: its screen, its sidebar and Edit mode.
//!
//! A weapon, vehicle or biped page shows the HUDs it references the same
//! way, beside its Model Preview.

mod drag;
mod gpu;
mod panel;

pub(in crate::app::model_preview) use gpu::{HudViewLifecycle, HudViews};
#[cfg(test)]
pub(in crate::app) use gpu::hud_callback_key;
pub(in crate::app) use blam_sim::interface::chud::chud_definitions::{FieldsAt, PlacementWrite};
pub(in crate::app) use blam_sim::interface::chud::chud_sources::{may_reference_huds, tag_path_key};
pub(in crate::app) use panel::{
    HudDetailsTarget, HudPlacementEdit, HudPreviewState, draw_hud_preview, draw_object_hud_preview, has_hud_preview, has_object_huds,
};
