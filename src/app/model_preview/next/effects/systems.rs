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
use blam_sim::effects::effects::EffectOnsets;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::next::camera::View;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_sim::math::bounds::cross;
use blam_sim::math::bounds::dot;
use blam_sim::math::bounds::length;
use blam_sim::math::bounds::max_axis_scale;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::transform_point;
use blam_sim::math::bounds::transform_vector;
use blam_sim::math::bounds::translation;
use crate::app::model_preview::next::games::halo3::atmosphere::{AtmosphereConstants, compute_scattering};
use crate::app::model_preview::gen3::shaders::Gen3Blend;
use blam_sim::effects::particles::FieldWorld;
use blam_sim::effects::particles::ParticleCorner;
use blam_sim::effects::particles::ParticleDraw;
use blam_sim::effects::particles::ParticleField;
use blam_sim::effects::particles::ParticleLook;
use blam_sim::effects::particles::ParticleSystem;
use blam_sim::effects::particles::particle_exposure;
use blam_sim::effects::particles::SimFrame;
use blam_sim::effects::particles::SpriteShader;
use blam_sim::effects::particles::lod_amount;

pub use blam_sim::game::game_time::STILL_TIME;

/// Where a still sees each set from, off its place, unless its systems'
/// LOD bands want nearer ([`still_eye_for`]): a system's level of detail is
/// nothing at its own place (`lod_amount`: at or inside `LOD in distance`, 0
/// when unset) and past `LOD out distance` (20 wu unset), and whole between
/// `in + feather in` (1 wu unset) and `out − feather out` (15 wu unset).
/// Five units up sits inside that band for unset LODs. (A set that follows
/// the camera, the weather, sits at the eye, where the engine's own reading
/// is not traced: `[inferred]` whole.)
pub const STILL_EYE_OFFSET: [f32; 3] = [0.0, 0.0, 5.0];

/// How far up from its place a still sees `systems` from
/// ([`STILL_EYE_OFFSET`]), so the still shows each whole: five units where
/// every system is whole there, else the middle of where all their whole
/// bands meet, else the middle of the one band that leaves the most detail
/// in all (summed `lod_amount`). A system's emission stops at a level of
/// detail of nothing (`with_lod`), so a system whose band ends short of
/// five units (Halo 3 cyberdyne's lift sparks,
/// `fx\particles\energy\spark_ember`: out 5, feather 3) would never start
/// in a still seen from five units; the game, from the lift's floor, draws
/// them.
pub(in crate::app::model_preview) fn still_eye_for(systems: &[Arc<ParticleSystem>]) -> [f32; 3] {
    let bands: Vec<[f32; 4]> = systems.iter().filter_map(|system| system.lod_band()).collect();
    let whole = |[near, far, feather_in, feather_out]: [f32; 4]| (near + feather_in, far - feather_out);
    let mut candidates = vec![STILL_EYE_OFFSET[2]];
    if !bands.is_empty() {
        let (low, high) = bands.iter().map(|&band| whole(band)).fold((f32::MIN, f32::MAX), |(a, b), (low, high)| (a.max(low), b.min(high)));
        if low <= high {
            candidates.push((low + high) * 0.5);
        }
        candidates.extend(bands.iter().map(|&band| {
            let (low, high) = whole(band);
            (low + high) * 0.5
        }));
    }
    let detail = |distance: f32| bands.iter().map(|&band| lod_amount(Some(band), distance)).sum::<f32>();
    let mut best = (STILL_EYE_OFFSET[2], detail(STILL_EYE_OFFSET[2]));
    for distance in candidates.into_iter().skip(1).filter(|d| d.is_finite() && *d > 0.0) {
        let amount = detail(distance);
        if amount > best.1 + 1e-6 {
            best = (distance, amount);
        }
    }
    [0.0, 0.0, best.0]
}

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

/// The world's axes in the space `transform` places in the world
/// ([`FieldWorld`]): its inverse's turn of each.
pub(in crate::app::model_preview) fn field_world_of(transform: &[f32; 12]) -> FieldWorld {
    if *transform == IDENTITY_TRANSFORM {
        return FieldWorld::default();
    }
    let inverse = affine_inverse(transform);
    FieldWorld::of_axes([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|axis| transform_vector(&inverse, axis)))
}

/// `particle_render.hlsl`'s `fog` `on`, for a corner in the world seen from
/// `eye`: `compute_scattering(Camera_Position, position)`, then
/// `m_color.xyz *= extinction` and `m_color_add += inscatter * v_exposure.x`
/// (`exposure`). The vertex's lighting multiplies `m_color` afterwards, which
/// the corner's colour already holds; a product is the same either way.
pub(in crate::app::model_preview) fn fog_corner(atmosphere: &AtmosphereConstants, eye: [f32; 3], exposure: f32, corner: &mut ParticleCorner) {
    let (extinction, inscatter) = compute_scattering(atmosphere, eye, corner.place);
    for k in 0..3 {
        corner.color[k] *= extinction[k];
        corner.add[k] += inscatter[k] * exposure;
    }
}

/// What a Halo 3 look's corners, built at the object preview's fixed
/// exposure (`particle_exposure`), are scaled by to stand at the view's:
/// `default_vs` multiplies by `V_ILLUM_EXPOSURE` under `additive` and
/// `add_src_times_srcalpha` (`BLEND_MODE_SELF_ILLUM`), by `v_exposure.x`
/// otherwise, and by nothing under `multiply`. Reach's, Halo 2's and
/// unexposed looks keep theirs.
pub(in crate::app::model_preview) fn view_exposure_scale(look: &ParticleLook, [exposure, illum]: [f32; 2]) -> f32 {
    if !look.exposed || look.later_look || look.shader.blend == Gen3Blend::Multiply {
        return 1.0;
    }
    let fixed = particle_exposure(look.shader.blend, look.exposed, look.later_look, 0.0);
    let wanted = if matches!(look.shader.blend, Gen3Blend::Additive | Gen3Blend::AddSrcTimesSrcAlpha) { illum } else { exposure };
    wanted / fixed
}

/// One system's quads this view: its index in the set, how far it sorts
/// (`ParticleField::distance`, `add_element`'s sort bias included), and its
/// triangle list in the world.
#[derive(Debug, Clone)]
pub struct SystemQuads {
    pub system: usize,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub distance: f32,
    pub(in crate::app::model_preview) corners: Vec<ParticleCorner>,
}

impl SystemQuads {
    #[cfg(test)]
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
    /// The placement's lighting sample's diffuse (blam-sim
    /// `ObjectLight::diffuse`), for `tint from diffuse texture`; the default
    /// sample's 0 where no level lights it.
    pub diffuse: [f32; 3],
    /// Halo 2: the placement's radiosity sample's lightmap and diffuse
    /// colours (blam-sim `Halo2Radiosity`), which make the lit systems'
    /// colour (`particles::h2_system_color`); the effect's initial grey
    /// (`0x808080`, `sub_7CCFB0`) where no level lights it.
    pub h2_radiosity: [[f32; 3]; 2],
    /// Reach's area screen effects' exposure stops.
    pub stops: f32,
    /// Where particles land, in the systems' space (`particle_ground`).
    pub ground: f32,
    /// A level's structure in the systems' space, which world systems'
    /// colliders meet in place of `ground` (FX-AUDIT); none in the preview.
    pub(in crate::app::model_preview) surface: Option<Arc<dyn blam_sim::effects::particles::ParticleSurface>>,
    /// Each owner's function values (`function_values_of_object`); none at rest.
    pub values: HashMap<u8, FunctionValues>,
    /// The pose the systems' markers ride on, where there is one.
    pub bones: Option<Arc<Vec<[f32; 4]>>>,
    /// The load the field runs for: another starts it again.
    pub load: u64,
    /// Attached to the camera, as `effect_new_weather` attaches weather:
    /// placed at the eye each refresh.
    pub follows_camera: bool,
    /// What a camera-attached set's `gpu occlusion` weather hides under
    /// ([`super::weather::OcclusionMap`]); `None` shelters nothing.
    pub shelter: Option<Arc<super::weather::WeatherShelter>>,
    /// Where [`Self::advance_still`] sees it from, off its place
    /// ([`still_eye_for`] its systems).
    pub still_eye: [f32; 3],
    /// The view's atmosphere constants (`v_atmosphere_constant_*`), which a
    /// system whose shader fogs (`SpriteShader::fog`) is drawn through;
    /// none draws it unfogged.
    pub atmosphere: Option<AtmosphereConstants>,
    /// The view's `v_exposure.x` and `V_ILLUM_EXPOSURE` (`v_alt_exposure.y`)
    /// from its camera fx, which Halo 3's particle vertices are exposed at
    /// (`particle_render.hlsl`); none keeps the object preview's fixed
    /// exposure the corners are built at.
    pub exposure: Option<[f32; 2]>,
    /// Reach's particle fog for the view (the fog table's LUT constants, fog
    /// light and exposure), which its fogging looks' vertices take on the
    /// card; none draws them unfogged.
    pub reach_fog: Option<super::shader::ReachParticleFog>,
    /// Halo 2's particle fog for the view (c12..c15), which every look's
    /// alpha takes on the card; none draws them unfogged.
    pub h2_fog: Option<super::shader::H2ParticleFog>,
    /// Which systems draw, by index ([`Self::set_shown`]); empty draws all.
    shown: Vec<bool>,
    time: f32,
    /// A projectile's own effect's systems (PROJ): which flights it shows
    /// and the one it last ran ([`SetFlight`]).
    flight: Option<SetFlight>,
}

/// What a set of a projectile's own effect's systems follows: one of
/// `slots` sets of a projectile part, it shows every `slots`-th flight from
/// `slot`, on a clock started when that flight was fired, its systems on
/// the flight's pose ([`FlightPose`]). The slots let the last flight's
/// particles live on while the next flies.
#[derive(Debug, Clone)]
pub struct SetFlight {
    pub part: Arc<blam_sim::effects::effects::projectiles::ProjectilePartAt>,
    pub slot: usize,
    pub slots: usize,
    /// The flight it shows at its time, by its index among the part's.
    current: Option<(usize, blam_sim::effects::effects::projectiles::Flight)>,
}

impl SetFlight {
    pub fn new(part: Arc<blam_sim::effects::effects::projectiles::ProjectilePartAt>, slot: usize, slots: usize) -> Self {
        Self { part, slot, slots, current: None }
    }

    /// The slots a part needs for no flight's particles to be cut short by
    /// the next one's in the same slot while that one flies: one per flight
    /// in the air at once, and one more, so a flight's particles last a
    /// whole period after it.
    pub fn slots_for(part: &blam_sim::effects::effects::projectiles::ProjectilePartAt) -> usize {
        use blam_sim::effects::particles::PRE_ROLL;
        let flights = part.flights(-PRE_ROLL, 600.0);
        let lifetime = flights.first().map_or(0.0, |flight| flight.lifetime());
        match flights.get(..2) {
            Some([first, second]) if second.fired > first.fired => (lifetime / (second.fired - first.fired)).ceil() as usize + 1,
            _ => 1,
        }
    }

    /// The flight this slot shows at `time` (the last of its own fired by then).
    fn at(&self, time: f32) -> Option<(usize, blam_sim::effects::effects::projectiles::Flight)> {
        use blam_sim::effects::particles::PRE_ROLL;
        self.part.flights(-PRE_ROLL, time).into_iter().enumerate().rfind(|(index, _)| index % self.slots == self.slot)
    }
}

/// The render camera a view's collision heap scores by
/// (`particles::collision_heap`): its eye and forward, its vertical field of
/// view (from the projection), and `field_of_view_scale` as the decorators
/// take it (`camera_fov_scale`).
pub(in crate::app::model_preview) fn heap_camera_of(view: &View) -> blam_sim::effects::particles::collision_heap::HeapCamera {
    let py = view.projection[1][1].abs();
    blam_sim::effects::particles::collision_heap::HeapCamera {
        position: view.position,
        forward: normalize(view.forward),
        vertical_fov: if py > 0.0 { 2.0 * (1.0 / py).atan() } else { std::f32::consts::FRAC_PI_2 },
        fov_scale: crate::app::model_preview::next::games::halo3::decorators::camera_fov_scale(view),
    }
}

/// How long one lockstep frame is: the fields' pre-roll frame.
pub const LOCKSTEP_FRAME: f32 = 1.0 / 60.0;

/// Every set of a level view run to `time` together, a frame at a time,
/// with `heap` (REACH-FX-AUDIT, Reach and Halo 4): each frame begins the
/// heap (`frame_advance_all` flags last frame's picks and clears it), then
/// steps every set one frame, so every collider's scores are in before the
/// next frame picks. Sets not yet run together start a pre-roll short of
/// `time` with no pre-roll of their own; sets already in step carry on from
/// where they are (a time behind them starts them all again). `eye` picks
/// the systems' level of detail as [`ParticleSet::advance_to`]'s does;
/// `None` sees each set from its still eye ([`ParticleSet::advance_still`]),
/// as the level's still picture is run. The heap scores from `view` either
/// way.
pub(in crate::app::model_preview) fn advance_sets_lockstep(sets: &mut [&mut ParticleSet], heap: &blam_sim::effects::particles::collision_heap::CollisionHeap, time: f32, view: &View, eye: Option<[f32; 3]>) {
    use blam_sim::effects::particles::PRE_ROLL;
    if sets.is_empty() {
        return;
    }
    let camera = heap_camera_of(view);
    let eye_of = |set: &ParticleSet| eye.unwrap_or_else(|| set.still_eye_point());
    let together = sets.iter().all(|set| set.field.no_pre_roll && set.time <= time && set.time > time - PRE_ROLL && set.time == sets[0].time);
    let mut now = if together {
        sets[0].time
    } else {
        let start = time - PRE_ROLL;
        for set in sets.iter_mut() {
            set.field.no_pre_roll = true;
            // A time behind where its field ran (or none run) starts it
            // again, at `start`, with nothing stepped.
            let eye = eye_of(set);
            set.advance_to(start, eye);
        }
        start
    };
    while now < time {
        let next = (now + LOCKSTEP_FRAME).min(time);
        heap.begin_frame(camera);
        for set in sets.iter_mut() {
            let eye = eye_of(set);
            set.advance_to(next, eye);
        }
        now = next;
    }
}

impl ParticleSet {
    /// `systems` placed by `transform`, not yet run.
    pub(in crate::app::model_preview) fn new(name: String, systems: Vec<Arc<ParticleSystem>>, transform: [f32; 12]) -> Self {
        let still_eye = still_eye_for(&systems);
        Self {
            name,
            systems,
            field: ParticleField::default(),
            onsets: EffectOnsets::default(),
            transform,
            object: None,
            lighting: [[0.0; 4]; 10],
            diffuse: [0.0; 3],
            h2_radiosity: [[0.5; 3]; 2],
            stops: 0.0,
            ground: 0.0,
            surface: None,
            values: HashMap::new(),
            bones: None,
            load: 0,
            follows_camera: false,
            shelter: None,
            still_eye,
            atmosphere: None,
            exposure: None,
            reach_fog: None,
            h2_fog: None,
            shown: Vec::new(),
            time: 0.0,
            flight: None,
        }
    }

    /// Which systems draw, by index (an object's `FeatureShown` list for
    /// `particles`): a system on a marker of a permutation the object does
    /// not show still runs but draws nothing, as the GL preview's
    /// `draw_system` skipped it (`object_get_markers_by_string_id` finds only
    /// the shown permutations' markers). Empty, or short, draws the rest.
    pub(in crate::app::model_preview) fn set_shown(&mut self, shown: &[bool]) {
        if self.shown != shown {
            self.shown = shown.to_vec();
        }
    }

    /// Whether system `index` draws ([`Self::set_shown`]).
    pub(in crate::app::model_preview) fn drawn(&self, index: usize) -> bool {
        self.shown.get(index).copied().unwrap_or(true)
    }

    /// Each owner's function values as `frame` has them, for the systems'
    /// next advance: what a play (an event function pulsed by the panel's
    /// Effects card) or a slider sets reaches the field only through these,
    /// so every bake takes them (a set's values taken once when it was
    /// built hold the object at rest).
    pub(in crate::app::model_preview) fn take_values(&mut self, frame: &crate::app::model_preview::frame::ModelGpuFrame) {
        let mut values = HashMap::new();
        for system in &self.systems {
            if !values.contains_key(&system.object)
                && let Some(of) = frame.function_values_of_object(system.object)
            {
                values.insert(system.object, of.clone());
            }
        }
        self.values = values;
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
    pub(in crate::app::model_preview) fn strip_tracks(&self, strip: &Arc<blam_sim::effects::strips::Gen3StripAt>) -> Vec<(u64, [f32; 3])> {
        self.field.tracks_of(&self.systems, strip).into_iter().map(|track| (track.id, track.place)).collect()
    }

    /// Whether system `index` draws through a material of its own (Halo 4's
    /// particle materials), which this renderer's quads do not.
    /// The `index`-th system.
    #[cfg(test)]
    pub(in crate::app::model_preview) fn system(&self, index: usize) -> &ParticleSystem {
        &self.systems[index]
    }

    pub fn own_material(&self, index: usize) -> bool {
        self.systems.get(index).is_some_and(|system| system.look.material.is_some())
    }

    pub fn len(&self) -> usize {
        self.systems.len()
    }

    /// The time it was last run to.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// How many particles system `index` holds.
    pub fn particle_count(&self, index: usize) -> usize {
        self.field.particle_count(index)
    }

    /// A camera-attached set (`follows_camera`, the weather) brought to
    /// `view`: its space moved to the eye with every world system's
    /// particles left where they were in the world, then each weather
    /// system's wrapped into its tile around the view
    /// ([`super::weather::WeatherTile`]). The game wraps on every update
    /// from the camera of that frame; here on every new view, which is the
    /// same picture for a view that holds still, and turning or moving
    /// carries only the flakes the box leaves.
    pub fn follow_camera(&mut self, view: &View) {
        use super::weather::{OcclusionMap, TileLens, WeatherTile};
        let frame = view_frame_of(view);
        let from = self.origin();
        let shift: [f32; 3] = std::array::from_fn(|k| from[k] - frame.eye[k]);
        self.transform = translation(frame.eye);
        let lens = TileLens::of(view);
        let systems = &self.systems;
        for (index, system) in systems.iter().enumerate() {
            let tile = system.weather_tile().map(|band| WeatherTile::new([0.0; 3], frame.forward, frame.up, band, lens));
            if tile.is_none() && shift == [0.0; 3] {
                continue;
            }
            // Only a world system's particles stand in the world.
            if !system.is_world() {
                continue;
            }
            self.field.move_particles(index, |p| {
                let moved = std::array::from_fn(|k| p[k] + shift[k]);
                tile.map_or(moved, |tile| tile.wrap(moved))
            });
        }
        // `update_particle_state_collision`, after the tiling: each
        // occluding weather system's particles hidden under the map around
        // the camera, whose box is as wide as the widest of them wants.
        let Some(shelter) = self.shelter.as_deref() else { return };
        let occluding: Vec<(usize, f32)> = systems
            .iter()
            .enumerate()
            .filter(|(_, system)| system.weather_occluded() && system.is_world())
            .filter_map(|(index, system)| system.weather_tile().map(|[_, far]| (index, far)))
            .collect();
        let Some(widest) = occluding.iter().map(|&(_, far)| far * 1.5).reduce(f32::max) else { return };
        let mut map = OcclusionMap::new(shelter, frame.eye, widest);
        for &(index, _) in &occluding {
            self.field.shelter_particles(index, |p| map.sheltered(std::array::from_fn(|k| p[k] + frame.eye[k])));
        }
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
        if self.flight.is_some() {
            self.advance_flight(time, local);
            return;
        }
        // The systems run in the placement's space; a world system's gravity
        // and self-acceleration are the world's (`FieldWorld`).
        self.field.world = field_world_of(&self.transform);
        self.field.surface = self.surface.clone();
        let values = &self.values;
        let bones = self.bones.as_deref().map(Vec::as_slice);
        self.field.advance(&self.systems, |object| values.get(&object), &mut self.onsets, SimFrame { bones, eye: local, time, load: self.load }, self.ground);
        self.time = time;
    }

    /// A projectile's set ([`SetFlight`]) to `time`: the flight its slot
    /// shows then, run on the flight's own clock from when it was fired,
    /// its systems on the flight's pose; a new flight starts the field again.
    fn advance_flight(&mut self, time: f32, eye: [f32; 3]) {
        use blam_sim::effects::effects::projectiles::FlightPose;
        let Some(flight) = self.flight.as_mut() else { return };
        flight.current = flight.at(time);
        self.time = time;
        let Some((index, shown)) = flight.current.clone() else { return };
        self.field.world = field_world_of(&self.transform);
        self.field.surface = self.surface.clone();
        self.field.mover = Some(Arc::new(FlightPose(shown.clone())));
        let values = &self.values;
        let load = self.load ^ ((index as u64 + 1) << 40);
        self.field.advance(&self.systems, |object| values.get(&object), &mut self.onsets, SimFrame { bones: None, eye, time: time - shown.fired, load }, self.ground);
    }

    /// The clock its systems run and draw on, and their pose now: the
    /// level's and its bones, or a projectile's own from its firing.
    fn clock(&self) -> (f32, Option<Arc<Vec<[f32; 4]>>>) {
        match &self.flight {
            Some(flight) => match &flight.current {
                Some((_, shown)) => (self.time - shown.fired, shown.bones_at(self.time).map(Arc::new)),
                None => (self.time, None),
            },
            None => (self.time, self.bones.clone()),
        }
    }

    /// The same set following `flight` ([`SetFlight`]).
    pub(in crate::app::model_preview) fn with_flight(mut self, flight: SetFlight) -> Self {
        self.flight = Some(flight);
        self
    }

    /// The view just drawn (world space, `View::frustum`'s outward planes),
    /// which the next advance's pulses read as `c_particle_emitter::submit`'s
    /// visibility flags are read the frame after (`particles::sim`'s
    /// `onscreen`); `None` forgets it (every location on the screen).
    pub fn set_drawn_view(&mut self, planes: Option<&[[f32; 4]]>) {
        self.field.seen = planes.map(|planes| planes.iter().map(|plane| local_plane(&self.transform, *plane)).collect());
    }

    /// The current performance throttle's particle terms (`ParticleThrottle`).
    pub fn set_throttle(&mut self, throttle: blam_sim::effects::particles::ParticleThrottle) {
        self.field.throttle = throttle;
    }

    /// The observer's field-of-view scale for the LOD distance
    /// (`FieldOfViewScale`), from the view the next advance runs for.
    pub fn set_field_of_view(&mut self, scale: blam_sim::effects::particles::FieldOfViewScale) {
        self.field.field_of_view = scale;
    }

    /// Run everything to `time` seen from `still_eye` off its place (whole
    /// detail for unset LODs).
    pub fn advance_still(&mut self, time: f32) {
        let eye = self.still_eye_point();
        self.advance_to(time, eye);
    }

    /// The world point [`Self::advance_still`] sees it from.
    pub(in crate::app::model_preview) fn still_eye_point(&self) -> [f32; 3] {
        let origin = self.origin();
        std::array::from_fn(|k| origin[k] + self.still_eye[k])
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
        let (_, posed) = self.clock();
        let bones = posed.as_deref().map(Vec::as_slice);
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
        let (clock, posed) = self.clock();
        let bones = posed.as_deref().map(Vec::as_slice);
        let mut out = Vec::with_capacity(self.systems.len());
        for (index, system) in self.systems.iter().enumerate() {
            if system.look.material.is_some() || !self.shown.get(index).copied().unwrap_or(true) {
                out.push(SystemQuads { system: index, distance: 0.0, corners: Vec::new() });
                continue;
            }
            let values = self.values.get(&system.object);
            let onset = self.onsets.of(system.object, system.scale_name(), values, clock);
            let draw = ParticleDraw { values, bones, view: &local, lighting: &self.lighting, time: clock, onset, stops: self.stops, diffuse: self.diffuse };
            let mut corners = self.field.vertices(index, system, draw);
            // Halo 2's lit particles (`add_particle`): twice the system's
            // colour, clamped.
            if system.look.h2_lighting.iter().any(|&on| on) {
                let tint = blam_sim::effects::particles::h2_system_color(system.look.h2_lighting, self.h2_radiosity[0], self.h2_radiosity[1]);
                for corner in &mut corners {
                    for k in 0..3 {
                        corner.color[k] = (corner.color[k] * 2.0 * tint[k]).clamp(0.0, 1.0);
                    }
                }
            }
            // The sort distance is the local one scaled back to the world's
            // (a placement turns and scales uniformly).
            let distance = self.field.distance(index, system, bones, &local) * if identity { 1.0 } else { scale };
            if !identity {
                for corner in &mut corners {
                    place_corner(&self.transform, corner);
                }
            }
            let look = &system.look;
            if let Some(exposure) = self.exposure {
                let scale = view_exposure_scale(look, exposure);
                if scale != 1.0 {
                    for corner in &mut corners {
                        corner.color[..3].iter_mut().for_each(|channel| *channel *= scale);
                    }
                }
            }
            if let Some(atmosphere) = self.atmosphere.as_ref().filter(|_| look.shader.fog) {
                // `inscatter * v_exposure.x`, whatever the blend.
                let exposure = match self.exposure {
                    Some([exposure, _]) if look.exposed && !look.later_look => exposure,
                    _ => particle_exposure(Gen3Blend::AlphaBlend, look.exposed, look.later_look, self.stops),
                };
                for corner in &mut corners {
                    fog_corner(atmosphere, view.eye, exposure, corner);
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
    pub(in crate::app::model_preview) fn live_emitters(&mut self, index: usize, view: &ViewFrame) -> Vec<blam_sim::effects::particles::LiveEmitter> {
        let Some(system) = self.systems.get(index).filter(|_| self.drawn(index)) else { return Vec::new() };
        let local = self.local_view(view);
        let values = self.values.get(&system.object);
        let (clock, posed) = self.clock();
        let onset = self.onsets.of(system.object, system.scale_name(), values, clock);
        let bones = posed.as_deref().map(Vec::as_slice);
        let at = blam_sim::effects::particles::LiveFrame { values, bones, view: &local, time: clock, onset };
        self.field.live_emitters(index, system, at)
    }
}

/// The particle terms of a level's current performance throttle, as
/// `c_performance_throttles::update_current_performance_throttles` picks it
/// for one view (Ares `rasterizer_performance_throttles.cpp:127`; Halo 4 MCC
/// tag_test `sub_1408883E0`): entry 0 of the scenario's `performance
/// throttles`, else of `globals\globals`' rasterizer globals' `default
/// performance throttles`, else the built-in entry 0 (Halo 3: flags 0, scale
/// 1, Ares `m_default_throttles[0]`; Halo 4: the same, MCC 0x142492EB0: so
/// [`ParticleThrottle::NONE`]; Reach's built-in table not read, taken as
/// the same). Halo 4's `disable particles continue offscreen` is read where
/// the layout has it.
///
/// The scale is MCC's ([`mcc_effect_lod_distance_scale`]) for `game`.
pub fn level_particle_throttle(reader: &crate::app::model_preview::load::TagReader, scenario: &str, game: crate::core::game::GameId) -> blam_sim::effects::particles::ParticleThrottle {
    use blam_sim::tag_files::tag_fields::elements;
    use blam_sim::tag_files::tag_fields::has_flag;
    use blam_sim::effects::particles::ParticleThrottle;
    let Some(tag) = level_throttles_tag(reader, scenario) else { return ParticleThrottle::NONE };
    let Some(first) = elements(tag.root(), "Performance Throttles").into_iter().next() else { return ParticleThrottle::NONE };
    let scale = mcc_effect_lod_distance_scale(game, first.read_real("effect lod distance scale").unwrap_or(1.0));
    ParticleThrottle::of(scale, has_flag(first, "flags", "disable particles continue offscreen"))
}

/// MCC's video setting the effect LOD scale is drawn at: 2, the default
/// (Halo 3 `0x182D3A24C`, Reach `0x1829F5908`: `0x02020202`) and highest.
pub const MCC_EFFECTS_SETTING: u8 = 2;

/// The throttle's `effect lod distance scale` as MCC draws it: Halo 3 MCC
/// (`performance_throttles_apply_video_settings_mcc` `0x1800D862C`, field
/// +12) and Reach MCC (`sub_18003AEF8`, +12) multiply it by 0.5, 1 or 3 for
/// setting 0, 1 or 2 and keep it in [0, 8]: the tags' 1 is 3, so particle
/// LOD distances reach 3 times as far. ODST, Halo 4 and Halo 2 Anniversary
/// multiplayer: as the tag holds it (their MCC game DLLs are not on hand;
/// Halo 4's tag_test copies the throttle unchanged, `sub_1408883E0`, and
/// H2AMP's MCC Sapien the same way, `sub_140C098A0`).
#[allow(clippy::manual_clamp, reason = "max then min sends NaN to the lower bound; clamp would keep it NaN")]
pub fn mcc_effect_lod_distance_scale(game: crate::core::game::GameId, tag: f32) -> f32 {
    use crate::core::game::GameId;
    match game {
        GameId::Halo3 | GameId::HaloReach => {
            let f = match MCC_EFFECTS_SETTING {
                0 => 0.5,
                2 => 3.0,
                _ => 1.0,
            };
            (tag * f).max(0.0).min(8.0)
        }
        _ => tag,
    }
}

/// The level's `performance_throttles` tag as
/// `update_current_performance_throttles` finds it: the scenario's
/// `performance throttles`, else `globals\globals`' rasterizer globals'
/// `default performance throttles` ([`level_particle_throttle`]).
pub fn level_throttles_tag(reader: &crate::app::model_preview::load::TagReader, scenario: &str) -> Option<std::sync::Arc<blam_tags::TagFile>> {
    let tag_at = |path: Option<String>| path.filter(|path| !path.is_empty()).and_then(|path| reader.load(&path, "performance_throttles", *b"perf").ok());
    let from_scenario = reader.load(scenario, "scenario", *b"scnr").ok().and_then(|tag| tag.root().read_tag_ref_path("performance throttles"));
    tag_at(from_scenario).or_else(|| {
        let globals = reader.load("globals\\globals", "globals", *b"matg").ok()?;
        let rasterizer = globals.root().read_tag_ref_path("rasterizer_globals_ref").filter(|path| !path.is_empty())?;
        let rasterizer = reader.load(&rasterizer, "rasterizer_globals", *b"rasg").ok()?;
        tag_at(rasterizer.root().read_tag_ref_path("default performance throttles"))
    })
}

/// A real of the level's current throttle (entry 0, one view), as the tag
/// holds it (before MCC's video settings); `None` with no throttle tag.
pub fn level_throttle_real(reader: &crate::app::model_preview::load::TagReader, scenario: &str, field: &str) -> Option<f32> {
    let tag = level_throttles_tag(reader, scenario)?;
    let first = blam_sim::tag_files::tag_fields::elements(tag.root(), "Performance Throttles").into_iter().next()?;
    first.read_real(field)
}

/// A world plane `(n, d)` (`n·p − d`, outward) in the space `transform`
/// carries into the world: `(Aᵀn, d − n·t)` over `|Aᵀn|`, so distances come
/// out in that space's units.
fn local_plane(transform: &[f32; 12], plane: [f32; 4]) -> [f32; 4] {
    let n = [plane[0], plane[1], plane[2]];
    let column = |c: usize| [transform[3 * c], transform[3 * c + 1], transform[3 * c + 2]];
    let local = [dot(column(0), n), dot(column(1), n), dot(column(2), n)];
    let size = length(local).max(1e-12);
    let d = plane[3] - dot(n, [transform[9], transform[10], transform[11]]);
    [local[0] / size, local[1] / size, local[2] / size, d / size]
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

    /// With the Reach and Halo 3 kits: a level's throttle is entry 0 of its
    /// scenario's `performance throttles` (`level_particle_throttle`).
    /// Reach's ff45_corvette sets `effect lod distance scale` 0.9, so its
    /// LOD distances read 1/0.9 as far; riverworld's entry 0 is 1, as is the
    /// rasterizer globals' default a scenario without one falls back to (the
    /// controls: a different answer from the same reader).
    #[test]
    fn a_levels_particle_throttle_is_its_scenarios_first_entry() {
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::app::model_preview::load::TagReader;
        use blam_sim::effects::particles::ParticleThrottle;
        use crate::core::game::GameId;
        if let Some(root) = kit_root(GameId::HaloReach) {
            let source = kit_source_at(&root, GameId::HaloReach);
            let reader = TagReader::new(&source);
            let corvette = level_particle_throttle(&reader, "levels\\firefight\\ff45_corvette\\ff45_corvette", GameId::HaloReach);
            assert!((corvette.lod_distance_scale - 1.0 / (0.9 * 3.0)).abs() < 1e-4, "{corvette:?}");
            assert!(!corvette.continue_offscreen_disabled, "Reach's throttles have no such flag");
            assert_eq!(level_particle_throttle(&reader, "levels\\no_such\\level", GameId::HaloReach), ParticleThrottle::of(3.0, false), "the control: the rasterizer default's entry 0, at MCC's 3");
        }
        if let Some(root) = kit_root(GameId::Halo3) {
            let source = kit_source_at(&root, GameId::Halo3);
            let reader = TagReader::new(&source);
            assert_eq!(level_particle_throttle(&reader, "levels\\multi\\riverworld\\riverworld", GameId::Halo3), ParticleThrottle::of(3.0, false), "riverworld's entry 0 is 1, MCC's 3");
        }
    }

    /// With the Reach kit: the level throttle's reals are the scenario's
    /// own entry 0. m05 sets `decorator fade dist scale` 7 (MCC: ×3 into
    /// [0, 8] = 8), m70 0.95; the control: a scenario without one falls back
    /// to the rasterizer globals' default (1).
    #[test]
    fn a_levels_throttle_reals_are_its_scenarios() {
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::app::model_preview::load::TagReader;
        use crate::app::model_preview::next::games::reach::decorators::{MCC_VIDEO_SETTING, mcc_decorator_throttle};
        use crate::core::game::GameId;
        let Some(root) = kit_root(GameId::HaloReach) else { return };
        let source = kit_source_at(&root, GameId::HaloReach);
        let reader = TagReader::new(&source);
        let field = "decorator fade dist scale";
        assert_eq!(level_throttle_real(&reader, "levels\\solo\\m05\\m05", field), Some(7.0));
        assert_eq!(mcc_decorator_throttle(7.0, MCC_VIDEO_SETTING), 8.0);
        assert_eq!(level_throttle_real(&reader, "levels\\solo\\m70\\m70", field), Some(0.95));
        assert_eq!(level_throttle_real(&reader, "levels\\no_such\\level", field), Some(1.0), "the control: the default throttle");
    }

    /// MCC's effect LOD scale: Halo 3's and Reach's tag 1 is 3 at the
    /// default setting, 4 clamps to 8, 0 stays 0; the controls: Halo 4 and
    /// ODST keep the tag's, and setting 1 would too.
    #[test]
    fn the_effect_lod_scale_is_mccs() {
        use crate::core::game::GameId;
        assert_eq!(mcc_effect_lod_distance_scale(GameId::Halo3, 1.0), 3.0);
        assert_eq!(mcc_effect_lod_distance_scale(GameId::HaloReach, 0.9), 0.9 * 3.0);
        assert_eq!(mcc_effect_lod_distance_scale(GameId::HaloReach, 4.0), 8.0);
        assert_eq!(mcc_effect_lod_distance_scale(GameId::Halo3, 0.0), 0.0);
        assert_eq!(mcc_effect_lod_distance_scale(GameId::Halo4, 0.5), 0.5, "control: Halo 4 unscaled");
        // H2AMP's throttle copy (MCC Sapien `sub_140C098A0`) is Halo 4's.
        assert_eq!(mcc_effect_lod_distance_scale(GameId::Halo2Amp, 0.5), 0.5, "H2AMP unscaled");
        assert_eq!(mcc_effect_lod_distance_scale(GameId::Halo3Odst, 1.0), 1.0, "control: ODST unscaled");
    }

    /// A Halo 3 look's corners, built at the object preview's fixed exposure,
    /// stand at the view's in a level: an `add_src_times_srcalpha` spark at
    /// `V_ILLUM_EXPOSURE`, an alpha-blended steam puff at `v_exposure.x`, a
    /// multiply at neither. s3d_turf's metered view (about 3 stops, render
    /// exposure 5.4) drew its particles eight times too dark against the
    /// level, as grey streaks. Controls: an unexposed (Halo 2) look and a
    /// Reach look keep theirs.
    #[test]
    fn halo3_particles_stand_at_the_views_exposure() {
        use crate::app::model_preview::gen3::probe::H3_RENDER_EXPOSURE;
        let look = |blend: Gen3Blend, exposed: bool, later: bool| ParticleLook {
            exposed,
            later_look: later,
            shader: Arc::new(SpriteShader::plain(blend)),
            ..ParticleLook::for_test()
        };
        let terms = [5.4, 2.7];
        let spark = view_exposure_scale(&look(Gen3Blend::AddSrcTimesSrcAlpha, true, false), terms);
        let steam = view_exposure_scale(&look(Gen3Blend::AlphaBlend, true, false), terms);
        assert!((spark * H3_RENDER_EXPOSURE - 2.7).abs() < 1e-5, "the spark at V_ILLUM_EXPOSURE: {spark}");
        assert!((steam * H3_RENDER_EXPOSURE - 5.4).abs() < 1e-5, "the steam at v_exposure.x: {steam}");
        assert_eq!(view_exposure_scale(&look(Gen3Blend::Multiply, true, false), terms), 1.0, "a multiply is not exposed");
        assert_eq!(view_exposure_scale(&look(Gen3Blend::AlphaBlend, false, false), terms), 1.0, "control: unexposed");
        assert_eq!(view_exposure_scale(&look(Gen3Blend::AlphaBlend, true, true), terms), 1.0, "control: Reach's");
    }

    /// `fog` `on` (s3d_turf's steam and smoke): a corner twenty units off
    /// in a haze is dimmed by the extinction and gains the in-scatter at the
    /// exposure, the CPU `compute_scattering` the level's lit passes use;
    /// with the atmosphere disabled (`disable_atmosphere`, constant 1's w
    /// below 0) it is left as it was. Control for the sums: extinction and
    /// in-scatter recomputed here directly.
    #[test]
    fn a_fogged_corner_dims_and_gains_the_inscatter() {
        use crate::app::model_preview::next::games::halo3::atmosphere::{DISABLED, WeightedAtmosphere, atmosphere_constants};
        let haze = atmosphere_constants(&WeightedAtmosphere {
            enabled: true,
            sun_intensity: [2.0, 1.8, 1.5],
            sun_direction: [0.3, 0.2, -0.9],
            max_fog_thickness: 500.0,
            beta_m: [0.004, 0.004, 0.004],
            beta_p: [0.002, 0.003, 0.005],
            beta_m_angular: [0.001; 3],
            beta_p_angular: [0.0005; 3],
            heyey_greenstein: 0.2,
            mie_height: 30.0,
            rayleigh_height: 80.0,
            ..WeightedAtmosphere::default()
        });
        let eye = [0.0, 0.0, 2.0];
        let start = ParticleCorner { place: [20.0, 0.0, 3.0], color: [0.5, 0.6, 0.7, 0.4], ..ParticleCorner::default() };
        let mut fogged = start;
        fog_corner(&haze, eye, 0.75, &mut fogged);
        let (extinction, inscatter) = compute_scattering(&haze, eye, start.place);
        println!("extinction {extinction:?}, inscatter {inscatter:?}");
        for k in 0..3 {
            assert!(extinction[k] < 1.0 && inscatter[k] > 0.0, "the haze fogs channel {k}");
            assert_eq!(fogged.color[k], start.color[k] * extinction[k]);
            assert_eq!(fogged.add[k], inscatter[k] * 0.75);
        }
        assert_eq!(fogged.color[3], start.color[3], "alpha is not fogged");
        let mut clear = start;
        fog_corner(&DISABLED, eye, 0.75, &mut clear);
        assert_eq!((clear.color, clear.add), (start.color, [0.0; 3]), "control: no atmosphere, no fog");
    }
    use crate::app::model_preview::next::camera::FreeCamera;
    use blam_sim::math::bounds::scale_translation;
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
        use crate::app::model_preview::gen3::probe::DEFAULT_PROBE;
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

    /// A still sees a set from five units up while every system is whole
    /// there; a system whose band ends short of five units brings the eye
    /// into the bands' meeting (control: the same systems without that band
    /// stay at five units).
    #[test]
    fn a_still_comes_in_for_a_short_lod_band() {
        let system = |lod: Option<[f32; 4]>| Arc::new(ParticleSystem::for_test(0, "", Vec::new()).with_lod(lod));
        let wide = system(Some([0.0, 20.0, 1.0, 10.0]));
        let short = system(Some([0.0, 5.0, 1.0, 3.0]));
        assert_eq!(still_eye_for(&[Arc::clone(&wide), system(None)]), STILL_EYE_OFFSET, "control: whole at five units");
        let eye = still_eye_for(&[Arc::clone(&wide), Arc::clone(&short)]);
        assert_eq!(eye, [0.0, 0.0, 1.5], "the middle of [1, 2]");
        for band in [&wide, &short] {
            assert_eq!(lod_amount(band.lod_band(), eye[2]), 1.0);
        }
        assert_eq!(lod_amount(short.lod_band(), STILL_EYE_OFFSET[2]), 0.0, "five units is past the short band");
        // Bands that never meet: the eye goes where most detail is left.
        let far = system(Some([10.0, 30.0, 1.0, 1.0]));
        let eye = still_eye_for(&[Arc::clone(&short), Arc::clone(&far), system(Some([10.0, 40.0, 1.0, 1.0]))]);
        assert!(eye[2] > 11.0, "two of three whole: {eye:?}");
    }

    /// F15-LIFT: Halo 3 cyberdyne's air lifts
    /// (`levels\multi\cyberdyne\fx\airlift\airlift`) draw their rising sparks (system 1, `spark_ember`, LOD out 5
    /// feather 3) in a still; control: the same set seen from five units up
    /// starts none.
    #[test]
    fn cyberdyne_lift_sparks_start_in_a_still() {
        use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/cyberdyne/cyberdyne.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\cyberdyne\\cyberdyne", None, &CreationOptions::default()).expect("cyberdyne loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3);
        let lifts: Vec<ParticleSet> = loader.sets(&level, STILL_TIME, None).into_iter().filter(|set| set.name.to_ascii_lowercase().contains("airlift")).collect();
        assert_eq!(lifts.len(), 2, "two lifts; notes {:?}", loader.notes);
        let sparks = |set: &mut ParticleSet| {
            let origin = set.origin();
            let eye = [origin[0] + 1.5, origin[1] + 0.8, origin[2] + 1.2];
            let forward = normalize([origin[0] - eye[0], origin[1] - eye[1], origin[2] + 1.0 - eye[2]]);
            let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
            let view = ViewFrame { eye, forward, right, up: cross(right, forward) };
            set.quads(&view).into_iter().find(|quads| quads.system == 1).map_or(0, |quads| quads.corner_count())
        };
        for mut set in lifts {
            println!("{}: still eye {:?}", set.name, set.still_eye);
            assert!(set.still_eye[2] < 5.0, "{}: comes in for the sparks", set.name);
            let ours = sparks(&mut set);
            let mut control = ParticleSet::new(set.name.clone(), set.systems.clone(), set.transform);
            control.load = set.load;
            control.still_eye = STILL_EYE_OFFSET;
            control.advance_still(STILL_TIME);
            let theirs = sparks(&mut control);
            println!("{}: spark corners {ours}, from five units {theirs}", set.name);
            assert!(ours > 0, "{}: sparks drawn", set.name);
            assert_eq!(theirs, 0, "{}: control, five units up starts none", set.name);
        }
    }

    /// F15-LIFT, live: a cyberdyne lift set run frame by frame (the level
    /// view's `advance_level`, Animate on) with the eye far (the spawn's
    /// distance) for three seconds and then two units off for three starts
    /// its sparks once the eye is near; control: near the whole time.
    #[test]
    fn cyberdyne_lift_sparks_start_when_the_live_eye_comes_near() {
        use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/cyberdyne/cyberdyne.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\cyberdyne\\cyberdyne", None, &CreationOptions::default()).expect("cyberdyne loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3);
        let lift = loader.sets(&level, STILL_TIME, None).into_iter().find(|set| set.name.to_ascii_lowercase().contains("airlift")).expect("a lift");
        let origin = lift.origin();
        let near = [-15.63, 11.66, 0.04];
        let far = [origin[0] + 40.0, origin[1], origin[2] + 5.0];
        let sparks = |set: &mut ParticleSet| {
            let forward = normalize([origin[0] - near[0], origin[1] - near[1], origin[2] + 1.0 - near[2]]);
            let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
            let view = ViewFrame { eye: near, forward, right, up: cross(right, forward) };
            set.quads(&view).into_iter().find(|quads| quads.system == 1).map_or(0, |quads| quads.corner_count())
        };
        let run = |first: [f32; 3]| {
            let mut set = ParticleSet::new(lift.name.clone(), lift.systems.clone(), lift.transform);
            set.load = lift.load;
            set.advance_still(STILL_TIME);
            let mut counts = Vec::new();
            for frame in 1..=360 {
                let eye = if frame <= 180 { first } else { near };
                set.advance_to(STILL_TIME + frame as f32 / 60.0, eye);
                if frame == 180 || frame == 360 {
                    counts.push(sparks(&mut set));
                }
            }
            counts
        };
        let ours = run(far);
        let control = run(near);
        println!("far then near: {ours:?}; near throughout: {control:?}");
        assert!(control[0] > 0 && control[1] > 0, "control: near, sparks throughout");
        assert!(ours[1] > 0, "sparks once the eye comes near");
    }

    /// A still is the same every time: riverworld's sets, made twice by the
    /// loader and each asked for its quads twice from the spawn looking up
    /// (`riverworld_sky_and_objects_toggle_off`'s camera), give the same
    /// corners. Prints the sets [`still_eye_for`] brings in from five units.
    #[test]
    fn riverworld_stills_are_the_same_every_time() {
        use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
        use crate::app::model_preview::next::level::halo3_compose::HALO3_EFFECT_OBJECTS;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\riverworld\\riverworld", None, &CreationOptions::default()).expect("riverworld loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let make = || EffectSceneryLoader::new(&source, GameId::Halo3).with_objects(HALO3_EFFECT_OBJECTS).sets(&level, STILL_TIME, None);
        let (mut first, mut second) = (make(), make());
        assert_eq!(first.len(), second.len());
        let corners = |set: &mut ParticleSet, eye: [f32; 3]| {
            let forward = normalize([0.0, 1.0, 0.5]);
            let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
            let view = ViewFrame { eye, forward, right, up: cross(right, forward) };
            set.quads(&view).into_iter().map(|quads| quads.corners.iter().map(|c| format!("{:?}", c.place)).collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        let mut nearer = Vec::new();
        for (a, b) in first.iter_mut().zip(second.iter_mut()) {
            if a.still_eye != STILL_EYE_OFFSET {
                nearer.push((a.name.clone(), a.still_eye[2]));
            }
            let eye = a.origin();
            let eye = [eye[0] + 3.0, eye[1] - 6.0, eye[2] + 1.0];
            let once = corners(a, eye);
            a.advance_to(STILL_TIME, eye);
            let twice = corners(a, eye);
            let other = corners(b, eye);
            assert_eq!(once, twice, "{}: the same set asked twice", a.name);
            assert_eq!(once, other, "{}: the same set made twice", a.name);
        }
        println!("riverworld: {} sets; brought in from five units: {nearer:?}", first.len());
    }

    /// s3d_turf's `sparks_large` (placement 628) just after a burst, seen
    /// from the user's camera above it (11.12, -4.60, 6.02): each system's
    /// quads measured as drawn, their long side over their short. The orange
    /// sparks (`environment_spark_orange`, `parallel to direction` on a
    /// 128×64 `spark_long`, aspect 0.25 to 5 over the age) are long streaks
    /// along their velocity, as `particle_render.hlsl`'s `billboard_basis`
    /// and `planar_pos.x *= aspect` make them. Control: the ember
    /// (`spark_ember`, screen facing) is about square. Prints every system.
    #[test]
    fn s3d_turf_sparks_draw_as_streaks() {
        use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
        use crate::app::model_preview::next::level::halo3_compose::HALO3_EFFECT_OBJECTS;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/s3d_turf/s3d_turf.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\s3d_turf\\s3d_turf", None, &CreationOptions::default()).expect("the map loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3).with_objects(HALO3_EFFECT_OBJECTS);
        let mut sets = loader.sets(&level, STILL_TIME, None);
        let set = sets.iter_mut().find(|s| s.name.contains("sparks_large")).expect("the sparks' set");
        let eye = [11.12, -4.60, 6.02];
        let origin = set.origin();
        let forward = normalize(std::array::from_fn(|k| origin[k] - eye[k]));
        let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
        let view = ViewFrame { eye, forward, right, up: cross(right, forward) };
        let mut streaks = Vec::new();
        // Just after the first burst past the still (the passes are rolled
        // from the effect's seed, FX-AUDIT `effects::rolls`).
        let burst = set.systems()[0].next_pass(STILL_TIME, STILL_TIME + 10.0).expect("a burst after the still");
        for frame in 1..=12 {
            set.advance_to(burst + frame as f32 / 60.0, eye);
            let names: Vec<String> = set.systems().iter().map(|s| format!("{:?}", s.look.billboard)).collect();
            for quads in set.quads(&view) {
                let stretch: Vec<f32> = quads.corners.chunks(6).map(|q| {
                    // Two triangles: the quad's sides from its first corner.
                    let side = |a: usize, b: usize| length(std::array::from_fn(|k| q[b].place[k] - q[a].place[k]));
                    let (one, two) = (side(0, 1), side(1, 2));
                    one.max(two) / one.min(two).max(1e-6)
                }).collect();
                let mean = stretch.iter().sum::<f32>() / stretch.len().max(1) as f32;
                let bright = quads.corners.iter().map(|c| c.color[3]).fold(0.0, f32::max);
                println!("t+{frame}/60 system {} ({}): {} quads, mean long/short {mean:.2}, max alpha {bright:.3}", quads.system, names[quads.system], stretch.len());
                if quads.system == 0 && !stretch.is_empty() {
                    streaks.push(mean);
                }
            }
        }
        assert!(streaks.iter().any(|m| *m > 2.0), "the orange sparks draw as streaks: {streaks:?}");
    }

    /// The layer gives each system room from its definition: s3d_turf's
    /// `sparks_large` orange sparks burst 30 to 45 at each pass (no rate, no
    /// max count), so 46 quads. Control: a layer built between bursts sees
    /// no corner of them, which is all the old sizing went by, so the
    /// system got no part and never drew. And the burst due at the still's
    /// own moment is made (control: the same time reached in one run).
    #[test]
    fn a_burst_between_passes_still_gets_room_to_draw() {
        use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
        use crate::app::model_preview::next::level::halo3_compose::HALO3_EFFECT_OBJECTS;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use blam_sim::effects::particles::ParticleField;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/s3d_turf/s3d_turf.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\s3d_turf\\s3d_turf", None, &CreationOptions::default()).expect("the map loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3).with_objects(HALO3_EFFECT_OBJECTS);
        let mut sets = loader.sets(&level, STILL_TIME, None);
        let set = sets.iter_mut().find(|s| s.name.contains("sparks_large")).expect("the sparks' set");
        let origin = set.origin();
        let eye = [origin[0] + 3.0, origin[1], origin[2] + 1.0];
        let forward = normalize([-3.0, 0.0, -1.0]);
        let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
        let view = ViewFrame { eye, forward, right, up: cross(right, forward) };
        // A layer built between bursts (1.4 s or more into a pass, every
        // orange spark of 0.8 to 1.3 s gone; the passes are rolled from the
        // effect's seed) sees nothing of them: the old rule, sizing from
        // what was seen, gave the system no part, so it never drew a later
        // burst. The room from its definition does not depend on the moment.
        let mut between = loader.sets(&level, STILL_TIME, None).into_iter().find(|s| s.name.contains("sparks_large")).expect("the set");
        let quiet = (0..400).map(|k| STILL_TIME + k as f32 * 0.05).find(|&t| between.systems()[0].into_pass(t).is_some_and(|into| into >= 1.4)).expect("a quiet moment");
        between.advance_to(quiet, eye);
        let seen = between.quads(&view)[0].corner_count();
        let bound = ParticleField::corner_bound(&between.systems()[0]);
        println!("orange sparks: {seen} corners between bursts, room for {bound}");
        assert_eq!(seen, 0, "control: nothing to see between bursts");
        assert_eq!(bound, 46 * 6, "45 at most a burst, and one more");
        // The first burst after the still is made: run on from the still,
        // the sparks are there. Control: run straight to the same time, they
        // are too.
        let burst = set.systems()[0].next_pass(STILL_TIME, STILL_TIME + 10.0).expect("a burst after the still");
        set.advance_to(burst + 0.05, eye);
        let after_still = set.particle_count(0);
        let mut straight = sets.into_iter().find(|s| s.name.contains("sparks_large")).expect("the set");
        straight.advance_to(0.5, eye);
        straight.advance_to(burst + 0.05, eye);
        let control = straight.particle_count(0);
        println!("sparks 0.05 s past the still: {after_still}; run there in one go: {control}");
        assert!(control > 0, "control: the burst at the pass");
        assert!(after_still > 0, "the still's own burst is not lost between two runs ({control} in one)");
    }

    /// F15-TURF diagnostic: every effect scenery placement of s3d_turf,
    /// whether it is created and has a set, and per system its corners in
    /// the still and after three live seconds from three units off.
    #[test]
    fn s3d_turf_effect_census() {
        use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
        use crate::app::model_preview::next::level::halo3_compose::HALO3_EFFECT_OBJECTS;
        use blam_sim::objects::object_placement::{CreationOptions, ObjectType};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        // `BABOON_CENSUS_MAP` names another multiplayer map (s3d_edge).
        let map = std::env::var("BABOON_CENSUS_MAP").unwrap_or_else(|_| "s3d_turf".to_owned());
        let file = tags.join(format!("levels/multi/{map}/{map}.scenario"));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, &format!("levels\\multi\\{map}\\{map}"), None, &CreationOptions::default()).expect("the map loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let placed: Vec<usize> = level.scenario.placements.iter().enumerate().filter(|(_, p)| p.kind == ObjectType::EffectScenery).map(|(i, _)| i).collect();
        let created: Vec<(usize, u32)> = level.objects.iter().enumerate().filter(|(_, o)| level.scenario.placements[o.placement as usize].kind == ObjectType::EffectScenery).map(|(i, o)| (i, o.placement)).collect();
        println!("{map}: {} effect scenery placements, {} created", placed.len(), created.len());
        let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3).with_objects(HALO3_EFFECT_OBJECTS);
        let mut sets = loader.sets(&level, STILL_TIME, None);
        println!("notes {:?}", loader.notes);
        for &placement in &placed {
            let p = &level.scenario.placements[placement];
            let object = created.iter().find(|(_, at)| *at as usize == placement).map(|(i, _)| *i);
            let name = p.definition.as_ref().map_or(String::new(), |d| d.path.clone());
            let set = object.and_then(|o| sets.iter_mut().find(|s| s.object == Some(o as u32)));
            let Some(set) = set else {
                println!("placement {placement} {name} at {:?}: object {object:?}, NO SET", [p.position.x, p.position.y, p.position.z]);
                continue;
            };
            let origin = set.origin();
            let eye = [origin[0] + 3.0, origin[1], origin[2] + 1.0];
            let forward = normalize([-3.0, 0.0, 0.0]);
            let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
            let view = ViewFrame { eye, forward, right, up: cross(right, forward) };
            let still: Vec<usize> = set.quads(&view).iter().map(|q| q.corner_count()).collect();
            // `BABOON_CENSUS_TIME`: seconds past the still the live count is
            // taken at (three by default).
            let live_for: f32 = std::env::var("BABOON_CENSUS_TIME").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3.0);
            for frame in 1..=(live_for * 60.0).round() as u32 {
                set.advance_to(STILL_TIME + frame as f32 / 60.0, eye);
            }
            let live: Vec<usize> = set.quads(&view).iter().map(|q| q.corner_count()).collect();
            // `BABOON_CENSUS_DUMP=<placement>`: that set's lighting and a
            // sample of its corners (place, colour) from `BABOON_CENSUS_EYE`
            // (`x,y,z`, else three units off) looking at its place.
            if std::env::var("BABOON_CENSUS_DUMP").is_ok_and(|v| v.trim() == placement.to_string()) {
                let eye = std::env::var("BABOON_CENSUS_EYE").ok().map_or(eye, |v| {
                    let n: Vec<f32> = v.split(',').map(|n| n.trim().parse().expect("a number")).collect();
                    [n[0], n[1], n[2]]
                });
                let forward = normalize([origin[0] - eye[0], origin[1] - eye[1], origin[2] - eye[2]]);
                let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
                let view = ViewFrame { eye, forward, right, up: cross(right, forward) };
                println!("  transform {:?}", set.transform);
                println!("  lighting {:?}", &set.lighting[..3]);
                for quads in set.quads(&view) {
                    let corners = &quads.corners;
                    let mean = |k: usize| corners.iter().map(|c| c.place[k]).sum::<f32>() / corners.len().max(1) as f32;
                    println!("  system {}: {} corners, mean place {:?}", quads.system, corners.len(), [mean(0), mean(1), mean(2)]);
                    // Every sixth corner, up to `BABOON_CENSUS_CORNERS` (6).
                    let shown: usize = std::env::var("BABOON_CENSUS_CORNERS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(6);
                    for c in corners.iter().step_by(6).take(shown) {
                        println!("    place {:?} colour {:?} add {:?}", c.place, c.color, c.add);
                    }
                }
            }
            println!("placement {placement} {name} at {:?}: object {object:?}, still eye {:?}, corners still {still:?} live {live:?}", [p.position.x, p.position.y, p.position.z], set.still_eye[2]);
        }
    }
}
