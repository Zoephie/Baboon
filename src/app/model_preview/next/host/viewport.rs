//! The live viewport and its input. Owned by B-4.
//!
//! The viewport fills its rect with a route A paint callback
//! ([`super::egui::ViewCallback`]). Until the level view's free camera
//! (stage 2) it orbits the synthetic scene: drag to turn, wheel to dolly,
//! double-click to reset. The camera is per tab, in egui memory by tag.
//! Nothing animates, so an idle viewport asks for no repaints.

use eframe::egui;

use super::egui::{SceneUniforms, ViewCallback, paint_callback};
use super::state::with_tab_state;

/// The orbit camera around the synthetic scene (Z up, radians).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitCamera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// Vertical field of view.
    pub fov_y: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self { yaw: 0.7, pitch: 0.55, distance: 16.0, fov_y: 50_f32.to_radians() }
    }
}

/// The nearest the reversed infinite projection sees.
const NEAR: f32 = 0.05;
const MIN_DISTANCE: f32 = 2.0;
const MAX_DISTANCE: f32 = 200.0;
const PITCH_LIMIT: f32 = 1.5;

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let length = dot(a, a).sqrt().max(f32::MIN_POSITIVE);
    [a[0] / length, a[1] / length, a[2] / length]
}

/// `a * b`, both column-major.
fn mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0; 16];
    for column in 0..4 {
        for row in 0..4 {
            out[column * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[column * 4 + k]).sum();
        }
    }
    out
}

/// A right-handed view matrix (the camera looks down its −Z), column-major.
fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [f32; 16] {
    let f = normalize(sub(target, eye));
    let s = normalize(cross(f, up));
    let u = cross(s, f);
    [
        s[0], u[0], -f[0], 0.0, //
        s[1], u[1], -f[1], 0.0, //
        s[2], u[2], -f[2], 0.0, //
        -dot(s, eye), -dot(u, eye), dot(f, eye), 1.0,
    ]
}

/// Reversed depth, infinite far plane, clip z in 0..1: depth is `near / -z`,
/// 1 at the near plane falling to 0 at infinity. Column-major.
fn reversed_infinite(fov_y: f32, aspect: f32, near: f32) -> [f32; 16] {
    let f = 1.0 / (fov_y * 0.5).tan();
    [
        f / aspect, 0.0, 0.0, 0.0, //
        0.0, f, 0.0, 0.0, //
        0.0, 0.0, 0.0, -1.0, //
        0.0, 0.0, near, 0.0,
    ]
}

impl OrbitCamera {
    /// The camera's position, orbiting the origin.
    pub fn eye(&self) -> [f32; 3] {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        [cy * cp * self.distance, sy * cp * self.distance, sp * self.distance]
    }

    /// The scene pass's uniforms for a view of `aspect` (width / height).
    pub fn uniforms(&self, aspect: f32) -> SceneUniforms {
        let eye = self.eye();
        let view = look_at(eye, [0.0, 0.0, 0.5], [0.0, 0.0, 1.0]);
        let projection = reversed_infinite(self.fov_y, aspect.max(1e-3), NEAR);
        let light = normalize([0.4, 0.25, 0.9]);
        SceneUniforms {
            view_proj: mul(&projection, &view),
            eye: [eye[0], eye[1], eye[2], 1.0],
            light: [light[0], light[1], light[2], 0.25],
        }
    }

    /// Turn by a drag of `delta` points; dolly by `scroll` points.
    pub fn apply_input(&mut self, delta: egui::Vec2, scroll: f32) {
        self.yaw -= delta.x * 0.01;
        self.pitch = (self.pitch + delta.y * 0.01).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        self.distance = (self.distance * (-scroll * 0.002).exp()).clamp(MIN_DISTANCE, MAX_DISTANCE);
    }
}

/// Fill `rect` with the view of the tab `tag_key`, taking its input.
pub fn draw_viewport(ui: &mut egui::Ui, rect: egui::Rect, tag_key: &str) {
    let id = ui.id().with(("next-host-viewport", tag_key));
    let response = ui.interact(rect, id, egui::Sense::click_and_drag());
    let drag = if response.dragged() { response.drag_delta() } else { egui::Vec2::ZERO };
    let scroll = if response.hovered() { ui.input(|input| input.smooth_scroll_delta.y) } else { 0.0 };
    let reset = response.double_clicked();
    let camera = with_tab_state::<OrbitCamera, _>(ui.ctx(), tag_key, |camera| {
        if reset {
            *camera = OrbitCamera::default();
        }
        camera.apply_input(drag, scroll);
        *camera
    });
    let pixels_per_point = ui.ctx().pixels_per_point();
    let size_px = [
        (rect.width() * pixels_per_point).round().max(1.0) as u32,
        (rect.height() * pixels_per_point).round().max(1.0) as u32,
    ];
    let call = ViewCallback {
        // Per panel on screen, so one tag in two tiles keeps two sets of
        // targets and neither overwrites the other's uniforms.
        view: id.value(),
        size_px,
        uniforms: camera.uniforms(rect.width() / rect.height().max(1.0)),
        frame_nr: ui.ctx().cumulative_frame_nr(),
    };
    ui.painter().add(paint_callback(rect, call));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transform(m: &[f32; 16], p: [f32; 3]) -> [f32; 4] {
        let mut out = [0.0; 4];
        for (row, value) in out.iter_mut().enumerate() {
            *value = m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row];
        }
        out
    }

    #[test]
    fn depth_is_reversed_and_the_target_is_centred() {
        let camera = OrbitCamera::default();
        let m = camera.uniforms(1.5).view_proj;
        let centre = transform(&m, [0.0, 0.0, 0.5]);
        assert!((centre[0] / centre[3]).abs() < 1e-4 && (centre[1] / centre[3]).abs() < 1e-4);
        // Nearer is greater: a point near the camera against one far away.
        let eye = camera.eye();
        let near = transform(&m, [eye[0] * 0.9, eye[1] * 0.9, eye[2] * 0.9 + 0.05]);
        let far = transform(&m, [-eye[0] * 5.0, -eye[1] * 5.0, -eye[2] * 5.0]);
        let (dn, df) = (near[2] / near[3], far[2] / far[3]);
        assert!(dn > df, "near {dn} must be greater than far {df}");
        assert!((0.0..=1.0).contains(&dn) && (0.0..=1.0).contains(&df));
    }

    #[test]
    fn input_turns_and_dollies_within_limits() {
        let mut camera = OrbitCamera::default();
        let before = camera;
        camera.apply_input(egui::vec2(10.0, 0.0), 0.0);
        assert_ne!(camera.yaw, before.yaw);
        camera.apply_input(egui::vec2(0.0, 10_000.0), 0.0);
        assert_eq!(camera.pitch, PITCH_LIMIT);
        camera.apply_input(egui::Vec2::ZERO, 1e6);
        assert_eq!(camera.distance, MIN_DISTANCE);
        camera.apply_input(egui::Vec2::ZERO, -1e6);
        assert_eq!(camera.distance, MAX_DISTANCE);
    }
}
