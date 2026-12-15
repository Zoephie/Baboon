//! The preview's camera: the engine's orbiting camera
//! (`blam_sim::camera::orbiting_camera`), framed from the panel's state onto
//! the egui viewport, and what the panel asks of it in egui's terms: points
//! on screen, and the line under the pointer.

use eframe::egui;

use crate::app::model_preview::{data::ModelPreviewData, state::ModelPreviewState};
use blam_sim::camera::orbiting_camera::OrbitingCamera;
use blam_tags::math::{RealPoint2d, RealRectangle2d};

pub(in crate::app::model_preview) use blam_sim::camera::orbiting_camera::{
    MAX_ORBIT_SCALE as MAX_PREVIEW_SCALE, OrbitProjection as ModelGpuCamera, PERSPECTIVE_FOV_Y,
    PERSPECTIVE_NEAR_FRACTION, camera_light, eye_position, min_orbit_scale as min_preview_scale,
    model_center as preview_center, model_center_radius as preview_center_radius, rotate_view_vector,
    unrotate_view_vector,
};
pub(in crate::app::model_preview) use blam_sim::render::render_view::{clip_position, sprite_pixels};

/// Polygon offset units in one whole of window depth, on a 24 bit buffer.
pub(in crate::app::model_preview) const DEPTH_UNITS: f32 = (1 << 24) as f32;

/// A point on screen, as [`PreviewCamera::project`] puts it.
pub(in crate::app::model_preview) struct ProjectedPoint {
    pub(in crate::app::model_preview) pos: egui::Pos2,
    /// In front of the perspective near plane; always true orthographically.
    pub(in crate::app::model_preview) in_front: bool,
}

/// The engine's orbiting camera, which it derefs to, on an egui viewport.
#[derive(Debug, Clone, Copy)]
pub(in crate::app::model_preview) struct PreviewCamera(pub(in crate::app::model_preview) OrbitingCamera);

impl std::ops::Deref for PreviewCamera {
    type Target = OrbitingCamera;

    fn deref(&self) -> &OrbitingCamera {
        &self.0
    }
}

impl std::ops::DerefMut for PreviewCamera {
    fn deref_mut(&mut self) -> &mut OrbitingCamera {
        &mut self.0
    }
}

/// `rect` as the engine's viewport.
pub(in crate::app::model_preview) fn viewport_of(rect: egui::Rect) -> RealRectangle2d {
    RealRectangle2d { x0: rect.min.x, x1: rect.max.x, y0: rect.min.y, y1: rect.max.y }
}

fn pos_of(point: RealPoint2d) -> egui::Pos2 {
    egui::pos2(point.x, point.y)
}

impl PreviewCamera {
    pub(in crate::app::model_preview) fn new(
        data: &ModelPreviewData,
        state: &ModelPreviewState,
        rect: egui::Rect,
    ) -> Self {
        // An animation can carry the model well outside its bind-pose bounds;
        // the depth window grows by the pose's own reach.
        let reach = state.animation.pose.as_deref().map(|pose| pose.reach).unwrap_or(0.0);
        Self(OrbitingCamera::framing(
            &data.model,
            viewport_of(rect),
            state.focus,
            reach,
            state.yaw,
            state.pitch,
            state.scale,
            state.perspective,
        ))
    }

    /// The viewport it draws onto.
    pub(in crate::app::model_preview) fn rect(&self) -> egui::Rect {
        let v = self.0.viewport;
        egui::Rect::from_min_max(egui::pos2(v.x0, v.y0), egui::pos2(v.x1, v.y1))
    }

    pub(in crate::app::model_preview) fn project(&self, point: [f32; 3]) -> ProjectedPoint {
        self.project_with_depth(point).0
    }

    /// [`OrbitingCamera::project_with_depth`], on screen.
    pub(in crate::app::model_preview) fn project_with_depth(&self, point: [f32; 3]) -> (ProjectedPoint, f32, f32) {
        let (projected, depth, w) = self.0.project_with_depth(point);
        (ProjectedPoint { pos: pos_of(projected.pos), in_front: projected.in_front }, depth, w)
    }

    /// The projection its shader applies ([`OrbitingCamera::projection`]).
    pub(in crate::app::model_preview) fn gpu_uniforms(&self) -> ModelGpuCamera {
        self.0.projection()
    }

    /// The view-space line under `pos`: every point `origin + direction * t`
    /// projects to `pos`, `t` being its depth. Also the nearest depth the GPU
    /// draws (its near plane): a hit nearer than that is not on screen.
    pub(in crate::app::model_preview) fn pointer_ray(&self, pos: egui::Pos2) -> ([f32; 3], [f32; 3], f32) {
        let fit = self.screen_fit();
        let center = self.rect().center();
        let across = (pos.x - center.x) / fit;
        let up = -(pos.y - center.y) / fit;
        // `project_with_depth` divides by `w = 1 + y·e`, so a point projects to
        // `pos` when x and z are `pos`'s offsets times that same `w`.
        let eye = self.inverse_eye();
        let near = if eye > 0.0 { (PERSPECTIVE_NEAR_FRACTION - 1.0) / eye } else { f32::NEG_INFINITY };
        ([across, 0.0, up], [across * eye, 1.0, up * eye], near)
    }

    /// The point under `pos` on screen at the same depth as `beside`: on
    /// the plane through `beside` facing the camera. [`Self::project`]
    /// undone at that depth.
    pub(in crate::app::model_preview) fn unproject_beside(
        &self,
        pos: egui::Pos2,
        beside: [f32; 3],
    ) -> [f32; 3] {
        let offset = [0, 1, 2].map(|axis| (beside[axis] - self.center[axis]) * self.scale);
        let depth = self.rotate_vector(offset)[1];
        let fit = self.screen_fit();
        let w = (1.0 + depth * self.inverse_eye()).max(PERSPECTIVE_NEAR_FRACTION);
        let from_center = pos - self.rect().center();
        let view = [from_center.x * w / fit, depth, -from_center.y * w / fit];
        let world = unrotate_view_vector(self.yaw, self.pitch, view);
        std::array::from_fn(|axis| self.center[axis] + world[axis] / self.scale.max(1e-6))
    }

    /// The line of sight under `pos`: a point on it and its direction, away
    /// from the eye.
    pub(in crate::app::model_preview) fn ray(&self, pos: egui::Pos2) -> ([f32; 3], [f32; 3]) {
        let near = self.unproject_beside(pos, self.center);
        let forward = unrotate_view_vector(self.yaw, self.pitch, [0.0, 1.0, 0.0]);
        let reach = self.radius.max(1e-3) / self.scale.max(1e-6);
        let deeper: [f32; 3] = std::array::from_fn(|axis| self.center[axis] + forward[axis] * reach);
        let far = self.unproject_beside(pos, deeper);
        let span: [f32; 3] = std::array::from_fn(|axis| far[axis] - near[axis]);
        let length = span.iter().map(|value| value * value).sum::<f32>().sqrt().max(1e-9);
        (near, span.map(|value| value / length))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Vec2;

    /// A point put back on screen where it was taken off lands where the
    /// pointer was, at the depth of the point beside it, in either
    /// projection: what a dragged joint follows.
    #[test]
    fn a_point_unprojected_beside_another_projects_back_under_the_pointer() {
        for perspective in [false, true] {
            let camera = PreviewCamera(OrbitingCamera { yaw: 0.7, pitch: -0.3, ..camera(1.6, perspective).0 });
            let beside = [0.4, -0.2, 0.9];
            let pos = camera.rect().center() + Vec2::new(37.0, -21.0);
            let point = camera.unproject_beside(pos, beside);
            let back = camera.project(point).pos;
            assert!((back - pos).length() < 1e-2, "{perspective}: {back:?} {pos:?}");
            let depth = |p: [f32; 3]| camera.rotate_vector([0, 1, 2].map(|axis| p[axis] - camera.center[axis]))[1];
            assert!((depth(point) - depth(beside)).abs() < 1e-4, "on the plane through it");
        }
    }

    /// The line of sight under a point on screen passes through every
    /// point that projects there, in either projection.
    #[test]
    fn the_line_of_sight_passes_through_what_projects_under_the_pointer() {
        for perspective in [false, true] {
            let camera = PreviewCamera(OrbitingCamera { yaw: -0.4, pitch: 0.5, ..camera(1.3, perspective).0 });
            let point = [0.3, 0.6, -0.2];
            let (origin, direction) = camera.ray(camera.project(point).pos);
            let offset: [f32; 3] = std::array::from_fn(|axis| point[axis] - origin[axis]);
            let along = (0..3).map(|axis| offset[axis] * direction[axis]).sum::<f32>();
            let off = (0..3).map(|axis| (offset[axis] - direction[axis] * along).powi(2)).sum::<f32>().sqrt();
            assert!(off < 1e-3, "{perspective}: {off}");
        }
    }

    fn camera(scale: f32, perspective: bool) -> PreviewCamera {
        PreviewCamera(OrbitingCamera {
            viewport: viewport_of(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 400.0))),
            center: [0.0; 3],
            radius: 1.0,
            depth_radius: 1.0,
            // Unrotated: view space is world space, the eye looks along +Y.
            yaw: 0.0,
            pitch: 0.0,
            scale,
            perspective,
        })
    }
}
