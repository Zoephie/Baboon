//! Halo 3's leaf systems: a few leaves let go near a point, fall, flutter and
//! tumble on the wind that moves cloth. Nothing here touches a level.

use std::sync::Arc;

use blam_tags::TagFile;
use blam_tags::bitmap::BitmapDefinition;

use crate::app::model_preview::cloth::{SharedWind, away_from_pole, turned_about};
use crate::app::model_preview::common::fields::{elements, object_block};
use crate::app::model_preview::effects::marker_name;
use crate::app::model_preview::gen3::materials::read_gen3_bitmap;
use crate::app::model_preview::gen3::pipeline::H3_RENDER_EXPOSURE as FIXED_EXPOSURE;
use crate::app::model_preview::gen3::shaders::Gen3Blend;
use crate::app::model_preview::particles::{ParticleCorner, SpriteShader};
use crate::app::model_preview::{
    data::RenderModelPreviewMarker, common::clock::{SimClock, frame_steps}, load::TagReader,
};
use crate::app::model_preview::common::math::{cross, dot, unit_or_unchanged};
use crate::app::model_preview::common::random::{high16_over_65536, lcg_step};
use crate::core::shader_translate::SamplerKind;

/// `k_maximum_leaves_per_system`.
const MOST_LEAVES: usize = 64;
/// `game_tick_rate()`, the native 60 of Halo 3 and ODST.
const TICK_RATE: f32 = 60.0;
/// `game_tick_length()`, the most of a frame `leaf_system_update` steps by.
const TICK: f32 = 1.0 / TICK_RATE;
/// `leaf_system_update_physics`' constants.
const MOST_WIND: f32 = 0.0087;
const WIND_EXCLUSION: f32 = 150.0 * std::f32::consts::PI / 180.0;
const WIND_FRICTION: f32 = 5.0;
const PENDULUM_SLOWDOWN: f32 = 0.2;
/// `k_real_epsilon`, and `_valid_real_epsilon` for a turn worth making.
const EPSILON: f32 = 0.0001;
const SMALLEST_TURN: f32 = 0.001;
const TURNS_PER_SECOND: f32 = 0.003;
/// `C0_constant_scale`: from a light probe's first term to a color.
const PROBE_CONSTANT: f32 = 0.282_095;
/// `leaf_system_render_opaque`'s `width_to_depth_multiplier`.
const DEPTH_OF_WIDTH: f32 = 0.15;
/// How long a new system runs before it shows, at most: leaves come slowly.
const MOST_SETTLE: f32 = 60.0;

const STOPS: [f32; 4] = [-1.0, -0.34, 0.32, 1.0];
/// `k_verts`: a rough disc in y and z.
const VERTICES: [[f32; 2]; 12] = [
    [STOPS[1], STOPS[0]],
    [STOPS[2], STOPS[0]],
    [STOPS[0], STOPS[1]],
    [STOPS[1], STOPS[1]],
    [STOPS[2], STOPS[1]],
    [STOPS[3], STOPS[1]],
    [STOPS[0], STOPS[2]],
    [STOPS[1], STOPS[2]],
    [STOPS[2], STOPS[2]],
    [STOPS[3], STOPS[2]],
    [STOPS[1], STOPS[3]],
    [STOPS[2], STOPS[3]],
];
/// `k_indices`.
const TRIANGLES: [[usize; 3]; 14] = [
    [0, 2, 3],
    [3, 1, 0],
    [3, 4, 1],
    [1, 4, 5],
    [2, 6, 3],
    [3, 6, 7],
    [7, 8, 3],
    [3, 8, 4],
    [4, 8, 5],
    [5, 8, 9],
    [6, 10, 7],
    [7, 10, 8],
    [8, 10, 11],
    [11, 9, 8],
];

/// `matrix3x3_to_quaternion`, normalized, as `c_short_quaternion` stores it.
/// A leaf's orientation lives only here between ticks, always a true rotation.
fn packed(axes: [[f32; 3]; 3]) -> [i16; 4] {
    let m: [f32; 9] = std::array::from_fn(|at| axes[at / 3][at % 3]);
    let trace = m[0] + m[4] + m[8];
    let mut q = [0.0; 4];
    if trace > 0.0 {
        q[3] = (trace + 1.0).sqrt() * 0.5;
        let by = 0.25 / q[3];
        q[0] = (m[5] - m[7]) * by;
        q[1] = (m[6] - m[2]) * by;
        q[2] = (m[1] - m[3]) * by;
    } else {
        let mut i = usize::from(m[4] > m[0]);
        if m[8] > m[i * 4] {
            i = 2;
        }
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let root = ((m[i * 4] - m[j * 4] - m[k * 4]) + 1.0).sqrt() * 0.5;
        let by = 0.25 / root;
        q[i] = root;
        q[3] = (m[3 * j + k] - m[3 * k + j]) * by;
        q[j] = (m[3 * j + i] + m[3 * i + j]) * by;
        q[k] = (m[3 * k + i] + m[3 * i + k]) * by;
    }
    if q[3] < 0.0 {
        q = q.map(|part| -part);
    }
    words_of(q)
}

fn words_of(q: [f32; 4]) -> [i16; 4] {
    let length = q.iter().map(|part| part * part).sum::<f32>().sqrt();
    q.map(|part| (part / length * 32767.0) as i16)
}

/// `c_short_quaternion::get_real_matrix4x3`: `quaternion_to_matrix3x3`'s axes.
fn unpacked(words: [i16; 4]) -> [[f32; 3]; 3] {
    let [x, y, z, w] = words.map(|word| f32::from(word) / 32767.0);
    let length = x * x + y * y + z * z + w * w;
    let scale = if length <= EPSILON { 0.0 } else { 2.0 / length };
    [
        [
            1.0 - (z * z + y * y) * scale,
            (x * y + w * z) * scale,
            (x * z - w * y) * scale,
        ],
        [
            (x * y - w * z) * scale,
            1.0 - (z * z + x * x) * scale,
            (y * z + w * x) * scale,
        ],
        [
            (x * z + w * y) * scale,
            (y * z - w * x) * scale,
            1.0 - (y * y + x * x) * scale,
        ],
    ]
}

/// `normals_interpolate`.
fn normals_between(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let angle = dot(a, b).clamp(-1.0, 1.0).acos();
    let (from, axis, by) = if t <= 0.5 {
        (a, cross(a, b), angle * t)
    } else {
        (b, cross(b, a), angle * (1.0 - t))
    };
    let axis = unit_or_unchanged(axis);
    if axis == [0.0; 3] {
        from
    } else {
        unit_or_unchanged(turned_about(from, axis, by))
    }
}

/// `matrix4x3_multiply(orientation, rotation)`, for a rotation about a world
/// axis: its turn is taken in the orientation's own terms, as the game's is.
fn multiplied(axes: [[f32; 3]; 3], axis: [f32; 3], angle: f32) -> [[f32; 3]; 3] {
    const BASIS: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    BASIS.map(|column| {
        let turned = turned_about(column, axis, angle);
        std::array::from_fn(|at| (0..3).map(|row| axes[row][at] * turned[row]).sum())
    })
}

#[derive(Debug, Clone)]
struct LeafType {
    frequency: f32,
    mass: f32,
    scale: [f32; 2],
    flitteriness: f32,
    swing: f32,
    flutter_scale: f32,
    flutter_speed: f32,
    flutter_phase: f32,
    tumble: f32,
    rotation: f32,
    starting_velocity: f32,
    friction: [f32; 2],
    /// `left`, `right`, `top` and `bottom` of its sprite.
    bounds: [f32; 4],
    /// Which of the system's `looks` its sprite's image is.
    image: usize,
}

/// A `leaf_system`, at its object.
#[derive(Debug)]
pub(crate) struct H3LeavesAt {
    origin: [f32; 3],
    emission_rate: [f32; 2],
    lifetime: f32,
    wind_range: [f32; 2],
    wind_scale: f32,
    time_scale: f32,
    sphere: f32,
    cylinder: f32,
    types: Vec<LeafType>,
    /// One look per distinct image the types' sprites are cut from:
    /// `leaf_system_render_opaque` (halo3.dll 0x180893500; Ares
    /// `objects/widgets/leaf_system.cpp` 446-497) rebinds sampler 0 to the
    /// leaf type's own sprite image whenever the type changes. `None` where
    /// that image is missing from the plate.
    looks: Vec<Option<Arc<SpriteShader>>>,
}

impl H3LeavesAt {
    pub(crate) fn looks(&self) -> &[Option<Arc<SpriteShader>>] {
        &self.looks
    }

    pub(crate) fn origin(&self) -> [f32; 3] {
        self.origin
    }

    /// `c_word_quantized_position::set_real_point3d`, in `movement_bounding_box`.
    fn word_position(&self, place: [f32; 3]) -> [u16; 3] {
        let span = self.cylinder * 2.0;
        std::array::from_fn(|axis| {
            let low = self.origin[axis] - self.cylinder;
            if span > 0.0 {
                (((place[axis] - low) / span).clamp(0.0, 1.0) * 65535.0) as u16
            } else {
                0
            }
        })
    }

    /// `c_word_quantized_position::get_real_point3d`.
    fn place_of(&self, words: [u16; 3]) -> [f32; 3] {
        let span = self.cylinder * 2.0;
        std::array::from_fn(|axis| {
            let low = self.origin[axis] - self.cylinder;
            if span > 0.0 {
                f32::from(words[axis]) / 65535.0 * span + low
            } else {
                low
            }
        })
    }

    /// Opposite corners around where leaves let go.
    pub(crate) fn emission_corners(&self) -> [[f32; 3]; 2] {
        let corner = |side: f32| std::array::from_fn(|axis| self.origin[axis] + side * self.sphere);
        [corner(-1.0), corner(1.0)]
    }
}

/// A leaf plate's sprites, its first sequence's: each one's image and its
/// left, right, top and bottom.
pub(in crate::app::model_preview) fn leaf_plate_sprites(bitmap: &TagFile) -> Vec<(i16, [f32; 4])> {
    BitmapDefinition::from_tag(bitmap)
        .sequences
        .first()
        .map_or(Vec::new(), |sequence| {
            sequence
                .sprites
                .iter()
                .map(|sprite| (sprite.bitmap_index, sprite.rect()))
                .collect()
        })
}

/// What an object's `leaf_system`s come to: at their marker, or the middle of
/// the object as `object_get_bounding_sphere` has it.
pub(in crate::app::model_preview) fn read_h3_leaves(
    reader: &TagReader,
    object: &TagFile,
    markers: &[RenderModelPreviewMarker],
    middle: [f32; 3],
) -> Vec<H3LeavesAt> {
    let group = u32::from_be_bytes(*b"lswd");
    let widgets =
        object_block(object, "widgets").map_or(Vec::new(), |holder| elements(holder, "widgets"));
    let mut systems = Vec::new();
    for widget in widgets {
        let Some((found, path)) = widget.read_tag_ref_with_group("type") else {
            continue;
        };
        if found != group || path.is_empty() {
            continue;
        }
        let Ok(tag) = reader.load(&path, "leaf_system", *b"lswd") else {
            continue;
        };
        let root = tag.root();
        let Some(plate) = root
            .read_tag_ref_path("bitmap sprite plate")
            .filter(|path| !path.is_empty())
        else {
            continue;
        };
        let bitmap = reader.load(&plate, "bitmap", *b"bitm").ok();
        let sprites = bitmap.as_deref().map_or(Vec::new(), leaf_plate_sprites);
        // The distinct images the types' sprites sit on, in first-use order.
        let mut images: Vec<i16> = Vec::new();
        let types: Vec<LeafType> = elements(root, "leaf types")
            .iter()
            .map(|leaf| {
                let real = |name: &str| leaf.read_real(name).unwrap_or(0.0);
                // A sprite index outside the first sequence draws image 0
                // whole, as the game's does.
                let sprite = leaf
                    .read_int_any("bitmap sprite index")
                    .and_then(|index| usize::try_from(index).ok())
                    .and_then(|index| sprites.get(index));
                let (bitmap_index, bounds) = sprite
                    .map_or((0, [0.0, 1.0, 0.0, 1.0]), |(index, bounds)| {
                        ((*index).max(0), *bounds)
                    });
                let image = images
                    .iter()
                    .position(|&known| known == bitmap_index)
                    .unwrap_or_else(|| {
                        images.push(bitmap_index);
                        images.len() - 1
                    });
                let scale = leaf.read_real_bounds("geometry scale");
                let friction = match leaf
                    .field("air friction XY and Z")
                    .and_then(|field| field.value())
                {
                    Some(blam_tags::TagFieldData::FractionBounds(bounds)) => {
                        [bounds.lower, bounds.upper]
                    }
                    _ => [0.0; 2],
                };
                LeafType {
                    frequency: real("frequency"),
                    mass: real("mass"),
                    scale: [scale.lower, scale.upper],
                    flitteriness: real("flitteriness"),
                    swing: real("flitteriness swing arm length"),
                    flutter_scale: real("flitteriness scale"),
                    flutter_speed: real("flitteriness speed"),
                    flutter_phase: real("flitteriness leaves phase"),
                    tumble: real("tumble scale"),
                    rotation: real("rotation scale"),
                    starting_velocity: real("starting velocity"),
                    friction,
                    bounds,
                    image,
                }
            })
            .collect();
        // An image past the plate's last is missing (the game clamps the
        // index to the image count, one past the end), and so is any that
        // will not load: its types draw nothing.
        let looks: Vec<Option<Arc<SpriteShader>>> = images
            .iter()
            .map(|&index| {
                read_gen3_bitmap(reader, &plate, index, SamplerKind::Texture2D)
                    .map(|map| Arc::new(SpriteShader::alpha_tested(Gen3Blend::AlphaBlend, map)))
            })
            .collect();
        if looks.iter().all(Option::is_none) {
            continue;
        }
        let name = marker_name(root, "marker attach name");
        let marker = markers
            .iter()
            .find(|marker| !name.is_empty() && marker.name.eq_ignore_ascii_case(&name));
        let real = |name: &str| root.read_real(name).unwrap_or(0.0);
        let bounds = |name: &str| {
            let bounds = root.read_real_bounds(name);
            [bounds.lower, bounds.upper]
        };
        systems.push(H3LeavesAt {
            origin: marker.map_or(middle, |marker| marker.position),
            emission_rate: bounds("emission rate"),
            lifetime: real("lifetime"),
            wind_range: bounds("wind min/max"),
            wind_scale: real("wind scale"),
            time_scale: real("time scale"),
            sphere: real("emissions sphere radius"),
            cylinder: real("movement cylinder radius"),
            types,
            looks,
        });
    }
    systems
}

#[derive(Debug, Clone)]
struct Leaf {
    position: [u16; 3],
    orientation: [i16; 4],
    kind: usize,
    normal: [f32; 3],
    pendulum: [f32; 3],
    velocity: [f32; 3],
    age: f32,
    rotation: u16,
}

#[derive(Debug, Clone, Default)]
struct RunningLeaves {
    leaves: Vec<Option<Leaf>>,
    next_emission: f32,
    alive: f32,
    random: u32,
}

impl RunningLeaves {
    fn next(&mut self) -> f32 {
        self.random = lcg_step(self.random);
        high16_over_65536(self.random)
    }

    fn direction(&mut self) -> [f32; 3] {
        let z = self.next() * 2.0 - 1.0;
        let (sin, cos) = (self.next() * std::f32::consts::TAU).sin_cos();
        let flat = (1.0 - z * z).max(0.0).sqrt();
        [flat * cos, flat * sin, z]
    }

    /// `leaf_system_emit`.
    fn emit(&mut self, system: &H3LeavesAt, dt: f32) {
        self.next_emission -= dt;
        let total: f32 = system.types.iter().map(|kind| kind.frequency).sum();
        if self.next_emission > 0.0 || total <= 0.0 {
            return;
        }
        let Some(slot) = self.leaves.iter().position(Option::is_none) else {
            return;
        };
        let offset = self.direction();
        let reach = system.sphere * self.next();
        let place = std::array::from_fn(|axis| system.origin[axis] + offset[axis] * reach);
        let normal = self.direction();
        let pendulum = unit_or_unchanged(cross(normal, [0.0, 0.0, 1.0]));
        let mut pick = self.next() * total;
        let mut kind = 0;
        for (at, leaf) in system.types.iter().enumerate() {
            if pick < leaf.frequency {
                kind = at;
                break;
            }
            pick -= leaf.frequency;
        }
        let leaf_type = &system.types[kind];
        let mut velocity = self.direction();
        velocity[2] -= leaf_type.mass.max(0.0);
        velocity[2] = -velocity[2].abs();
        let velocity = unit_or_unchanged(velocity).map(|axis| axis * leaf_type.starting_velocity);
        self.leaves[slot] = Some(Leaf {
            position: system.word_position(place),
            orientation: [0, 0, 0, i16::MAX],
            kind,
            normal,
            pendulum,
            velocity,
            age: 0.0,
            rotation: 0,
        });
        let [low, high] = system.emission_rate;
        self.next_emission = self.next() * (high - low) + low;
    }

    /// `leaf_system_update_physics`.
    fn update(&mut self, system: &H3LeavesAt, wind: [f32; 3], frame: f32) {
        let dt = frame * system.time_scale * frame * TICK_RATE;
        self.alive += dt;
        if dt <= 0.0 {
            return;
        }
        let strength = dot(wind, wind).sqrt() * system.wind_scale;
        let mut force = unit_or_unchanged(wind);
        force[2] = -force[2].abs();
        let direction = force;
        let [low, high] = system.wind_range;
        let strength = if low != 0.0 || high != 0.0 {
            strength.max(low).min(high)
        } else {
            strength
        };
        let force = force.map(|axis| axis * dt * strength * 30.0);
        let force = away_from_pole([0.0, 0.0, 1.0], WIND_EXCLUSION, force);
        let share = (strength / (system.wind_scale * MOST_WIND).max(EPSILON)).clamp(0.0, 1.0);
        let alive = self.alive;
        for (index, slot) in self.leaves.iter_mut().enumerate() {
            let Some(leaf) = slot else {
                continue;
            };
            // The kind was the system's when the leaf fell; a system swapped
            // under it since may have fewer.
            let Some(kind) = system.types.get(leaf.kind) else {
                continue;
            };
            let mut axes = unpacked(leaf.orientation);
            let place = system.place_of(leaf.position);
            let facing = unit_or_unchanged(leaf.velocity);
            // `velocity_scale` is still last tick's when the tumble reads it.
            let speed = dot(leaf.velocity, leaf.velocity).sqrt();
            leaf.normal = normals_between(leaf.normal, direction, dt);
            let [flat, fall] = kind.friction;
            for axis in 0..2 {
                leaf.velocity[axis] =
                    WIND_FRICTION * force[axis] * flat / dt + (1.0 - flat) * leaf.velocity[axis];
            }
            leaf.velocity[2] =
                WIND_FRICTION * force[2] * fall / dt + (1.0 - fall) * leaf.velocity[2];
            let flutter = (alive + index as f32 * kind.flutter_phase) * kind.flutter_speed;
            let age_in = (leaf.age / 2.0).clamp(0.0, 1.0);
            let mut pendulum = flutter.sin()
                * (kind.flutter_scale * 10.0)
                * ((1.0 - share) * kind.flitteriness)
                * dt
                * age_in;
            let tumbling = ((share - 0.01).clamp(0.0, 0.99) / 0.99).max(0.02);
            let tumble = 5.0 * kind.tumble * tumbling * dt * speed.clamp(0.0, 1.0);
            let mut drift = [0.0; 3];
            if pendulum.abs() > SMALLEST_TURN {
                let swing_axis = leaf.pendulum;
                if (dot(swing_axis, leaf.normal) - 1.0).abs() < EPSILON {
                    let left = [0.0, 1.0, 0.0];
                    let at_left = (dot(swing_axis, left) - 1.0).abs() < EPSILON;
                    leaf.pendulum = if at_left { [1.0, 0.0, 0.0] } else { left };
                }
                let upward = leaf.normal[2] >= 0.0;
                let mut arm = leaf.normal;
                arm[2] = arm[2].abs();
                arm = arm.map(|axis| axis * kind.swing);
                if arm[2] < PENDULUM_SLOWDOWN {
                    let slowed = arm[2] / PENDULUM_SLOWDOWN;
                    pendulum *= slowed * slowed;
                }
                let pivot: [f32; 3] = std::array::from_fn(|axis| place[axis] + arm[axis]);
                let mut swung = turned_about(arm, swing_axis, pendulum);
                if (swung[2] - 1.0).abs() < EPSILON {
                    swung = turned_about(swung, swing_axis, pendulum);
                }
                let hung: [f32; 3] = std::array::from_fn(|axis| pivot[axis] - swung[axis]);
                drift = std::array::from_fn(|axis| hung[axis] - place[axis]);
                let mut normal =
                    unit_or_unchanged(std::array::from_fn(|axis| pivot[axis] - hung[axis]));
                normal[2] *= if upward { 1.0 } else { -1.0 };
                leaf.normal = normal;
                let desired = normals_between(axes[0], normal, (1.0 - share) * dt);
                let axis = unit_or_unchanged(cross(axes[0], desired));
                if axis != [0.0; 3] {
                    let angle = dot(axes[0], desired).clamp(-1.0, 1.0).acos();
                    axes = multiplied(axes, axis, angle);
                }
            }
            if tumble > 0.0 {
                let across = unit_or_unchanged(cross([0.0, 0.0, 1.0], facing));
                let across = if across == [0.0; 3] {
                    [0.0, 1.0, 0.0]
                } else {
                    across
                };
                axes = multiplied(axes, across, tumble);
            }
            if kind.rotation > 0.0 {
                let step = dt * share * TURNS_PER_SECOND * f32::from(u16::MAX) * kind.rotation;
                leaf.rotation = leaf.rotation.wrapping_add(step as u16);
                let turn = f32::from(leaf.rotation) / f32::from(u16::MAX) * std::f32::consts::TAU;
                axes[1] = turned_about(axes[1], axes[0], turn);
                axes[2] = turned_about(axes[2], axes[0], turn);
            }
            leaf.orientation = packed(axes);
            leaf.velocity[2] -= kind.mass;
            for axis in 0..3 {
                leaf.velocity[axis] += force[axis];
            }
            let moved =
                std::array::from_fn(|axis| place[axis] + leaf.velocity[axis] * dt + drift[axis]);
            leaf.position = system.word_position(moved);
        }
    }

    /// `leaf_system_cleanup`.
    fn clean_up(&mut self, system: &H3LeavesAt, dt: f32) {
        for slot in &mut self.leaves {
            if let Some(leaf) = slot {
                leaf.age += dt;
                if leaf.age >= system.lifetime {
                    *slot = None;
                }
            }
        }
    }
}

/// What a slot keeps of its leaves from frame to frame.
#[derive(Debug, Clone, Default)]
pub(crate) struct H3LeafField {
    wind: SharedWind,
    clock: SimClock,
    /// The game's time, in seconds, that the wind's clock reads.
    seconds: f32,
    running: Vec<RunningLeaves>,
}

impl H3LeafField {
    pub(crate) fn advance(&mut self, systems: &[Arc<H3LeavesAt>], time: f32, load: u64) {
        if self.clock.needs_reset(time, load) {
            self.running = (0..systems.len())
                .map(|at| RunningLeaves {
                    leaves: vec![None; MOST_LEAVES],
                    random: at as u32 * 977 + 1,
                    ..Default::default()
                })
                .collect();
            let settle = systems
                .iter()
                .map(|system| system.lifetime)
                .fold(0.0, f32::max)
                .min(MOST_SETTLE);
            self.clock.start(time - settle);
        }
        // `widgets_update` runs `leaf_system_update` each frame, by the frame's time.
        let now = self.clock.resume(time, MOST_SETTLE);
        for step in frame_steps(now, time) {
            let dt = step.clamp(0.0001, TICK);
            self.seconds += step;
            // `cloth_update_wind`'s clock counts the 30-a-second ticks it was authored at.
            let wind = self.wind.step(self.seconds * 30.0);
            for (system, running) in systems.iter().zip(&mut self.running) {
                running.emit(system, dt);
                running.update(system, wind, dt);
                running.clean_up(system, dt);
            }
        }
        self.clock.record(time);
    }

    /// `leaf_system_render_opaque`'s triangles for the leaves whose type's
    /// sprite sits on `look`'s image.
    pub(crate) fn vertices(
        &self,
        index: usize,
        system: &H3LeavesAt,
        lighting: &[[f32; 4]; 10],
        look: usize,
    ) -> Vec<ParticleCorner> {
        let mut vertices = Vec::new();
        let Some(running) = self.running.get(index) else {
            return vertices;
        };
        let [red, green, blue] =
            [0, 1, 2].map(|channel| lighting[0][channel] * PROBE_CONSTANT * FIXED_EXPOSURE);
        for (at, leaf) in running.leaves.iter().enumerate() {
            let Some(leaf) = leaf else {
                continue;
            };
            // The kind was the system's when the leaf fell; a system swapped
            // under it since may have fewer.
            let Some(kind) = system.types.get(leaf.kind) else {
                continue;
            };
            if kind.image != look {
                continue;
            }
            let axes = unpacked(leaf.orientation);
            let place = system.place_of(leaf.position);
            let mut random = (at as u32).wrapping_mul(2_362_187);
            let mut next = || {
                random = lcg_step(random);
                high16_over_65536(random)
            };
            let [low, high] = kind.scale;
            let size = if low != 0.0 && high != 0.0 {
                low + next() * (high - low)
            } else {
                0.02
            };
            // An array, mapped in order so the random draws come as before.
            let places: [[f32; 3]; VERTICES.len()] = VERTICES.map(|[y, z]| {
                let depth = (next() * 2.0 - 1.0) * size * DEPTH_OF_WIDTH;
                std::array::from_fn(|axis| {
                    place[axis]
                        + axes[0][axis] * depth
                        + axes[1][axis] * y * size
                        + axes[2][axis] * z * size
                })
            });
            let [left, right, top, bottom] = kind.bounds;
            for corner in TRIANGLES.iter().flatten() {
                let [y, z] = VERTICES[*corner];
                let uv = [
                    (right - left) * (y + 1.0) * 0.5 + left,
                    (bottom - top) * (z + 1.0) * 0.5 + top,
                ];
                vertices.push(ParticleCorner {
                    place: places[*corner],
                    sprite: uv,
                    next_sprite: uv,
                    billboard: uv,
                    color: [red, green, blue, 1.0],
                    normal: axes[0],
                    ..Default::default()
                });
            }
        }
        vertices
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system() -> H3LeavesAt {
        H3LeavesAt {
            origin: [0.0, 0.0, 10.0],
            emission_rate: [0.1, 0.1],
            lifetime: 4.0,
            wind_range: [0.0, 0.0],
            wind_scale: 0.75,
            time_scale: 1.0,
            sphere: 1.0,
            cylinder: 20.0,
            types: vec![LeafType {
                frequency: 1.0,
                mass: 0.22,
                scale: [0.03, 0.04],
                flitteriness: 1.0,
                swing: 0.4,
                flutter_scale: 1.0,
                flutter_speed: 0.3,
                flutter_phase: 30.0,
                tumble: 1.5,
                rotation: 1.0,
                starting_velocity: 0.1,
                friction: [0.2, 0.0],
                bounds: [0.0, 1.0, 0.0, 1.0],
                image: 0,
            }],
            looks: vec![Some(Arc::new(SpriteShader::blank()))],
        }
    }

    /// A fresh field brought to time 0, which replays its pre-roll.
    fn run(system: &Arc<H3LeavesAt>) -> H3LeafField {
        let mut field = H3LeafField::default();
        field.advance(std::slice::from_ref(system), 0.0, 0);
        field
    }

    #[test]
    fn leaves_let_go_near_their_point_and_fall() {
        let system = Arc::new(system());
        let field = run(&system);
        let leaves: Vec<_> = field.running[0].leaves.iter().flatten().collect();
        assert!(!leaves.is_empty());
        assert!(
            leaves
                .iter()
                .any(|leaf| system.place_of(leaf.position)[2] < 10.0),
            "they have been falling a while"
        );
    }

    #[test]
    fn a_leaf_goes_when_its_lifetime_is_up() {
        let mut system = system();
        system.emission_rate = [1000.0, 1000.0];
        let mut running = RunningLeaves {
            leaves: vec![None; MOST_LEAVES],
            random: 1,
            ..Default::default()
        };
        running.emit(&system, TICK);
        assert_eq!(running.leaves.iter().flatten().count(), 1);
        running.emit(&system, TICK);
        assert_eq!(
            running.leaves.iter().flatten().count(),
            1,
            "the next waits its turn"
        );
        running.clean_up(&system, 3.9);
        assert_eq!(running.leaves.iter().flatten().count(), 1);
        running.clean_up(&system, 0.2);
        assert_eq!(running.leaves.iter().flatten().count(), 0);
    }

    /// Any word lands inside the cylinder, so being inside proves nothing:
    /// what shows the physics ran is a leaf come down to its floor.
    #[test]
    fn leaves_fall_to_the_floor_of_a_small_cylinder() {
        let mut system = system();
        system.cylinder = 0.5;
        let system = Arc::new(system);
        let field = run(&system);
        let leaves: Vec<_> = field.running[0].leaves.iter().flatten().collect();
        assert!(!leaves.is_empty());
        assert!(
            leaves.iter().any(|leaf| leaf.position[2] == 0),
            "no leaf reached the floor in the pre-roll"
        );
    }

    fn fall_after(friction: f32, ticks: usize) -> f32 {
        let mut system = system();
        system.cylinder = f32::MAX / 2.0;
        system.types[0].friction[1] = friction;
        let mut running = RunningLeaves {
            leaves: vec![None; MOST_LEAVES],
            random: 1,
            ..Default::default()
        };
        running.emit(&system, TICK);
        (0..ticks).for_each(|_| running.update(&system, [0.0; 3], TICK));
        running.leaves[0].as_ref().unwrap().velocity[2]
    }

    #[test]
    fn only_z_friction_gives_a_leaf_a_terminal_speed() {
        // Both shipped systems have none, so theirs keep gaining to the box's floor.
        assert!(fall_after(0.0, 300) < 2.0 * fall_after(0.0, 150) * 0.99);
        assert!((fall_after(0.5, 300) - fall_after(0.5, 150)).abs() < 1e-3);
    }

    #[test]
    fn the_emission_corners_surround_the_sphere_at_the_origin() {
        let [low, high] = system().emission_corners();
        assert_eq!(low, [-1.0, -1.0, 9.0]);
        assert_eq!(high, [1.0, 1.0, 11.0]);
    }

    #[test]
    fn a_leaf_stays_a_rotation_for_its_whole_life() {
        let mut system = system();
        system.emission_rate = [1.0, 2.0];
        system.lifetime = 35.0;
        system.sphere = 3.0;
        let system = Arc::new(system);
        let mut field = H3LeafField::default();
        field.advance(std::slice::from_ref(&system), 0.0, 0);
        for tick in 0..1200 {
            field.advance(std::slice::from_ref(&system), (tick + 1) as f32 * TICK, 0);
            for leaf in field.running[0].leaves.iter().flatten() {
                let axes = unpacked(leaf.orientation);
                for axis in axes {
                    assert!(
                        (dot(axis, axis) - 1.0).abs() < 1e-3,
                        "tick {tick}: {axes:?}"
                    );
                }
                assert!(dot(axes[0], axes[1]).abs() < 1e-3, "tick {tick}: {axes:?}");
            }
        }
    }

    #[test]
    fn a_rotation_survives_its_quaternion_on_every_branch() {
        let turns = [
            ([0.0, 0.0, 1.0], 0.0),
            ([0.0, 0.0, 1.0], 1.0),
            ([1.0, 0.0, 0.0], 3.0),
            ([0.0, 1.0, 0.0], 3.0),
            ([0.0, 0.0, 1.0], 3.0),
            (unit_or_unchanged([1.0, 2.0, 3.0]), 2.5),
        ];
        for (axis, angle) in turns {
            let axes = multiplied(
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                axis,
                angle,
            );
            let back = unpacked(packed(axes));
            for (got, want) in back.iter().flatten().zip(axes.iter().flatten()) {
                assert!(
                    (got - want).abs() < 1e-3,
                    "{axis:?} {angle}: {back:?} {axes:?}"
                );
            }
        }
    }

    #[test]
    fn a_skewed_matrix_comes_back_a_rotation() {
        let back = unpacked(packed([
            [1.0, 0.02, 0.0],
            [0.0, 1.0, 0.03],
            [0.01, 0.0, 1.0],
        ]));
        assert!((dot(back[0], back[0]) - 1.0).abs() < 1e-3);
        assert!(dot(back[0], back[1]).abs() < 1e-3);
    }

    #[test]
    fn a_position_is_held_to_the_box_and_truncates_to_a_word() {
        let system = system();
        assert_eq!(system.word_position([0.0, 0.0, -500.0])[2], 0);
        assert_eq!(system.word_position([0.0, 0.0, 500.0])[2], u16::MAX);
        let place = system.place_of(system.word_position([1.23456, -3.0, 10.0]));
        assert!(place[0] <= 1.23456 && 1.23456 - place[0] < 40.0 / 65535.0);
    }

    #[test]
    fn a_leaf_is_fourteen_triangles_of_its_sprite() {
        let system = Arc::new(system());
        let field = run(&system);
        let count = field.running[0].leaves.iter().flatten().count();
        let lighting = [[1.0; 4]; 10];
        let drawn = field.vertices(0, &system, &lighting, 0);
        assert_eq!(drawn.len(), count * 14 * 3);
        assert!(
            drawn
                .iter()
                .all(|vertex| vertex.sprite.iter().all(|uv| (0.0..=1.0).contains(uv)))
        );
    }

    #[test]
    fn each_leaf_draws_with_its_own_types_image() {
        let mut system = system();
        let mut second = system.types[0].clone();
        second.image = 1;
        system.types.push(second);
        system.looks.push(Some(Arc::new(SpriteShader::blank())));
        let system = Arc::new(system);
        let field = run(&system);
        let lighting = [[1.0; 4]; 10];
        let of_kind = |kind: usize| {
            field.running[0]
                .leaves
                .iter()
                .flatten()
                .filter(|leaf| leaf.kind == kind)
                .count()
        };
        assert!(of_kind(0) + of_kind(1) > 0, "the pre-roll lets leaves go");
        for look in 0..2 {
            let drawn = field.vertices(0, &system, &lighting, look);
            assert_eq!(drawn.len(), of_kind(look) * 14 * 3, "look {look}");
        }
    }

    #[test]
    fn halfway_between_normals_lies_between_them() {
        let middle = normals_between([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.5);
        assert!((middle[0] - middle[1]).abs() < 1e-5 && (dot(middle, middle) - 1.0).abs() < 1e-5);
        assert_eq!(
            normals_between([1.0, 0.0, 0.0], [1.0, 0.0, 0.0], 0.25),
            [1.0, 0.0, 0.0]
        );
    }

    #[test]
    fn a_turned_orientation_stays_square() {
        let axes = multiplied(
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            unit_or_unchanged([1.0, 2.0, 3.0]),
            0.7,
        );
        assert!((dot(axes[0], axes[0]) - 1.0).abs() < 1e-5);
        assert!(dot(axes[0], axes[1]).abs() < 1e-5);
    }
}
