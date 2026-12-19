//! The HUD Preview: a `chud_definition` drawn as the game draws it, with the
//! kit's own HUD shaders and bitmaps, placed by its widgets' anchors and
//! scaled and bent to the screen as `chud_globals_definition` says.
//!
//! Halo 3, ODST and Reach share this HUD system; Reach's layout differs in
//! enum order and adds templates and blend modes. Halo 2's
//! `new_hud_definition` is read into the same shape (`read_h2`).
//!
//! A weapon, vehicle or biped page shows the HUDs it references the same
//! way, beside its Model Preview.

mod drag;
mod gpu;
mod pass;
pub(crate) mod layout;
mod panel;
pub(crate) mod read;
pub(crate) mod read_ce;
pub(crate) mod read_h2;
pub(crate) mod scene;
mod sources;
mod text;
#[cfg(test)]
mod tests;

pub(in crate::app) use panel::{
    HudDetailsTarget, HudPlacementEdit, HudPreviewState, draw_hud_preview, draw_object_hud_preview, has_hud_preview, has_object_huds,
};
pub(in crate::app) use read::{FieldsAt, PlacementWrite};
pub(in crate::app) use sources::{may_reference_huds, tag_path_key};
