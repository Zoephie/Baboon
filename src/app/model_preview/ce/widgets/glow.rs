//! Glow widgets: their markers, particles and field.

use crate::app::model_preview::{common::clock::SimClock, load::TagReader};
use crate::app::model_preview::ce::markers::CeObjectMarkers;
use super::lightning::CeLightningQuad;
use super::{
    CeRandom, Image, SamplerKind, ViewFrame, argb, cross, decode_image, dot, function_slot,
    has_flag, nonzero_unit, posed_on,
};
use blam_tags::bitmap::BitmapDefinition;
use blam_tags::{TagFile, TagStruct};
use crate::app::model_preview::common::time::TICKS_PER_SECOND;
use std::sync::Arc;

impl crate::app::model_preview::ce::functions::ReadsOutputs for CeGlow {
    fn object(&self) -> u8 {
        self.object
    }
    fn outputs_read(&self) -> Vec<usize> {
        [
            self.rotation.source,
            self.translation.source,
            self.distance_source,
            self.size_source,
            self.color_source,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// A `glow` widget's marker, where the model has it.
#[derive(Debug, Clone, Copy)]
struct GlowMarker {
    node: usize,
    position: [f32; 3],
    /// Forward, left, up.
    axes: [[f32; 3]; 3],
}

/// `object_get_marker_by_name`'s most, which a glow asks for.
const MOST_MARKERS: usize = 5;

/// A marker posed for this frame: place, forward and up.
#[derive(Debug, Clone, Copy, Default)]
struct PosedMarker {
    position: [f32; 3],
    forward: [f32; 3],
    up: [f32; 3],
}

/// A value an `attachment` may drive: the tag's value, then the multipliers
/// the function lerps between.
#[derive(Debug, Clone, Copy)]
struct Driven {
    source: Option<usize>,
    value: f32,
    low: f32,
    high: f32,
}

impl Driven {
    /// `object_get_function_value`, lerped as `glow_update` does.
    fn value(&self, outputs: &[f32; 4]) -> f32 {
        match self.source {
            Some(slot) => ((self.high - self.low) * outputs[slot] + self.low) * self.value,
            None => self.value,
        }
    }
}

/// A `glow` (`glw!`): particles spiralling along a chain of up to five
/// markers of one name, and particles shed from them. Read from the Xbox 360
/// build's `glow_new`, `glow_update` and `glow_render`; tool's postprocess
/// (`sub_525190`) only moves the `attachment`s down by one.
#[derive(Debug, Clone)]
pub(crate) struct CeGlow {
    pub(crate) object: u8,
    /// `object_get_marker_by_name` with room for five.
    markers: Vec<GlowMarker>,
    particle_count: usize,
    boundary: Option<Boundary>,
    normal_distribution: Option<NormalDistribution>,
    trailing_distribution: Option<TrailingDistribution>,
    flags: GlowFlags,
    rotation: Driven,
    translation: Driven,
    /// Distance bounds, lerped between by the function's multipliers.
    distance_source: Option<usize>,
    distance: [f32; 2],
    distance_multiplier: [f32; 2],
    /// When set, `glow_normal_particle_new` (HCEX 0x8380C4C8) skips the
    /// random size, so a normal particle's size stays 0 (a texel to a pixel):
    /// no `glow_*` function reads the tag's `size attachment multiplier`.
    /// Nor does any read `scale color 0`/`scale color 1`;
    /// `glow_normal_particle_update_color` (0x8380B8A8) lerps the color
    /// bounds by the output instead. Both are the game's, so neither is read
    /// here.
    size_source: Option<usize>,
    size: [f32; 2],
    color_source: Option<usize>,
    /// Red, green and blue of the two bounds.
    colors: [[f32; 3]; 2],
    color_rate: f32,
    fading: f32,
    generation: f32,
    lifetime: f32,
    trailing_velocity: f32,
    trailing_t: [f32; 2],
    /// `bitmap_dimension`: the first sprite's width in pixels.
    dimension: f32,
    /// The first sprite: left, right, top, bottom, its registration point,
    /// and the width of the image it is cut from.
    rect: [f32; 4],
    registration: [f32; 2],
    image_width: f32,
    pub(crate) image: Arc<Image>,
}

/// The real bounds field `name`, or 0 to 0 without one.
fn read_bounds(root: TagStruct<'_>, name: &str) -> [f32; 2] {
    match root.field(name).and_then(|field| field.value()) {
        Some(blam_tags::TagFieldData::RealBounds(bounds)) => [bounds.lower, bounds.upper],
        _ => [0.0; 2],
    }
}

/// The first sprite of a bitmap's first sequence: its rect, registration
/// point, image, and that image's width.
pub(in crate::app::model_preview) fn glow_sprite(
    bitmap: &TagFile,
) -> Option<([f32; 4], [f32; 2], usize, f32)> {
    let definition = BitmapDefinition::from_tag(bitmap);
    let sprite = definition.sequences.first()?.sprites.first()?;
    let index = sprite.bitmap_index.max(0) as usize;
    let image_width = definition
        .images
        .get(index)
        .map_or(1.0, |image| f32::from(image.width.max(1)));
    Some((sprite.rect(), sprite.registration_point, index, image_width))
}

fn read_glow(
    reader: &TagReader,
    path: &str,
    owner: u8,
    markers: &CeObjectMarkers,
) -> Option<CeGlow> {
    let tag = reader.load(path, "glow", *b"glw!").ok()?;
    let root = tag.root();
    let name = root.read_string("attachment marker").unwrap_or_default();
    // `glow_update` asks for 5; with none found it reads the first slot,
    // the origin.
    let at = markers.get(&name, MOST_MARKERS);
    let found: Vec<GlowMarker> = if at.found().is_empty() {
        vec![at.first()]
    } else {
        at.found().to_vec()
    }
    .into_iter()
    .map(|marker| GlowMarker {
        node: marker.node,
        position: marker.position,
        axes: marker.axes,
    })
    .collect();
    // `glow_new`: only a bitmap of sprites makes one.
    let bitmap_path = root
        .read_tag_ref_path("texture")
        .filter(|path| !path.is_empty())?;
    let bitmap = reader.load(&bitmap_path, "bitmap", *b"bitm").ok()?;
    if !bitmap
        .root()
        .field("type")
        .is_some_and(|field| field.enum_is("sprites"))
    {
        return None;
    }
    let (rect, registration, index, image_width) = glow_sprite(&bitmap)?;
    let dimension = ((rect[1] - rect[0]) * image_width).trunc();
    let image = Arc::new(decode_image(
        reader,
        &bitmap_path,
        SamplerKind::Texture2D,
        index,
    )?);
    let real = |name: &str| root.read_real(name).unwrap_or(0.0);
    let attachment = |n: usize| {
        function_slot(crate::app::model_preview::common::fields::nth_field(
            root,
            "attachment",
            n,
        ))
    };
    let [color_low, color_high] = [argb(root, "color_bound_0"), argb(root, "color_bound_1")];
    Some(CeGlow {
        object: owner,
        markers: found,
        particle_count: root.read_int_any("number of particles").unwrap_or(0).max(0) as usize,
        boundary: glow_option(
            root,
            "boundary effect",
            &[("bounce", Boundary::Bounce), ("wrap", Boundary::Wrap)],
        ),
        normal_distribution: glow_option(
            root,
            "normal particle distribution",
            &[
                ("distributed randomly", NormalDistribution::Randomly),
                ("distributed uniformly", NormalDistribution::Uniformly),
            ],
        ),
        trailing_distribution: glow_option(
            root,
            "trailing particle distribution",
            &[
                ("emit vertically", TrailingDistribution::Vertically),
                ("emit normal (up)", TrailingDistribution::Normal),
                ("emit randomly", TrailingDistribution::Randomly),
            ],
        ),
        flags: GlowFlags::read(root),
        // The first `attachment`, of the particles' own rotation, is read by nothing.
        rotation: Driven {
            source: attachment(1),
            value: real("effect rotational velocity"),
            low: real("effect rot vel mul low"),
            high: real("effect rot vel mul high"),
        },
        translation: Driven {
            source: attachment(2),
            value: real("effect translational velocity"),
            low: real("effect trans vel mul low"),
            high: real("effect trans vel mul high"),
        },
        distance_source: attachment(3),
        distance: [
            real("min distance particle to object"),
            real("max distance particle to object"),
        ],
        distance_multiplier: [
            real("distance to object mul low"),
            real("distance to object mul high"),
        ],
        size_source: attachment(4),
        size: read_bounds(root, "particle size bounds"),
        color_source: attachment(5),
        colors: [
            [color_low[0], color_low[1], color_low[2]],
            [color_high[0], color_high[1], color_high[2]],
        ],
        color_rate: real("color rate of change"),
        fading: real("fading percentage of glow"),
        generation: real("particle generation freq"),
        lifetime: real("lifetime of trailing particles"),
        trailing_velocity: real("velocity of trailing particles"),
        trailing_t: [
            real("trailing particle minimum t"),
            real("trailing particle maximum t"),
        ],
        dimension,
        rect,
        registration,
        image_width,
        image,
    })
}

/// The glows among `object`'s widgets.
pub(in crate::app::model_preview) fn read_ce_glows(
    reader: &TagReader,
    object: &TagFile,
    owner: u8,
    markers: &CeObjectMarkers,
) -> Vec<CeGlow> {
    super::ce_widget_paths(object, *b"glw!")
        .into_iter()
        .filter_map(|path| read_glow(reader, &path, owner, markers))
        .collect()
}

/// A glow's `glow flags`, by name.
#[derive(Debug, Clone, Copy)]
struct GlowFlags {
    modify_color_by_t: bool,
    reverse: bool,
    alternate: bool,
    trailing_fade: bool,
    trailing_shrink: bool,
    trailing_slow: bool,
}

impl GlowFlags {
    fn read(root: TagStruct<'_>) -> Self {
        let set = |option: &str| has_flag(root, "glow flags", option);
        Self {
            modify_color_by_t: set("modify particle color in range"),
            reverse: set("particles move backwards"),
            alternate: set("particles move in both directions"),
            trailing_fade: set("trailing particles fade over time"),
            trailing_shrink: set("trailing particles shrink over time"),
            trailing_slow: set("trailing particles slow over time"),
        }
    }
}

/// `boundary effect`: what a particle does at the end of the object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Boundary {
    Bounce,
    Wrap,
}

/// `normal particle distribution`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NormalDistribution {
    Randomly,
    Uniformly,
}

/// `trailing particle distribution`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrailingDistribution {
    Vertically,
    Normal,
    Randomly,
}

/// The option `field` holds among `names`; none for a number the list does
/// not name, which the glow's switches pass over.
fn glow_option<T: Copy>(root: TagStruct<'_>, field: &str, names: &[(&str, T)]) -> Option<T> {
    let held = root.read_enum_option(field)?;
    names
        .iter()
        .find(|(name, _)| *name == held)
        .map(|(_, value)| *value)
}

/// A `glow_particle`.
#[derive(Debug, Clone, Copy, Default)]
struct GlowParticle {
    trailing: bool,
    /// Flag 1: travelling toward the start.
    reverse: bool,
    parent: usize,
    initial_angle: f32,
    color: [f32; 3],
    distance: f32,
    initial_size: f32,
    present_size: f32,
    t: f32,
    position: [f32; 3],
    initial_velocity: [f32; 3],
    ticks: i32,
    lifetime: i32,
    fade: f32,
}

/// A glow as `glow_datum` keeps it.
#[derive(Debug, Clone, Default)]
struct RunningGlow {
    initialized: bool,
    order: [usize; 5],
    times: [f32; 5],
    total: f32,
    particles: Vec<GlowParticle>,
    accumulated_ticks: i32,
    random: CeRandom,
}

/// The glows of the opened object, as they move.
#[derive(Debug, Clone, Default)]
pub(crate) struct CeGlowField {
    clock: SimClock,
    running: Vec<RunningGlow>,
}

/// `nonuniform_cubic_spline_vector3d`: Newton's divided differences through
/// four points at four times.
fn nonuniform_cubic(f: [[f32; 3]; 4], times: [f32; 4], t: f32) -> [f32; 3] {
    let [t0, t1, t2, t3] = times;
    std::array::from_fn(|axis| {
        let d01 = (f[1][axis] - f[0][axis]) / (t1 - t0);
        let d12 = (f[2][axis] - f[1][axis]) / (t2 - t1);
        let d23 = (f[3][axis] - f[2][axis]) / (t3 - t2);
        let d012 = (d12 - d01) / (t2 - t0);
        let d123 = (d23 - d12) / (t3 - t1);
        let d0123 = (d123 - d012) / (t3 - t0);
        ((d0123 * (t - t2) + d012) * (t - t1) + d01) * (t - t0) + f[0][axis]
    })
}

impl RunningGlow {
    /// `get_particle_world_position`, for four or more markers: the spline
    /// through the four markers nearest `t`, swung about it by the angle.
    /// Two or three markers take a path in the game that reads curves it
    /// never fills in, so those glows are left out.
    fn world_position(
        &self,
        markers: &[PosedMarker],
        particle: &mut GlowParticle,
        rotation_per_unit_t: f32,
    ) -> bool {
        let count = markers.len();
        let last = count - 1;
        let t = particle.t;
        let parent = (0..last)
            .find(|&at| self.times[at] <= t && self.times[at + 1] > t)
            .unwrap_or(last);
        particle.parent = parent;
        if count < 4 {
            return false;
        }
        // Within range of the four the window takes; `t` past the ends would
        // read a fifth marker that is not there.
        let segment = (0..last)
            .find(|&at| self.times[at] <= t && t <= self.times[at + 1])
            .unwrap_or(last)
            .min(last - 1);
        let (mut low, mut high) = (segment, segment + 1);
        while high - low + 1 < 4 {
            low = low.saturating_sub(1);
            if high < last {
                high += 1;
            }
        }
        let picked: [PosedMarker; 4] = std::array::from_fn(|at| markers[self.order[low + at]]);
        let times: [f32; 4] = std::array::from_fn(|at| self.times[low + at]);
        let place = nonuniform_cubic(picked.map(|marker| marker.position), times, t);
        let up = nonuniform_cubic(picked.map(|marker| marker.up), times, t);
        let left = nonuniform_cubic(
            picked.map(|marker| cross(marker.up, marker.forward)),
            times,
            t,
        );
        let angle = t * rotation_per_unit_t + particle.initial_angle;
        let (sine, cosine) = angle.sin_cos();
        particle.position = std::array::from_fn(|axis| {
            place[axis] + (left[axis] * cosine + up[axis] * sine) * particle.distance
        });
        true
    }

    /// `glow_update`'s first pass: each marker's next is the one its forward
    /// points at most, and the chain is read back from the one with none.
    /// No more than `room` particles are made, as the shared array allows.
    fn initialize(&mut self, glow: &CeGlow, markers: &[PosedMarker], room: usize) {
        let count = markers.len();
        let mut next = [None; 5];
        for (at, marker) in markers.iter().enumerate() {
            let mut best = 0.0;
            for (other, candidate) in markers.iter().enumerate() {
                if other == at {
                    continue;
                }
                let mut toward: [f32; 3] =
                    std::array::from_fn(|axis| candidate.position[axis] - marker.position[axis]);
                let length = dot(toward, toward).sqrt();
                if length.abs() >= 0.0001 {
                    toward = toward.map(|axis| axis / length);
                }
                let facing = dot(marker.forward, toward);
                if facing > best {
                    next[at] = Some(other);
                    best = facing;
                }
            }
        }
        let mut wanted = None;
        for slot in (0..count).rev() {
            let found = (0..count).rev().find(|&at| next[at] == wanted);
            if let Some(found) = found {
                self.order[slot] = found;
            }
            wanted = found;
        }
        self.times[0] = 0.0;
        self.total = 0.0;
        for at in 0..count - 1 {
            let [from, to] = [
                markers[self.order[at]].position,
                markers[self.order[at + 1]].position,
            ];
            let step: [f32; 3] = std::array::from_fn(|axis| to[axis] - from[axis]);
            self.total += dot(step, step).sqrt();
            self.times[at + 1] = self.total;
        }
        // `glow_particles_initialize`.
        let mut forward = true;
        for index in 0..glow.particle_count.min(room) {
            let mut particle = self.normal_particle(glow, index);
            if glow.flags.reverse {
                particle.reverse = true;
            }
            if glow.flags.alternate {
                particle.reverse = !forward;
                forward = !forward;
            }
            self.particles.push(particle);
        }
        self.initialized = true;
        self.accumulated_ticks = 0;
    }

    /// `glow_normal_particle_new`.
    fn normal_particle(&mut self, glow: &CeGlow, index: usize) -> GlowParticle {
        let random = &mut self.random;
        let mut particle = GlowParticle::default();
        if glow.distance_source.is_none() {
            particle.distance = random.range(glow.distance[0], glow.distance[1]);
        }
        if glow.size_source.is_none() {
            particle.initial_size = random.range(glow.size[0], glow.size[1]) / glow.dimension;
        }
        if glow.color_source.is_none() && !glow.flags.modify_color_by_t {
            let at = random.range(0.0, 1.0);
            particle.color = std::array::from_fn(|channel| {
                (glow.colors[1][channel] - glow.colors[0][channel]) * at + glow.colors[0][channel]
            });
        }
        match glow.normal_distribution {
            Some(NormalDistribution::Randomly) => {
                particle.t = random.range(0.0, self.total);
                particle.initial_angle = random.range(0.0, std::f32::consts::TAU);
            }
            Some(NormalDistribution::Uniformly) => {
                particle.t = index as f32 / glow.particle_count as f32 * self.total;
                particle.initial_angle = random.range(0.0, std::f32::consts::TAU);
            }
            None => {}
        }
        particle
    }

    /// `glow_normal_particle_update_position`.
    fn move_normal(
        &self,
        glow: &CeGlow,
        outputs: &[f32; 4],
        markers: &[PosedMarker],
        particle: &mut GlowParticle,
        step: f32,
        rotation: f32,
    ) {
        if let Some(slot) = glow.distance_source {
            let [low, high] = glow.distance_multiplier;
            particle.distance = ((high - low) * outputs[slot] + low)
                * (glow.distance[1] - glow.distance[0])
                + glow.distance[0];
        }
        let total = self.total;
        if particle.reverse {
            particle.t -= step;
            if particle.t < 0.0 && total > 0.0 {
                match glow.boundary {
                    Some(Boundary::Bounce) => {
                        particle.t = bounce(particle.t, total);
                        particle.reverse = false;
                    }
                    Some(Boundary::Wrap) => {
                        particle.t = wrap(particle.t, total);
                    }
                    None => {}
                }
            }
        } else {
            particle.t += step;
            if particle.t > total && total > 0.0 {
                match glow.boundary {
                    Some(Boundary::Bounce) => {
                        particle.t = bounce(particle.t, total);
                        particle.reverse = true;
                    }
                    Some(Boundary::Wrap) => {
                        particle.t = wrap(particle.t, total);
                    }
                    None => {}
                }
            }
        }
        self.world_position(markers, particle, rotation);
    }

    /// `glow_normal_particle_update_color`: its color, then the fade at
    /// either end of the chain.
    fn color_normal(&self, glow: &CeGlow, outputs: &[f32; 4], particle: &mut GlowParticle) {
        let [low, high] = glow.colors;
        if let Some(slot) = glow.color_source {
            particle.color = std::array::from_fn(|channel| {
                (high[channel] - low[channel]) * outputs[slot] + low[channel]
            });
        }
        if glow.flags.modify_color_by_t {
            particle.color = std::array::from_fn(|channel| {
                (high[channel] - low[channel]) * glow.color_rate * particle.t + low[channel]
            });
        }
        let along = particle.t / self.total;
        let edge = glow.fading * 0.5;
        particle.fade = if along < edge {
            along / edge
        } else if along <= 1.0 - edge {
            1.0
        } else {
            (1.0 - along) / edge
        };
        particle.fade = if particle.fade >= 0.0 {
            particle.fade.min(1.0)
        } else {
            0.0
        };
    }

    /// `glow_trailing_particle_new`.
    fn trailing_particle(&mut self, glow: &CeGlow, markers: &[PosedMarker]) -> GlowParticle {
        let mut particle = GlowParticle {
            trailing: true,
            ..GlowParticle::default()
        };
        if markers.len() <= 1 {
            particle.position = markers[0].position;
        } else {
            particle.t = self.random.range(
                glow.trailing_t[0] * self.total,
                glow.trailing_t[1] * self.total,
            );
            self.world_position(markers, &mut particle, 0.0);
        }
        particle.initial_velocity = match glow.trailing_distribution {
            Some(TrailingDistribution::Vertically) => [0.0, 0.0, 1.0],
            Some(TrailingDistribution::Normal) => markers[particle.parent].up,
            Some(TrailingDistribution::Randomly) => {
                let random = &mut self.random;
                let direction = [
                    random.range(-1.0, 1.0),
                    random.range(-1.0, 1.0),
                    random.range(-1.0, 1.0),
                ];
                nonzero_unit(direction).unwrap_or(direction)
            }
            None => [0.0; 3],
        };
        let speed = trailing_speed(glow.trailing_velocity);
        particle.initial_velocity = particle.initial_velocity.map(|axis| axis * speed);
        particle.initial_size = self.random.range(glow.size[0], glow.size[1]) / glow.dimension;
        particle.lifetime = (glow.lifetime * TICKS_PER_SECOND) as i32;
        let at = self.random.range(0.0, 1.0);
        particle.color = std::array::from_fn(|channel| {
            (glow.colors[1][channel] - glow.colors[0][channel]) * at + glow.colors[0][channel]
        });
        particle
    }
}

/// A trailing particle's speed per game tick, from the tag's
/// `velocity of trailing particles` in world units a second.
fn trailing_speed(per_second: f32) -> f32 {
    per_second * (1.0 / TICKS_PER_SECOND)
}

/// Move a trailing particle by its per-tick velocity over `ticks` game ticks.
/// The velocity is per tick (see `trailing_speed`), so it is multiplied by
/// ticks, not by the frame's seconds, which would leave it 30 times too slow.
fn trailing_step(position: [f32; 3], velocity: [f32; 3], ticks: i32) -> [f32; 3] {
    std::array::from_fn(|axis| position[axis] + velocity[axis] * ticks as f32)
}

impl CeGlow {
    /// Its markers posed for this frame, in a fixed array with how many
    /// there are: a glow has at most [`MOST_MARKERS`], and this runs for
    /// every glow every frame.
    fn posed(&self, bones: Option<&[[f32; 4]]>) -> ([PosedMarker; MOST_MARKERS], usize) {
        let mut posed = [PosedMarker::default(); MOST_MARKERS];
        for (slot, marker) in posed.iter_mut().zip(&self.markers) {
            let (position, forward) = posed_on(marker.node, marker.position, marker.axes[0], bones);
            let (_, up) = posed_on(marker.node, marker.position, marker.axes[2], bones);
            *slot = PosedMarker {
                position,
                forward,
                up,
            };
        }
        (posed, self.markers.len().min(MOST_MARKERS))
    }
}

/// `glow_initialize`'s `glow particles` array, which every glow shares.
const MOST_GLOW_PARTICLES: usize = 512;

impl CeGlowField {
    /// `glow_update` for each glow, up to `time`.
    pub(crate) fn advance(
        &mut self,
        glows: &[CeGlow],
        outputs_of: impl Fn(u8) -> [f32; 4],
        bones: Option<&[[f32; 4]]>,
        time: f32,
        load: u64,
    ) {
        if self.clock.needs_reset(time, load) {
            self.running = (0..glows.len())
                .map(|at| RunningGlow {
                    random: CeRandom::for_slot(at),
                    ..RunningGlow::default()
                })
                .collect();
            self.clock.start(time);
        }
        let last = self.clock.resume(time, 0.0);
        let seconds = (time - last).max(0.0);
        // `game_time_get_elapsed`, in ticks.
        let ticks = ((time * TICKS_PER_SECOND).floor() - (last * TICKS_PER_SECOND).floor()).max(0.0) as i32;
        self.clock.record(time);
        // `glow_initialize`'s array, shared by every glow's particles.
        let mut used: usize = self
            .running
            .iter()
            .map(|running| running.particles.len())
            .sum();
        for (glow, running) in glows.iter().zip(&mut self.running) {
            let outputs = &outputs_of(glow.object);
            let (posed, count) = glow.posed(bones);
            let markers = &posed[..count];
            if (2..4).contains(&count) {
                continue;
            }
            used -= running.particles.len();
            // The game orders the markers and makes the particles on one
            // update, draws them unplaced, and places them on the next; here
            // they are placed at once.
            if !running.initialized && count > 1 {
                running.initialize(glow, markers, MOST_GLOW_PARTICLES.saturating_sub(used));
            }
            let mut velocity = 0.0;
            let mut rotation = 0.0;
            if count > 1 {
                velocity = glow.translation.value(outputs);
                rotation = glow.rotation.value(outputs) / velocity;
            }
            running.accumulated_ticks += ticks;
            let mut particles = std::mem::take(&mut running.particles);
            if count > 1 {
                for particle in particles.iter_mut().filter(|particle| !particle.trailing) {
                    running.move_normal(
                        glow,
                        outputs,
                        markers,
                        particle,
                        seconds * velocity,
                        rotation,
                    );
                    running.color_normal(glow, outputs, particle);
                    particle.present_size = particle.initial_size;
                }
            }
            particles.retain_mut(|particle| {
                if !particle.trailing {
                    return true;
                }
                particle.ticks += ticks;
                let left = (1.0 - particle.ticks as f32 / particle.lifetime as f32).max(0.0);
                particle.fade = if glow.flags.trailing_fade {
                    (1.0 - particle.ticks as f32 / particle.lifetime as f32).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                // Its size bounds hold without the shrink too; left at 0 it
                // would draw a texel to a pixel.
                particle.present_size = if glow.flags.trailing_shrink {
                    left * particle.initial_size
                } else {
                    particle.initial_size
                };
                let velocity = if glow.flags.trailing_slow {
                    particle.initial_velocity.map(|axis| axis * left)
                } else {
                    particle.initial_velocity
                };
                particle.position = trailing_step(particle.position, velocity, ticks);
                particle.ticks <= particle.lifetime
            });
            running.particles = particles;
            if glow.generation > 0.01 && ticks > 0 {
                let period = (TICKS_PER_SECOND / glow.generation).max(1.0);
                while running.accumulated_ticks as f32 > period {
                    if used + running.particles.len() < MOST_GLOW_PARTICLES {
                        let particle = running.trailing_particle(glow, markers);
                        running.particles.push(particle);
                    }
                    running.accumulated_ticks -= period as i32;
                }
            }
            used += running.particles.len();
        }
    }

    /// `glow_render`: each particle a screen-facing sprite of the first
    /// sprite of the first sequence, through `global_shader_effect_additive`.
    /// A size of zero is drawn a texel to a pixel, as `build_sprite` does,
    /// which `pixel` gives the world size of at a place.
    pub(crate) fn quads(
        &self,
        glows: &[CeGlow],
        view: &ViewFrame,
        pixel: impl Fn([f32; 3]) -> f32,
    ) -> Vec<(usize, CeLightningQuad)> {
        let mut quads = Vec::new();
        for (index, (glow, running)) in glows.iter().zip(&self.running).enumerate() {
            let [left, right, top, bottom] = glow.rect;
            let center_uv = [left + glow.registration[0], top + glow.registration[1]];
            for particle in &running.particles {
                let scale = if particle.present_size == 0.0 {
                    pixel(particle.position)
                } else {
                    particle.present_size
                };
                let size = glow.image_width * scale;
                // `glow_update` divides by the tag's values unguarded; one with
                // a zero there goes NaN in the game too. Nothing to draw.
                if !(size.is_finite() && particle.position.iter().all(|axis| axis.is_finite())) {
                    continue;
                }
                let corner = |u: f32, v: f32| {
                    let x = u - center_uv[0];
                    let y = center_uv[1] - v;
                    let place: [f32; 3] = std::array::from_fn(|axis| {
                        particle.position[axis] + (view.right[axis] * x + view.up[axis] * y) * size
                    });
                    [place[0], place[1], place[2], u, v]
                };
                let [red, green, blue] = particle.color;
                quads.push((
                    index,
                    CeLightningQuad {
                        corners: [
                            corner(left, bottom),
                            corner(right, bottom),
                            corner(left, top),
                            corner(right, top),
                        ],
                        colors: [[red, green, blue, particle.fade]
                            .map(|channel| channel.clamp(0.0, 1.0));
                            4],
                    },
                ));
            }
        }
        quads
    }
}

/// `t` folded back into `0.0 .. total`, the way the loops this replaces did by
/// adding or subtracting `total` one step at a time.
///
/// `rem_euclid` is that in one step, and it is the only safe spelling here. The
/// velocity of a trailing particle is a typed number the user can make absurd, and
/// past about 2^24 an `f32` cannot represent `t + total` distinctly from `t`: the
/// loop's condition never became false and the UI thread hung mid-frame.
fn wrap(t: f32, total: f32) -> f32 {
    t.rem_euclid(total)
}

/// The same fold, measured from the far end, which is how a bounce turns back.
fn bounce(t: f32, total: f32) -> f32 {
    total - wrap(t, total)
}

#[cfg(test)]
mod tests {
    use super::{bounce, trailing_speed, trailing_step, wrap};

    /// A trailing particle covers its tag's velocity in one second of ticks.
    #[test]
    fn a_trailing_particle_covers_its_velocity_in_a_second() {
        let moved = trailing_step([0.0; 3], [trailing_speed(6.0), 0.0, 0.0], 30);
        assert!((moved[0] - 6.0).abs() < 1e-4, "{moved:?}");
    }

    /// The fold has to agree with what the loops produced, and stay on the path.
    #[test]
    fn a_wrapped_parameter_lands_on_the_path() {
        for (t, total, expected) in [
            (0.3, 1.0, 0.3),
            (-0.5, 1.0, 0.5),
            (-1.6, 1.0, 0.4),
            (2.5, 1.0, 0.5),
            (-1.6, 0.5, 0.4),
        ] {
            let got = wrap(t, total);
            assert!((got - expected).abs() < 1e-5, "wrap({t}, {total}) = {got}");
            assert!(got >= 0.0 && got < total, "wrap({t}, {total}) = {got} left the range");
        }
    }

    /// A bounce folds and then measures from the far end, as the loop plus
    /// `t = total - t` did.
    #[test]
    fn a_bounced_parameter_turns_at_the_end() {
        for (t, total, expected) in [
            (-1.6, 1.0, 0.6),
            (-0.5, 1.0, 0.5),
            (1.6, 1.0, 0.4),
            (2.5, 1.0, 0.5),
        ] {
            let got = bounce(t, total);
            assert!((got - expected).abs() < 1e-5, "bounce({t}, {total}) = {got}");
            assert!(got >= 0.0 && got <= total, "bounce({t}, {total}) = {got} left the range");
        }
    }

    /// The case that hung: a velocity big enough that adding the path length to
    /// the parameter no longer changes it. Both answers must come back, in range,
    /// and in no time at all — before, the loop ran for as long as the process did.
    #[test]
    fn an_absurd_velocity_still_settles_on_the_path() {
        for t in [-1e30, 1e30, -3.4e38, 3.4e38] {
            let total = 1.0f32;
            let w = wrap(t, total);
            let b = bounce(t, total);
            assert!(w.is_finite() && b.is_finite(), "{t} did not settle");
            assert!((0.0..total).contains(&w), "wrap({t}) = {w}");
            assert!((0.0..=total).contains(&b), "bounce({t}) = {b}");
        }
    }
}
