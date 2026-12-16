//! Reach's objects lit with no level around them, as a frame's passes read
//! them. Reach lights by a dual vMF (two lobes, a lookup table across them)
//! and one analytical light, where Halo 3 lit by nine spherical harmonics,
//! and its final composite has no tone curve: the frame is encoded by a
//! square root. The default sample's lighting and shadow are the engine's
//! (`blam_sim::render::render_objects_static_lighting_reach`).

use crate::app::model_preview::common::camera::camera_light;
use crate::app::model_preview::frame::ModelGpuFrame;
use blam_sim::render::render_exposure::stops_alt_exposure;
use blam_sim::render::render_exposure::stops_exposure;
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_sim::render::render_objects_static_lighting_reach::{
    ReachObjectLighting, light_heading, reach_default_object_lighting, reach_shadow_direction_at,
};

/// The frame's shadow direction, from the light toward the object.
pub(in crate::app::model_preview) fn reach_shadow_direction(frame: &ModelGpuFrame) -> [f32; 3] {
    if !frame.light_follows_camera {
        return reach_shadow_direction_at(0.0);
    }
    let [x, y, _] = camera_light(frame.camera.yaw, frame.camera.pitch);
    reach_shadow_direction_at(y.atan2(x) - light_heading())
}

/// The lighting for this frame: the game's, or turned to come from over the
/// viewer's shoulder when the light follows the camera.
pub(in crate::app::model_preview) fn reach_frame_lighting(
    frame: &ModelGpuFrame,
) -> ReachObjectLighting {
    if !frame.light_follows_camera {
        return reach_default_object_lighting(0.0);
    }
    let [x, y, _] = camera_light(frame.camera.yaw, frame.camera.pitch);
    reach_default_object_lighting(y.atan2(x) - light_heading())
}

/// Which of the object's dual vMF a uniform reads. `set_lightmap_vmf_constants`
/// (X360 0x826DD8D0) writes the same four to the pixel stage's c1 and the
/// vertex stage's c240, which foliage lights its vertices by.
fn reach_vmf_index(name: &str) -> Option<usize> {
    let index = name
        .strip_prefix("p_lighting_constant_")
        .or_else(|| name.strip_prefix("v_lighting_constant_"))?;
    index.parse().ok()
}

/// Reach's [`FrameValues`](crate::app::model_preview::gen3::frame_values::FrameValues):
/// its own, then Halo 3's, but for the lighting constants past its four
/// vMF, which are not an object's.
pub(in crate::app::model_preview) fn reach_frame_values(
    frame: &ModelGpuFrame,
    name: &str,
    size: [i32; 2],
    stops: f32,
) -> Option<Gen3Value> {
    if let Some(value) = reach_frame_value(frame, name, stops) {
        return Some(value);
    }
    if name.starts_with("p_lighting_constant_") || name.starts_with("v_lighting_constant_") {
        return None;
    }
    crate::app::model_preview::gen3::frame_values::frame_value(frame, name, size)
}

/// What Reach's rasterizer globals hold for an object here, by uniform name,
/// at the area screen effects' exposure `stops`. Anything not named falls to
/// what Reach shares with Halo 3.
pub(in crate::app::model_preview) fn reach_frame_value(
    frame: &ModelGpuFrame,
    name: &str,
    stops: f32,
) -> Option<Gen3Value> {
    let floats = |value: [f32; 4]| Some(Gen3Value::Floats(value));
    let lighting = || reach_frame_lighting(frame);
    if let Some(index) = reach_vmf_index(name) {
        return lighting()
            .dual_vmf
            .get(index)
            .copied()
            .map(Gen3Value::Floats);
    }
    match name {
        "k_ps_analytical_light_direction" | "v_analytical_light_direction" => {
            let [x, y, z] = lighting().direction;
            floats([x, y, z, 0.0])
        }
        // `set_lightmap_analytical_light_constants`: at full intensity, with
        // no rain to dim it. The vertex stage's twin (`hlsl_constant_global_list`
        // 245) holds the same light, which Reach's decorators read as their sun.
        "k_ps_analytical_light_intensity" | "v_analytical_light_intensity" => {
            let [r, g, b] = lighting().intensity;
            floats([r, g, b, 0.0])
        }
        "k_ps_bool_is_uber_light_directional" => Some(Gen3Value::Integer(1)),
        // The default sample has no bounce.
        "k_ps_bounce_light_direction" | "k_ps_bounce_light_intensity" => floats([0.0; 4]),
        "shadow_mask_enabled" | "vs_boolean_enable_wet_effect" | "ps_boolean_enable_wet_effect" => {
            Some(Gen3Value::Integer(0))
        }
        // `setup_per_object_render_state` (MCC 0x140885320): no level offsets
        // the cube maps' levels, and the object's cube map sample, at its
        // defaults, weighs the first map whole.
        "dynamic_environment_blend" => floats([0.0, 0.0, 0.0, 1.0]),
        "g_exposure" => floats(stops_exposure(stops)),
        "g_alt_exposure" => floats(stops_alt_exposure(stops)),
        "object_velocity" | "antialias_scalars" => floats([0.0; 4]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Foliage reads the vMF in its vertex stage; both stages name the same four.
    #[test]
    fn both_stages_read_the_objects_vmf() {
        assert_eq!(reach_vmf_index("p_lighting_constant_2"), Some(2));
        assert_eq!(reach_vmf_index("v_lighting_constant_3"), Some(3));
        assert_eq!(reach_vmf_index("v_analytical_light_direction"), None);
    }
}
