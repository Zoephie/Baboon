//! The previews on the engine's renderer (`blam_render`): what the app adds to
//! it.
//!
//! - [`host`]: the renderer inside egui, the views, and the page of a
//!   scenario.
//! - [`camera`]: the camera of a view, and Sapien's camera bookmarks.
//! - [`level`]: what the pointer is on in a level's picture.
//! - [`editor`]: selecting, moving and changing what stands in a level.
//! - [`overlay`]: what is drawn over a level's picture.

pub mod camera;
pub mod editor;
pub mod host;
pub mod level;
pub mod overlay;
