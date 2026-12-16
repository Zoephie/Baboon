//! The orbit camera, as the model preview's: the same yaw, pitch, scale and
//! perspective, made into the GL preview's own `ModelGpuCamera` by its own
//! `PreviewCamera::gpu_uniforms`, so the object view's pixels match the GL
//! preview's. Owned by B-2.

#[cfg(test)]
use eframe::egui;

#[cfg(test)]
use blam_sim::render::render_view::View;
#[cfg(test)]
use crate::app::model_preview::viewport::camera::PreviewCamera;
#[cfg(test)]
use blam_tags::math::real_math::Aabb;

/// An orbit about a point.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg(test)]
pub struct OrbitCamera {
    /// The orbit point.
    pub center: [f32; 3],
    /// The fit radius: what the view frames at scale 1.
    pub radius: f32,
    /// The radius depth must reach, at least `radius`.
    pub depth_radius: f32,
    pub yaw: f32,
    pub pitch: f32,
    /// Zoom.
    pub scale: f32,
    pub perspective: bool,
}

#[cfg(test)]
impl OrbitCamera {
    /// An orbit framing `bounds` at scale 1, in perspective.
    #[cfg(test)]
    pub fn fit(bounds: &Aabb) -> OrbitCamera {
        let radius = bounds.radius().max(0.001);
        OrbitCamera {
            center: bounds.center(),
            radius,
            depth_radius: radius,
            yaw: 0.0,
            pitch: 0.0,
            scale: 1.0,
            perspective: true,
        }
    }

    /// The camera's view of a `size` pixel frame.
    #[cfg(test)]
    pub fn view(&self, size: [u32; 2]) -> View {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0].max(1) as f32, size[1].max(1) as f32));
        let camera = PreviewCamera(blam_sim::camera::orbiting_camera::OrbitingCamera {
            viewport: crate::app::model_preview::viewport::camera::viewport_of(rect),
            center: self.center,
            radius: self.radius,
            depth_radius: self.depth_radius.max(self.radius),
            yaw: self.yaw,
            pitch: self.pitch,
            scale: self.scale,
            perspective: self.perspective,
        });
        View::of_orbit(&camera.gpu_uniforms(), size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::math::real_math::plane_distance;

    #[test]
    fn the_orbit_frames_its_bounds() {
        let bounds = Aabb { min: [-1.0, -2.0, 0.0], max: [3.0, 2.0, 1.5] };
        let view = OrbitCamera::fit(&bounds).view([400, 300]);
        let planes = view.frustum();
        for corner in [bounds.min, bounds.max, bounds.center()] {
            assert!(planes.iter().all(|p| plane_distance(p, corner) < 0.0), "{corner:?} is in view");
            let clip = view.clip(corner);
            // Reversed depth after the shader's fix-up lies in 0..1.
            let depth = (clip[2] + clip[3]) * 0.5 / clip[3];
            assert!((0.0..=1.0).contains(&depth), "{corner:?}: depth {depth}");
        }
        // Nearer is greater.
        let toward = |t: f32| std::array::from_fn::<f32, 3, _>(|i| bounds.center()[i] - view.forward[i] * t);
        let depth = |p: [f32; 3]| {
            let clip = view.clip(p);
            (clip[2] + clip[3]) * 0.5 / clip[3]
        };
        assert!(depth(toward(1.0)) > depth(toward(0.0)), "a point nearer the eye has greater depth");
    }
}
