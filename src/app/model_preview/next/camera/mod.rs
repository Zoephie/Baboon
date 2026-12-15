//! The panel's cameras: Sapien's per-game field of view and the camera
//! bookmarks, and the orbit the object view's tests frame. The flying
//! camera, the orbiting camera and the view they give a frame are the
//! engine's (`blam_sim::camera`, `blam_sim::render::render_view`).

pub mod game_fov;
pub mod bookmarks;
pub mod orbit;
