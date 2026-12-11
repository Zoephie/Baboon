//! A placed set of particle systems: the GL preview's own systems (read by
//! `particles::read_particles` or the object preview's load), run by its own
//! `ParticleField` (`effects_frame_advance`'s fixed steps, the pre-roll, the
//! seeds), and turned into world-space quads for a view by its own
//! `ParticleField::vertices`. Nothing here re-implements the simulation; it
//! places it.
//!
//! The systems live in their object's space, at rest (no pose): a set's
//! `transform` takes that space to the world. The view is taken into the
//! object's space for the quads (billboards face the camera there), and the
//! corners are carried back out. A set at the identity is left untouched, so
//! an object view draws exactly the corners the GL preview draws.

use std::collections::HashMap;
use std::sync::Arc;

use crate::app::model_preview::common::view::ViewFrame;
use crate::app::model_preview::effects::EffectOnsets;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::scene::bounds::{IDENTITY_TRANSFORM, cross, length, max_axis_scale, normalize, transform_point, transform_vector};
use crate::app::model_preview::particles::{ParticleCorner, ParticleDraw, ParticleField, ParticleSystem, SimFrame, SpriteShader};

/// The moment a still view holds, in seconds from the effects' start: past
/// the GL preview's pre-roll, so looping systems are in flight, and the same
/// for every load.
pub const STILL_TIME: f32 = 2.0;

/// Where a still sees each set from, off its place: a system's level of
/// detail is nothing at its own place (`lod_amount`: at or inside `LOD in
/// distance`, 0 when unset) and past `LOD out distance` (20 wu unset), and
/// whole between `in + feather in` (1 wu unset) and `out − feather out`
/// (15 wu unset). Five units up sits inside that band for unset LODs: a
/// still shows each set whole, wherever the camera is. (A set that follows
/// the camera, the weather, sits at the eye, where the engine's own reading
/// is not traced: `[inferred]` whole.)
pub const STILL_EYE_OFFSET: [f32; 3] = [0.0, 0.0, 5.0];

/// The ten lighting constants of the default light probe
/// (`c_geometry_sampler::m_default_lightprobe_sample` through
/// `calculate_and_set_ravi_constants_internal`): what the GL preview lights
/// every particle with (`gen3_lighting_constants`, the probe of an object
/// with no level around it). A level whose particle lighting is not traced
/// (Reach's, Halo 2's) takes it: `[inferred]` the GL preview's reading.
pub fn default_probe_lighting() -> [[f32; 4]; 10] {
    use blam_sim::geometry::geometry_sampling::{DEFAULT_LIGHTPROBE, Sh9Light};
    use blam_sim::geometry::lightprobe_definitions::Sh9Rgb;
    let probe = Sh9Light { sh: Sh9Rgb(DEFAULT_LIGHTPROBE), ..Sh9Light::default() };
    blam_sim::render::render_objects_static_lighting::ravi_constants(&probe, 1.0)
}

/// The world-space frame of `view`, as `camera_view_frame` gives the GL
/// preview's: the eye, the forward axis, right (the view's first row) and up
/// (right × forward), each unit length. Both the level's free camera (rows
/// right, up, back) and the object view's (right, forward, up) agree.
pub fn view_frame_of(view: &View) -> ViewFrame {
    let m = &view.view;
    let right = normalize([m[0][0], m[1][0], m[2][0]]);
    let forward = normalize(view.forward);
    let up = normalize(cross(right, forward));
    ViewFrame { eye: view.position, forward, right, up }
}

/// The inverse of an affine `m` (column major: the axes, then the
/// translation), or the identity where it is singular.
pub fn affine_inverse(m: &[f32; 12]) -> [f32; 12] {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (a, b, c) = ([m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], m[8]]);
    let det = dot(a, cross(b, c));
    if det.abs() < 1e-20 {
        return IDENTITY_TRANSFORM;
    }
    // The rows of the inverse of the matrix whose columns are a, b, c.
    let rows = [cross(b, c), cross(c, a), cross(a, b)].map(|r| r.map(|x| x / det));
    let t = [m[9], m[10], m[11]];
    std::array::from_fn(|i| if i < 9 { rows[i % 3][i / 3] } else { -dot(rows[i - 9], t) })
}

/// One system's quads this view: its index in the set, how far it sorts
/// (`ParticleField::distance`, `add_element`'s sort bias included), and its
/// triangle list in the world.
#[derive(Debug, Clone)]
pub struct SystemQuads {
    pub system: usize,
    pub distance: f32,
    pub(in crate::app::model_preview) corners: Vec<ParticleCorner>,
}

impl SystemQuads {
    pub fn corner_count(&self) -> usize {
        self.corners.len()
    }
}

/// A set of systems placed in the world (module doc).
pub struct ParticleSet {
    /// What it is, for notes: the effect or object and placement.
    pub name: String,
    systems: Vec<Arc<ParticleSystem>>,
    field: ParticleField,
    onsets: EffectOnsets,
    /// The systems' space to the world.
    pub transform: [f32; 12],
    /// The level object it belongs to, if any (`Level::objects` index), for
    /// the compose to light it.
    pub object: Option<u32>,
    /// The ten lighting constants lit looks read (`ravi_constants` of the
    /// placement's probe; the GL preview's `gen3_lighting_constants`).
    pub lighting: [[f32; 4]; 10],
    /// Reach's area screen effects' exposure stops.
    pub stops: f32,
    /// Where particles land, in the systems' space (`particle_ground`).
    pub ground: f32,
    /// Each owner's function values (`function_values_of_object`); none at rest.
    pub values: HashMap<u8, FunctionValues>,
    /// The pose the systems' markers ride on, where there is one.
    pub bones: Option<Arc<Vec<[f32; 4]>>>,
    /// The load the field runs for: another starts it again.
    pub load: u64,
    /// Attached to the camera, as `effect_new_weather` attaches weather:
    /// placed at the eye each refresh.
    pub follows_camera: bool,
    /// Where [`Self::advance_still`] sees it from, off its place
    /// ([`STILL_EYE_OFFSET`] unless its systems' LOD band says otherwise).
    pub still_eye: [f32; 3],
    time: f32,
}

impl ParticleSet {
    /// `systems` placed by `transform`, not yet run.
    pub(in crate::app::model_preview) fn new(name: String, systems: Vec<Arc<ParticleSystem>>, transform: [f32; 12]) -> Self {
        Self {
            name,
            systems,
            field: ParticleField::default(),
            onsets: EffectOnsets::default(),
            transform,
            object: None,
            lighting: [[0.0; 4]; 10],
            stops: 0.0,
            ground: 0.0,
            values: HashMap::new(),
            bones: None,
            load: 0,
            follows_camera: false,
            still_eye: STILL_EYE_OFFSET,
            time: 0.0,
        }
    }

    pub(in crate::app::model_preview) fn systems(&self) -> &[Arc<ParticleSystem>] {
        &self.systems
    }

    /// Each system's look's shader, in system order.
    pub(in crate::app::model_preview) fn looks(&self) -> Vec<Arc<SpriteShader>> {
        self.systems.iter().map(|system| Arc::clone(&system.look.shader)).collect()
    }

    /// The particles that carry `strip` (`ParticleField::tracks_of`): id and
    /// place, in the set's space.
    pub(in crate::app::model_preview) fn strip_tracks(&self, strip: &Arc<crate::app::model_preview::gen3::effects::strips::Gen3StripAt>) -> Vec<(u64, [f32; 3])> {
        self.field.tracks_of(&self.systems, strip).into_iter().map(|track| (track.id, track.place)).collect()
    }

    /// Whether system `index` draws through a material of its own (Halo 4's
    /// particle materials), which this renderer's quads do not.
    pub fn own_material(&self, index: usize) -> bool {
        self.systems.get(index).is_some_and(|system| system.look.material.is_some())
    }

    pub fn len(&self) -> usize {
        self.systems.len()
    }

    pub fn is_empty(&self) -> bool {
        self.systems.is_empty()
    }

    /// The time it was last run to.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Where its systems' space starts, in the world.
    pub fn origin(&self) -> [f32; 3] {
        [self.transform[9], self.transform[10], self.transform[11]]
    }

    /// `view` (world space) in the systems' space.
    fn local_view(&self, view: &ViewFrame) -> ViewFrame {
        if self.transform == IDENTITY_TRANSFORM {
            return *view;
        }
        let inverse = affine_inverse(&self.transform);
        let turn = |v: [f32; 3]| normalize(transform_vector(&inverse, v));
        ViewFrame { eye: transform_point(&inverse, view.eye), forward: turn(view.forward), right: turn(view.right), up: turn(view.up) }
    }

    /// Run everything to `time` (seconds) as seen from `eye` (world space;
    /// the eye picks each system's level of detail), a frame at a time as
    /// the GL preview runs it: a fresh set starts a pre-roll short of `time`;
    /// a time before the last starts afresh.
    pub fn advance_to(&mut self, time: f32, eye: [f32; 3]) {
        let local = if self.transform == IDENTITY_TRANSFORM { eye } else { transform_point(&affine_inverse(&self.transform), eye) };
        let values = &self.values;
        let bones = self.bones.as_deref().map(Vec::as_slice);
        self.field.advance(&self.systems, |object| values.get(&object), &mut self.onsets, SimFrame { bones, eye: local, time, load: self.load }, self.ground);
        self.time = time;
    }

    /// Run everything to `time` seen from `still_eye` off its place (whole
    /// detail for unset LODs).
    pub fn advance_still(&mut self, time: f32) {
        let origin = self.origin();
        let eye = std::array::from_fn(|k| origin[k] + self.still_eye[k]);
        self.advance_to(time, eye);
    }

    /// Where system `index` sorts from in the world, and its sort offset:
    /// `ParticleField::distance` is `forward · (origin − eye) − bias` (the
    /// system's place, or its first run's, and `sort bias × 0.05`), so it
    /// read along each axis both ways gives the place (half the difference)
    /// and the bias (minus half the sum). The executor's `z_sort` is
    /// `−forward · (point − eye) − offset`, so the offset is minus the bias.
    /// Both at the scale the placement gives.
    pub(in crate::app::model_preview) fn sort_place(&self, index: usize) -> ([f32; 3], f32) {
        let Some(system) = self.systems.get(index) else {
            return (self.origin(), 0.0);
        };
        let bones = self.bones.as_deref().map(Vec::as_slice);
        let along = |axis: usize, sign: f32| {
            let mut forward = [0.0; 3];
            forward[axis] = sign;
            let view = ViewFrame { eye: [0.0; 3], forward, right: [0.0; 3], up: [0.0; 3] };
            self.field.distance(index, system, bones, &view)
        };
        let mut place = [0.0; 3];
        let mut bias = 0.0;
        for (axis, value) in place.iter_mut().enumerate() {
            let (ahead, behind) = (along(axis, 1.0), along(axis, -1.0));
            *value = (ahead - behind) * 0.5;
            bias = -(ahead + behind) * 0.5;
        }
        (transform_point(&self.transform, place), -bias * max_axis_scale(&self.transform))
    }

    /// Every system's quads for `view` (world space), in system order, as
    /// `draw_particle_system` builds them: hidden systems and those with a
    /// material of their own give none.
    pub(in crate::app::model_preview) fn quads(&mut self, view: &ViewFrame) -> Vec<SystemQuads> {
        let local = self.local_view(view);
        let identity = self.transform == IDENTITY_TRANSFORM;
        let scale = max_axis_scale(&self.transform);
        let bones = self.bones.as_deref().map(Vec::as_slice);
        let mut out = Vec::with_capacity(self.systems.len());
        for (index, system) in self.systems.iter().enumerate() {
            if system.look.material.is_some() {
                out.push(SystemQuads { system: index, distance: 0.0, corners: Vec::new() });
                continue;
            }
            let values = self.values.get(&system.object);
            let onset = self.onsets.of(system.object, system.scale_name(), values, self.time);
            let draw = ParticleDraw { values, bones, view: &local, lighting: &self.lighting, time: self.time, onset, stops: self.stops };
            let mut corners = self.field.vertices(index, system, draw);
            // The sort distance is the local one scaled back to the world's
            // (a placement turns and scales uniformly).
            let distance = self.field.distance(index, system, bones, &local) * if identity { 1.0 } else { scale };
            if !identity {
                for corner in &mut corners {
                    place_corner(&self.transform, corner);
                }
            }
            out.push(SystemQuads { system: index, distance, corners });
        }
        out
    }

    /// System `index`'s live emitters for `view` (world space), as the GL
    /// preview reads them for a material of its own (`H4Game`'s
    /// `Gen3Sprite::System` arm: `ParticleField::live_emitters` with the
    /// owner's values, the pose, the view, the time and the onset), in the
    /// systems' space (the caller carries `to_world` out by `transform`).
    pub(in crate::app::model_preview) fn live_emitters(&mut self, index: usize, view: &ViewFrame) -> Vec<crate::app::model_preview::particles::LiveEmitter> {
        let Some(system) = self.systems.get(index) else { return Vec::new() };
        let local = self.local_view(view);
        let values = self.values.get(&system.object);
        let onset = self.onsets.of(system.object, system.scale_name(), values, self.time);
        let bones = self.bones.as_deref().map(Vec::as_slice);
        let at = crate::app::model_preview::particles::LiveFrame { values, bones, view: &local, time: self.time, onset };
        self.field.live_emitters(index, system, at)
    }
}

/// `corner` carried from the systems' space to the world by `transform`:
/// its place, its distortion sides (at scale) and its normal (unit length).
fn place_corner(transform: &[f32; 12], corner: &mut ParticleCorner) {
    corner.place = transform_point(transform, corner.place);
    corner.lean = corner.lean.map(|side| transform_vector(transform, side));
    let normal = transform_vector(transform, corner.normal);
    let size = length(normal);
    if size > 0.0 {
        corner.normal = normal.map(|value| value / size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::scene::bounds::scale_translation;
    use blam_tags::math::RealPoint3d;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
    }

    /// The free camera's frame: right is forward × world up, up is right ×
    /// forward, all unit and square; a mirrored first row turns right round.
    #[test]
    fn a_views_frame_is_square_and_right_handed() {
        for (yaw, pitch) in [(0.0, 0.0), (0.9, -0.3), (-2.0, 0.6)] {
            let view = FreeCamera { position: RealPoint3d { x: 3.0, y: -1.0, z: 7.0 }, yaw, pitch, fov_y: 1.0, speed: 1.0 }.view([640, 480]);
            let frame = view_frame_of(&view);
            let right = normalize(cross(frame.forward, [0.0, 0.0, 1.0]));
            assert!(close(frame.right, right), "{yaw} {pitch}: {:?} for {right:?}", frame.right);
            assert!(close(frame.up, cross(right, frame.forward)));
            assert!(frame.up[2] > 0.0, "up points up at a level pitch");
            assert!(close(frame.eye, view.position));
            let mut mirrored = view;
            for column in &mut mirrored.view {
                column[0] = -column[0];
            }
            assert!(!close(view_frame_of(&mirrored).right, frame.right), "the frame reads the view's first row");
        }
    }

    /// An affine inverse undoes its matrix; a singular one gives the identity.
    #[test]
    fn affine_inverse_undoes_the_placement() {
        let mut m = scale_translation(2.0, [5.0, -3.0, 1.0]);
        // A quarter turn about z, at scale 2.
        m[0] = 0.0;
        m[1] = 2.0;
        m[3] = -2.0;
        m[4] = 0.0;
        let inverse = affine_inverse(&m);
        let p = [0.7, -1.2, 4.0];
        assert!(close(transform_point(&inverse, transform_point(&m, p)), p));
        assert_eq!(affine_inverse(&[0.0; 12]), IDENTITY_TRANSFORM);
    }

    /// A system sorts from its place carried into the world, with no offset
    /// at no sort bias; another placement moves it with the placement.
    #[test]
    fn a_system_sorts_from_its_place_in_the_world() {
        let system = Arc::new(ParticleSystem::for_test(0, "", Vec::new()));
        let mut set = ParticleSet::new("test".to_owned(), vec![system], scale_translation(1.0, [5.0, 6.0, 7.0]));
        let (place, offset) = set.sort_place(0);
        assert!(close(place, [5.0, 6.0, 7.0]), "{place:?}");
        assert!(offset.abs() < 1e-6);
        set.transform = scale_translation(2.0, [-1.0, 0.0, 0.0]);
        assert!(close(set.sort_place(0).0, [-1.0, 0.0, 0.0]));
        assert_eq!(set.sort_place(9).0, set.origin(), "no such system sorts from the origin");
    }

    /// The default lighting is the GL preview's probe packed as the engine
    /// packs it: the engine's default probe is the preview's, term for
    /// term; the ambient row is its first terms and row 1 is (r3, r1, −r2);
    /// control: a probe of zeros packs to zeros, not to these.
    #[test]
    fn default_lighting_is_the_preview_probe_packed() {
        use crate::app::model_preview::gen3::pipeline::DEFAULT_PROBE;
        let engine = blam_sim::geometry::geometry_sampling::DEFAULT_LIGHTPROBE;
        assert_eq!(engine, DEFAULT_PROBE, "the engine's default probe is the GL preview's");
        let lighting = default_probe_lighting();
        let [r, g, b] = DEFAULT_PROBE;
        assert_eq!(lighting[0], [r[0], g[0], b[0], 0.0]);
        assert_eq!(lighting[1], [r[3], r[1], -r[2], 0.0]);
        assert_eq!(lighting[9][3], b[6] * 3f32.sqrt());
        let zeros = blam_sim::render::render_objects_static_lighting::ravi_constants(&blam_sim::geometry::geometry_sampling::Sh9Light::default(), 1.0);
        assert_ne!(zeros, lighting, "another probe packs otherwise");
    }

    /// A corner carried out keeps its distortion sides at the placement's
    /// scale and its normal unit length.
    #[test]
    fn corners_are_carried_into_the_world() {
        let m = scale_translation(3.0, [1.0, 2.0, 3.0]);
        let mut corner = ParticleCorner { place: [1.0, 0.0, 0.0], normal: [0.0, 0.0, 2.0], lean: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], ..ParticleCorner::default() };
        place_corner(&m, &mut corner);
        assert!(close(corner.place, [4.0, 2.0, 3.0]));
        assert!(close(corner.lean[0], [3.0, 0.0, 0.0]));
        assert!(close(corner.normal, [0.0, 0.0, 1.0]));
    }
}
