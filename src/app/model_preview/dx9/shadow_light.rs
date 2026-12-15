//! The DX9 self shadow's light: the map's size, the light it falls from, and
//! the light's view of the model, which Halo 2 draws and Halo 3 and ODST
//! borrow.

use blam_sim::models::models::LoadedRenderModel;
use blam_sim::math::real_math::cross;
use blam_sim::render::render_lights_dx9::DEFAULT_LIGHTS;
use blam_sim::render::render_lights_dx9::light_direction;
use crate::app::model_preview::{frame::ModelGpuFrame};

pub(in crate::app::model_preview) const SHADOW_MAP_SIZE: i32 = 2048;

/// The direction the dx9 passes' self shadow falls from (`ShadowStyle::dx9`'s):
/// the key light under the default lights, else the object's light.
pub(in crate::app::model_preview) fn dx9_shadow_toward(frame: &ModelGpuFrame) -> [f32; 3] {
    if frame.default_lights {
        light_direction(&DEFAULT_LIGHTS[0])
    } else {
        frame.dx9_object_light()
    }
}

/// The view from the light, an orthographic box around the whole model.
pub(in crate::app::model_preview) fn shadow_matrix(
    preview: &LoadedRenderModel,
    toward: [f32; 3],
) -> [f32; 16] {
    let center = crate::app::model_preview::common::camera::preview_center(preview);
    let radius = (0..3)
        .map(|axis| (preview.bounds_max[axis] - preview.bounds_min[axis]).powi(2))
        .sum::<f32>()
        .sqrt()
        .max(1e-4)
        * 0.55;
    let unit = |v: [f32; 3]| {
        let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
        [v[0] / length, v[1] / length, v[2] / length]
    };
    let forward = toward.map(|value| -value);
    let right = unit(cross(forward, [0.0, 0.0, 1.0]));
    let up = cross(right, forward);
    let dot = |a: [f32; 3]| a[0] * center[0] + a[1] * center[1] + a[2] * center[2];
    let row = |axis: [f32; 3]| {
        [
            axis[0] / radius,
            axis[1] / radius,
            axis[2] / radius,
            -dot(axis) / radius,
        ]
    };
    let [x, y, z] = [row(right), row(up), row(forward)];
    [
        x[0], y[0], z[0], 0.0, x[1], y[1], z[1], 0.0, x[2], y[2], z[2], 0.0, x[3], y[3], z[3], 1.0,
    ]
}
