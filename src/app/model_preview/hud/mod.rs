//! The HUD Preview: a `chud_definition` drawn as the game draws it, with the
//! kit's own HUD shaders and bitmaps, placed by its widgets' anchors and
//! scaled and bent to the screen as `chud_globals_definition` says.
//!
//! Halo 3, ODST and Reach share this HUD system; Reach's layout differs in
//! enum order and adds templates and blend modes. Only Reach is read so far.

mod gl;
pub(crate) mod layout;
mod panel;
pub(crate) mod read;
pub(crate) mod scene;
#[cfg(test)]
mod tests;

pub(in crate::app) use panel::{HudPreviewState, draw_hud_preview, has_hud_preview};
