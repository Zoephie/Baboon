//! The HUD Preview: a `chud_definition` drawn as the game draws it, with the
//! kit's own HUD shaders and bitmaps, placed by its widgets' anchors and
//! scaled and bent to the screen as `chud_globals_definition` says.
//!
//! Halo 3, ODST and Reach share this HUD system; Reach's layout differs in
//! enum order and adds templates and blend modes. Halo 2's
//! `new_hud_definition` is read into the same shape.
//!
//! A weapon, vehicle or biped page shows the HUDs it references the same
//! way, beside its Model Preview.
//!
//! The reading, layout, scene building, drawing and fonts live in the
//! `blam-tags` engine (`blam_sim::interface::chud`,
//! `blam_render::interface::chud`, `blam_sim::text`). This module is the
//! host: the panel and its editing, with [`layout`] and [`sources`] keeping
//! the preview's own helpers that have no engine counterpart.

mod drag;
pub(crate) mod layout;
mod panel;
mod sources;

pub(in crate::app) use panel::{
    HudDetailsTarget, HudPlacementEdit, HudPreviewState, draw_hud_preview, draw_object_hud_preview, has_hud_preview, has_object_huds,
};
pub(in crate::app) use blam_sim::interface::chud::chud_definitions::{FieldsAt, PlacementWrite};
pub(in crate::app) use blam_sim::interface::chud::chud_sources::{may_reference_huds, tag_path_key};
