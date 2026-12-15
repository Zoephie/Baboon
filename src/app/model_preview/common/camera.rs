//! The preview's camera is the engine's orbiting camera
//! (`blam_sim::camera::orbiting_camera`), named here as the preview's code
//! names it; the panel's egui half (framing it from the panel's state,
//! points on screen, the line under the pointer) is `viewport::camera`.

pub(in crate::app::model_preview) use blam_sim::camera::orbiting_camera::{
    MAX_ORBIT_SCALE as MAX_PREVIEW_SCALE, OrbitProjection as ModelGpuCamera, PERSPECTIVE_FOV_Y,
    PERSPECTIVE_NEAR_FRACTION, camera_light, eye_position, min_orbit_scale as min_preview_scale,
    model_center as preview_center, model_center_radius as preview_center_radius, rotate_view_vector,
    unrotate_view_vector,
};
pub(in crate::app::model_preview) use blam_sim::render::render_view::{clip_position, sprite_pixels};

/// Polygon offset units in one whole of window depth, on a 24 bit buffer.
pub(in crate::app::model_preview) const DEPTH_UNITS: f32 = (1 << 24) as f32;
