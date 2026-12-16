//! What a gen3 pass reads of the frame by name: the engine's globals for an
//! object here, and the view, projection and camera matrices.

use crate::app::model_preview::common::camera::ModelGpuCamera;
use crate::app::model_preview::common::camera::eye_position;
use crate::app::model_preview::common::camera::rotate_view_vector;
use crate::app::model_preview::common::camera::unrotate_view_vector;
use blam_render::render::render::ModelGpuFrame;
use super::probe::DOMINANT_DIRECTION;
use super::probe::DOMINANT_INTENSITY;
use blam_sim::render::render_exposure::H3_RENDER_EXPOSURE;
use super::probe::dominant_light;
use super::probe::frame_probe;
use super::probe::lighting_constants;
use blam_sim::render_methods::render_method_types::Gen3Value;

/// The preview lens' half angle, in `PERSPECTIVE_FOV_Y`'s terms.
pub(in crate::app::model_preview) const HALF_LENS: f32 = 30.0 * std::f32::consts::PI / 180.0;

/// `clip_position` as the matrix `mul(position, View_Projection)` wants: GLSL's
/// columns are HLSL's rows here, so this is a plain column matrix.
pub(in crate::app::model_preview) fn view_projection(camera: &ModelGpuCamera) -> [f32; 16] {
    let scale = camera.scale;
    let clip = |vector: [f32; 3], offset: [f32; 3]| {
        let view = rotate_view_vector(camera.yaw, camera.pitch, vector);
        let origin = rotate_view_vector(camera.yaw, camera.pitch, offset);
        (view, origin)
    };
    let mut matrix = [0.0; 16];
    let center = camera.center.map(|axis| -axis * scale);
    for axis in 0..3 {
        let mut unit = [0.0; 3];
        unit[axis] = scale;
        let (view, _) = clip(unit, center);
        matrix[axis * 4] = view[0] * camera.clip_scale[0];
        matrix[axis * 4 + 1] = view[2] * camera.clip_scale[1];
        matrix[axis * 4 + 2] = view[1] * camera.depth_scale * camera.depth_map[0];
        matrix[axis * 4 + 3] = view[1] * camera.perspective;
    }
    let (_, origin) = clip([0.0; 3], center);
    matrix[12] = origin[0] * camera.clip_scale[0];
    matrix[13] = origin[2] * camera.clip_scale[1];
    matrix[14] = origin[1] * camera.depth_scale * camera.depth_map[0] + camera.depth_map[1];
    matrix[15] = 1.0 + origin[1] * camera.perspective;
    // The window: clip x and y plus their offset times w, the fourth row.
    for column in 0..4 {
        matrix[column * 4] += camera.clip_offset[0] * matrix[column * 4 + 3];
        matrix[column * 4 + 1] += camera.clip_offset[1] * matrix[column * 4 + 3];
    }
    matrix
}

/// Halo 3's and ODST's [`FrameValues`], which read no stops.
pub(in crate::app::model_preview) fn plain_frame_values(
    frame: &ModelGpuFrame,
    name: &str,
    size: [i32; 2],
    _stops: f32,
) -> Option<Gen3Value> {
    frame_value(frame, name, size)
}

/// What the rasterizer's globals hold for an object here, by uniform name:
/// Halo 3's, which Reach's fall back to.
pub(in crate::app::model_preview) fn frame_value(
    frame: &ModelGpuFrame,
    name: &str,
    size: [i32; 2],
) -> Option<Gen3Value> {
    let [width, height] = size.map(|side| side as f32);
    let floats = |value: [f32; 4]| Some(Gen3Value::Floats(value));
    if let Some(index) = name
        .strip_prefix("p_lighting_constant_")
        .or_else(|| name.strip_prefix("v_lighting_constant_"))
        .and_then(|index| index.parse::<usize>().ok())
    {
        // The index is the kit shader's, so one past the ten rows is unset
        // rather than a panic.
        return lighting_constants(&frame_probe(frame))
            .get(index)
            .copied()
            .and_then(floats);
    }
    let eye = eye_position(&frame.camera);
    match name {
        "v_always_true" | "p_shader_pc_specular_enabled" | "actually_calc_albedo" => {
            Some(Gen3Value::Integer(1))
        }
        "Position_Compression_Scale" => floats([1.0; 4]),
        "screenspace_xform" => floats([1.0, 1.0, 0.0, 0.0]),
        "UV_Compression_Scale_Offset" => floats([1.0, 1.0, 0.0, 0.0]),
        "k_ps_dominant_light_direction" if frame.light_follows_camera => {
            floats(dominant_light(&frame_probe(frame)).0)
        }
        "k_ps_dominant_light_intensity" if frame.light_follows_camera => {
            floats(dominant_light(&frame_probe(frame)).1)
        }
        "k_ps_dominant_light_direction" => floats(DOMINANT_DIRECTION),
        "k_ps_dominant_light_intensity" => floats(DOMINANT_INTENSITY),
        "Camera_Position_PS" => floats([eye[0], eye[1], eye[2], 0.0]),
        // `setup_render_target_globals_with_exposure`, at the default
        // `camera_fx_settings`' stops.
        "g_exposure" => floats([H3_RENDER_EXPOSURE, 128.0, 1.0, 1.0]),
        "g_alt_exposure" => floats([1.0, H3_RENDER_EXPOSURE, 0.0, 0.0]),
        // `compute_scattering` skips the atmosphere below zero.
        "v_atmosphere_constant_1" => floats([0.0, 0.0, 0.0, -1.0]),
        "dynamic_environment_blend" => floats([1.0, 0.0, 0.0, 0.0]),
        // `render_albedo_decals`.
        "fade" => floats([1.0; 4]),
        "sprite" => floats([0.0, 0.0, 1.0, 1.0]),
        "pixel_kill_enabled" => Some(Gen3Value::Integer(1)),
        "simple_light_count" | "dynamic_light_shadowing" => Some(Gen3Value::Integer(0)),
        // A window of the whole target.
        "ps_global_viewport_res" | "ps_global_render_resolution" | "texture_size" => {
            floats([width, height, 0.0, 0.0])
        }
        "ps_global_render_pixel_size" => floats([1.0 / width, 1.0 / height, 0.0, 0.0]),
        "ps_global_viewport_res_multipliers" => floats([1.0, 1.0, 0.0, 0.0]),
        "ps_global_viewport_bounds_uv" => floats([0.0, 0.0, 1.0, 1.0]),
        // `render_object_context`: fully on, at unit screen scale. Its screen
        // runs down and this one up, so the refraction's Y turns over.
        "k_ps_active_camo_factor" => floats([1.0, 1.0, -1.0, 0.0]),
        _ => None,
    }
}

/// Reach's `Camera_To_World`: right, up, backward and the eye in its
/// columns, rowed for HLSL, which reads `Camera_Position` and the camera's
/// axes out of it (`hlsl_constant_global_list`).
pub(in crate::app::model_preview) fn camera_to_world(frame: &ModelGpuFrame) -> [f32; 16] {
    let (yaw, pitch) = (frame.camera.yaw, frame.camera.pitch);
    let right = unrotate_view_vector(yaw, pitch, [1.0, 0.0, 0.0]);
    let up = unrotate_view_vector(yaw, pitch, [0.0, 0.0, 1.0]);
    let backward = unrotate_view_vector(yaw, pitch, [0.0, -1.0, 0.0]);
    let eye = eye_position(&frame.camera);
    let mut matrix = [0.0; 16];
    for row in 0..3 {
        matrix[row * 4] = right[row];
        matrix[row * 4 + 1] = up[row];
        matrix[row * 4 + 2] = backward[row];
        matrix[row * 4 + 3] = eye[row];
    }
    matrix[15] = 1.0;
    matrix
}
