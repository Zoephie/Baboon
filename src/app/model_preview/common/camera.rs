//! The preview's camera is the engine's orbiting camera
//! (`blam_sim::camera::orbiting_camera`), named here as the preview's code
//! names it; the panel's egui half (framing it from the panel's state,
//! points on screen, the line under the pointer) is `viewport::camera`.

pub(in crate::app::model_preview) use blam_sim::camera::orbiting_camera::{
    MAX_ORBIT_SCALE as MAX_PREVIEW_SCALE, OrbitProjection as ModelGpuCamera,
    PERSPECTIVE_NEAR_FRACTION, min_orbit_scale as min_preview_scale,
    model_center as preview_center, model_center_radius as preview_center_radius,
    unrotate_view_vector,
};
#[cfg(test)]
pub(in crate::app::model_preview) use blam_sim::camera::orbiting_camera::PERSPECTIVE_FOV_Y;
