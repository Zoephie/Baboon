//! The camera of a preview: one that turns about an object, or one that flies
//! through a level ([`ViewCamera`]), and the views a user saved
//! ([`bookmarks`]). The cameras' own movements are `blam_sim`'s; what a drag
//! or a key does to them is [`crate::app::model_preview::next::host::input`].

pub mod bookmarks;

use blam_sim::camera::camera_rules::CameraRules;
use blam_sim::camera::flying_camera::{FlyingCamera, STAND_OFF_DISTANCE};
use blam_sim::camera::orbiting_camera::{OrbitingCamera, eye_position};
use blam_sim::game::game_rules::GameRules;
use blam_sim::render::render_view::View;
use blam_tags::math::RealRectangle2d;
use blam_tags::math::real_math::Aabb;

use crate::app::model_preview::prefs::ViewportPrefs;

/// The camera of one page: an object's turns about it, a level's flies.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewCamera {
    Orbit(OrbitingCamera),
    Fly(FlyingCamera),
}

/// What to look at: middle and radius of a sphere holding it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Focus {
    pub center: [f32; 3],
    pub radius: f32,
}

impl Focus {
    /// The sphere around the union of `boxes`. `None` for no boxes, or only
    /// empty ones.
    pub fn of_boxes(boxes: impl IntoIterator<Item = Aabb>) -> Option<Focus> {
        let union = boxes.into_iter().filter(|b| !b.is_empty()).fold(Aabb::EMPTY, Aabb::union);
        (!union.is_empty()).then(|| Focus { center: union.center(), radius: union.radius() })
    }
}

impl ViewCamera {
    /// The view of this camera in a pane of `size` pixels.
    ///
    /// A level's field of view is the user's horizontal degrees, or the
    /// game's own while the camera has none (0), built as that game's Sapien
    /// builds it ([`CameraRules::vertical_fov`]): the shape of the window
    /// changes the width of the picture, never its height. An object is drawn
    /// in perspective or not as `prefs` say.
    pub fn view(&self, size: [u32; 2], rules: &GameRules, prefs: &ViewportPrefs) -> View {
        match self {
            ViewCamera::Orbit(camera) => {
                let viewport = RealRectangle2d { x0: 0.0, x1: size[0] as f32, y0: 0.0, y1: size[1] as f32 };
                let camera = OrbitingCamera { viewport, perspective: prefs.perspective, ..*camera };
                View::of_orbit(&camera.projection(), size)
            }
            ViewCamera::Fly(camera) => {
                let mut camera = *camera;
                if camera.field_of_view <= 0.0 {
                    camera.field_of_view = rules.camera.field_of_view;
                }
                camera.view(rules.camera, size)
            }
        }
    }

    /// Where the eye stands. A camera without perspective has none: a place
    /// far back along its view stands in.
    pub fn position(&self) -> [f32; 3] {
        match self {
            ViewCamera::Orbit(camera) => eye_position(&camera.projection()),
            ViewCamera::Fly(camera) => [camera.position.x, camera.position.y, camera.position.z],
        }
    }

    /// Bring `focus` into the middle of the picture, whole, looking the way
    /// the camera looks now.
    pub fn frame(&mut self, focus: Focus, rules: &CameraRules) {
        match self {
            ViewCamera::Orbit(camera) => {
                camera.center = focus.center;
                camera.radius = focus.radius.max(LEAST_RADIUS);
                camera.scale = 1.0;
                camera.depth_radius = least_depth_radius(camera);
            }
            ViewCamera::Fly(camera) => frame_flying(camera, focus, rules),
        }
    }
}

/// The smallest radius an orbit is built around: the fit divides by it.
const LEAST_RADIUS: f32 = 0.001;

/// The least an orbit's depth has to hold: what the view spans at its zoom,
/// however small the object is.
pub(super) fn least_depth_radius(camera: &OrbitingCamera) -> f32 {
    camera.radius * 1.1 / camera.scale.max(1e-6)
}

/// Stand back from `focus` along the view: 2.5 world units as every Sapien
/// does, further when it would not fit the height of the picture.
pub(super) fn frame_flying(camera: &mut FlyingCamera, focus: Focus, rules: &CameraRules) {
    let degrees = if camera.field_of_view > 0.0 { camera.field_of_view } else { rules.field_of_view };
    let half = rules.vertical_fov(degrees) * 0.5;
    let fit = focus.radius.max(0.0) / half.sin().max(1e-3);
    camera.stand_off(focus.center, fit.max(STAND_OFF_DISTANCE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::game::GameId;
    use blam_tags::math::RealPoint3d;

    fn flying(field_of_view: f32) -> ViewCamera {
        ViewCamera::Fly(FlyingCamera { position: RealPoint3d::default(), yaw: 0.0, pitch: 0.0, field_of_view, speed: 1.0 })
    }

    fn orbiting() -> OrbitingCamera {
        OrbitingCamera {
            viewport: RealRectangle2d { x0: 0.0, x1: 1.0, y0: 0.0, y1: 1.0 },
            center: [0.0; 3],
            radius: 2.0,
            depth_radius: 2.2,
            yaw: 0.4,
            pitch: 0.2,
            scale: 3.0,
            perspective: true,
        }
    }

    /// The vertical field of view a flying camera's picture has, degrees.
    fn vertical(game: GameId, degrees: f32, size: [u32; 2]) -> f32 {
        let view = flying(degrees).view(size, GameRules::of(Some(game)), &ViewportPrefs::default());
        2.0 * (1.0 / view.projection[1][1]).atan().to_degrees()
    }

    /// Each game's own field of view, and the same height whatever the shape
    /// of the window (Halo 2's followed the window, ODST opened at 70
    /// degrees).
    #[test]
    fn a_level_opens_at_its_games_field_of_view() {
        for (game, expected) in [(GameId::Halo2, 43.5), (GameId::Halo3, 43.5), (GameId::Halo3Odst, 57.74), (GameId::Halo4, 49.1)] {
            for size in [[1920, 1080], [1000, 1000], [600, 900]] {
                let height = vertical(game, 0.0, size);
                assert!((height - expected).abs() < 0.05, "{game:?} at {size:?}: {height}");
            }
        }
        assert!(vertical(GameId::Halo4, 100.0, [1920, 1080]) > 49.1, "the user's degrees win");
    }

    #[test]
    fn framing_shows_the_whole_sphere_and_keeps_the_heading() {
        let focus = Focus { center: [10.0, -4.0, 2.0], radius: 0.1 };
        let mut near = flying(0.0);
        near.frame(focus, &CameraRules::HALO3);
        let [x, y, z] = near.position();
        assert!((x - 7.5).abs() < 1e-4 && (y + 4.0).abs() < 1e-4 && (z - 2.0).abs() < 1e-4, "a small thing: 2.5 back, {x} {y} {z}");
        let mut far = flying(0.0);
        far.frame(Focus { radius: 10.0, ..focus }, &CameraRules::HALO3);
        assert!(10.0 - far.position()[0] > 10.0 / 35.0_f32.to_radians().sin(), "a large one: further");

        let mut orbit = ViewCamera::Orbit(orbiting());
        orbit.frame(Focus { radius: 5.0, ..focus }, &CameraRules::HALO3);
        let ViewCamera::Orbit(camera) = orbit else { unreachable!("it stays an orbit") };
        assert_eq!((camera.center, camera.radius, camera.scale), (focus.center, 5.0, 1.0));
        assert_eq!((camera.yaw, camera.pitch), (0.4, 0.2));
        assert!(camera.depth_radius >= 5.0, "all of it lies in the depth it is drawn with");
    }

    #[test]
    fn odst_fits_selection_with_the_same_lens_as_the_view() {
        for degrees in [0.0, 65.0] {
            let mut camera = flying(degrees);
            camera.frame(Focus { center: [0.0; 3], radius: 10.0 }, &CameraRules::ODST);
            let half = vertical(GameId::Halo3Odst, degrees, [1280, 720]).to_radians() * 0.5;
            assert!((-camera.position()[0] * half.sin() - 10.0).abs() < 1e-4);
        }
    }

    #[test]
    fn focus_holds_every_box_and_none_is_no_focus() {
        assert_eq!(Focus::of_boxes(std::iter::empty()), None);
        let focus = Focus::of_boxes([
            Aabb { min: [0.0, 0.0, 0.0], max: [2.0, 2.0, 2.0] },
            Aabb { min: [8.0, 0.0, 0.0], max: [10.0, 2.0, 2.0] },
        ])
        .expect("two boxes have a middle");
        assert_eq!(focus.center, [5.0, 1.0, 1.0]);
        assert!(focus.radius >= 5.0);
    }
}
