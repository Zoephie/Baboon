//! Cameras and the view they give a frame. Owned by B-2.

pub mod free;
pub mod game_fov;
pub mod bookmarks;
pub mod orbit;
pub mod projection;

pub use free::FreeCamera;
pub use projection::{View, reversed_infinite_projection};
