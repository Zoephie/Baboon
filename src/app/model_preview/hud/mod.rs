//! The HUD Preview: a `chud_definition` drawn as the game draws it, with the
//! kit's own HUD shaders and bitmaps, placed by its widgets' anchors and
//! scaled and bent to the screen as `chud_globals_definition` says.
//!
//! Halo 3, ODST and Reach share this HUD system; Reach's layout differs in
//! enum order and adds templates and blend modes.

pub(crate) mod layout;
pub(crate) mod read;
#[cfg(test)]
mod tests;
