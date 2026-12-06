//! Halo 2's `contrail`: points let go at a marker, each stepping through the
//! tag's `point states`, drawn as a ribbon. Unlike Halo 3's they keep coming
//! from something standing still. Read from halo2symbols.xbe (`contrail_new`
//! 0x1C0020, `contrails_update` 0x1C03D0, the vertex builder 0x14A480,
//! `contrail_fade` 0x14B0F0); what it shares with Halo CE's is in
//! `common::contrail`.

use std::collections::VecDeque;
use std::sync::Arc;

use blam_tags::{TagFieldData, TagFile, TagStruct};

use crate::app::model_preview::ce::options::{CeOption, FadeMode};
use crate::app::model_preview::common::contrail::{
    ContrailScales, ContrailSequence, contrail_fade, contrail_frames, points_due, scaled_by,
    spread_point, trim_done_tail,
};
use crate::app::model_preview::common::fields::{elements, has_flag};
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::common::view::{ViewFrame, posed_on};
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::gen3::shaders::Gen3Blend;
use crate::app::model_preview::{
    data::RenderModelPreviewMarker, common::clock::{SimClock, frame_steps}, load::TagReader,
};
use super::attachments::{CONTRAIL_MARKERS, h2_attachments_of, h2_markers};
use super::lights::attachment_value;
use crate::app::model_preview::common::attached::attached;
use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::common::math::{checked_unit, cross, unit_or_up, unit_unless_under_micro};
use crate::app::model_preview::common::random::{high16_over_65536, lcg_step};

const PRE_ROLL: f32 = 4.0;
/// A generous bound; the game's is a shared pool.
const MOST_POINTS: usize = 256;
/// `physics_constants_reset`, for the air a point sits in with no level around it.
const GRAVITY: f32 = 4.171_259_4;
const AIR_DENSITY: f32 = 0.0011;
/// What `point_physics_group_postprocess` turns a density into.
const MASS_OF_DENSITY: f32 = 0.001 * 4.188_790_3 * 28_316_846.0;
const FRICTION_SCALE: f32 = 10_000.0;

/// A `point_physics`, as it is once loaded.
#[derive(Debug, Clone, Copy)]
struct LoadedPointPhysics {
    mass: f32,
    density: f32,
    air_friction: f32,
    no_gravity: bool,
}

impl LoadedPointPhysics {
    fn read(tag: &TagFile) -> Option<Self> {
        let root = tag.root();
        let density = root.read_real("density")?;
        Some(Self {
            mass: density * MASS_OF_DENSITY,
            density,
            air_friction: root.read_real("air friction")? * FRICTION_SCALE,
            no_gravity: has_flag(root, "flags", "no gravity"),
        })
    }

    /// `point_physics_update` for a point of this radius in still air, which
    /// is all a preview has: no wind, no water, nothing to run into.
    fn step(&self, place: &mut [f32; 3], velocity: &mut [f32; 3], radius: f32, dt: f32) {
        let buoyancy = if self.no_gravity {
            0.0
        } else {
            1.0 - 2.0 * self.density / (AIR_DENSITY + self.density)
        };
        let bulk = (AIR_DENSITY * MASS_OF_DENSITY + self.mass) * radius * radius * radius;
        let drag = self.air_friction * radius * radius;
        let slowing = if bulk == 0.0 {
            if drag == 0.0 { 0.0 } else { 1.0 }
        } else {
            (drag * dt / bulk).clamp(0.0, 1.0)
        };
        velocity[2] += GRAVITY * buoyancy * dt;
        for axis in 0..3 {
            velocity[axis] -= velocity[axis] * slowing;
            place[axis] += velocity[axis] * dt;
        }
    }
}

/// One of `point states`.
#[derive(Debug, Clone, Copy)]
struct PointState {
    duration: [f32; 2],
    transition: [f32; 2],
    physics: Option<LoadedPointPhysics>,
    width: f32,
    /// Alpha, red, green and blue, lower and upper.
    colors: [[f32; 4]; 2],
    /// `duration`, `duration delta`, `transition duration`, `transition duration
    /// delta`, `width` and `color`, scaled by what the point was born with.
    scaled: [bool; 6],
}

/// A `contrail` tag, shared by every marker it hangs on.
#[derive(Debug, Clone)]
pub(crate) struct H2ContrailDef {
    rate: f32,
    speed: [f32; 2],
    cone: f32,
    /// The root `scale flags`: what the attachment's function value scales.
    scales: ContrailScales,
    /// `render type`, as the ribbon draws it; none for the types the game
    /// logs as unsupported and draws nothing for.
    shape: Option<ContrailShape>,
    /// `texture repeats u` and `v`.
    repeats: [f32; 2],
    /// `texture animation u` and `v`.
    scroll: [f32; 2],
    animation_rate: f32,
    /// The bitmap's sequences, as first image and count.
    sequences: Vec<[usize; 2]>,
    first_sequence: i32,
    sequence_count: i32,
    first_point_unfaded: bool,
    last_point_unfaded: bool,
    edge_fades_slowly: bool,
    fade_mode: FadeMode,
    blend: Gen3Blend,
    /// `dont't inherit object change color`.
    own_color: bool,
    states: Vec<PointState>,
    /// Every image of its bitmap, by index.
    frames: Vec<Option<Arc<Image>>>,
}

/// A `contrail` at a marker of the object.
#[derive(Debug, Clone)]
pub(crate) struct H2ContrailAt {
    pub(crate) object: u8,
    /// The region and permutation its marker belongs to, if only one.
    only_under: Option<(String, String)>,
    node: usize,
    position: [f32; 3],
    forward: [f32; 3],
    scale_by: String,
    /// The attachment's `change color` channel, which tints every point's
    /// colour; none when it names none or the contrail sets `dont't inherit
    /// object change color`.
    change_color: Option<usize>,
    def: Arc<H2ContrailDef>,
}

/// Which way a contrail's ribbon lies across its points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContrailShape {
    Vertical,
    /// `horizontal orientation`, and `media mapped`, which lies the same way.
    Horizontal,
    ViewerFacing,
}

impl ContrailShape {
    /// The shape of the `render type` option `name`.
    fn named(name: &str) -> Option<Self> {
        match name {
            "vertical orientation" => Some(Self::Vertical),
            "horizontal orientation" | "media mapped" => Some(Self::Horizontal),
            "viewer facing" => Some(Self::ViewerFacing),
            _ => None,
        }
    }
}

fn read_state(reader: &TagReader, state: TagStruct<'_>) -> Option<PointState> {
    let duration = state.read_real_bounds("duration");
    let transition = state.read_real_bounds("transition duration");
    let color = |name: &str| match state.field(name).and_then(|field| field.value()) {
        Some(TagFieldData::RealArgbColor(color)) => {
            [color.alpha, color.red, color.green, color.blue]
        }
        _ => [0.0; 4],
    };
    let flagged = |wanted: &str| has_flag(state, "scale flags", wanted);
    let physics = state
        .read_tag_ref_path("physics")
        .filter(|path| !path.is_empty());
    let physics = physics.and_then(|path| reader.load(&path, "point_physics", *b"pphy").ok());
    Some(PointState {
        duration: [duration.lower, duration.upper],
        transition: [transition.lower, transition.upper],
        physics: physics.and_then(|tag| LoadedPointPhysics::read(&tag)),
        width: state.read_real("width")?,
        colors: [color("color lower bound"), color("color upper bound")],
        scaled: [
            "duration",
            "duration delta",
            "transition duration",
            "transition duration delta",
            "width",
            "color",
        ]
        .map(flagged),
    })
}

/// What `framebuffer blend function` names. `subtract`, `component min` and
/// the two constant color blends have no blend here, and draw as alpha blend.
fn blend_named(name: &str) -> Gen3Blend {
    match name {
        "add" => Gen3Blend::Additive,
        "multiply" => Gen3Blend::Multiply,
        "double multiply" => Gen3Blend::DoubleMultiply,
        "alpha-multiply add" => Gen3Blend::PreMultiplied,
        "component max" => Gen3Blend::Maximum,
        "none" => Gen3Blend::Opaque,
        _ => Gen3Blend::AlphaBlend,
    }
}

/// The contrail `path` names, if it has the two states a ribbon needs.
fn read_contrail(reader: &TagReader, path: &str) -> Option<H2ContrailDef> {
    let tag = reader.load(path, "contrail", *b"cont").ok()?;
    let root = tag.root();
    let states: Vec<PointState> = elements(root, "point states")
        .into_iter()
        .filter_map(|state| read_state(reader, state))
        .collect();
    if states.len() < 2 {
        return None;
    }
    let flagged = |wanted: &str| has_flag(root, "flags", wanted);
    let real = |name: &str, otherwise: f32| root.read_real(name).unwrap_or(otherwise);
    let short = |name: &str| root.read_int_any(name).unwrap_or(0) as i32;
    let speed = root.read_real_bounds("point velocity");
    let (sequences, frames) = contrail_frames(reader, root);
    Some(H2ContrailDef {
        rate: real("point generation rate", 0.0),
        speed: [speed.lower, speed.upper],
        cone: real("point velocity cone angle", 0.0),
        scales: ContrailScales::read(root),
        shape: root
            .read_enum_option("render type")
            .as_deref()
            .and_then(ContrailShape::named),
        repeats: [real("texture repeats u", 1.0), real("texture repeats v", 1.0)],
        scroll: [real("texture animation u", 0.0), real("texture animation v", 0.0)],
        animation_rate: real("animation rate", 0.0),
        sequences,
        first_sequence: short("first sequence index"),
        sequence_count: short("sequence count"),
        first_point_unfaded: flagged("first point unfaded"),
        last_point_unfaded: flagged("last point unfaded"),
        edge_fades_slowly: flagged("edge effect fades slowly"),
        // `contrail_fade` fades a number with no name as perpendicular.
        fade_mode: FadeMode::read(root, "framebuffer fade mode")
            .unwrap_or(FadeMode::WhenPerpendicular),
        blend: blend_named(
            &root
                .read_enum_option("framebuffer blend function")
                .unwrap_or_default(),
        ),
        own_color: flagged("dont't inherit object change color"),
        states,
        frames,
    })
}

/// `object_attachment`s of group `cont`, at up to four markers of their
/// name (`contrail_new`), or the object's origin for no name.
pub(in crate::app::model_preview) fn read_h2_contrails(
    reader: &TagReader,
    object: &TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> Vec<H2ContrailAt> {
    let mut found = Vec::new();
    for attachment in h2_attachments_of(object, *b"cont") {
        let Some(def) = read_contrail(reader, &attachment.path) else {
            continue;
        };
        let def = Arc::new(def);
        // `contrail_vertex_builder` (halo2_tag_test sub_6D15E0) takes the
        // attachment's change colour unless the contrail opts out.
        let change_color = attachment.change_color.filter(|_| !def.own_color);
        for marker in h2_markers(markers, &attachment.marker, CONTRAIL_MARKERS) {
            let (place, node) = frame(&marker);
            found.push(H2ContrailAt {
                object: owner,
                only_under: marker.only_under,
                node,
                position: place.position,
                forward: place.axes[0],
                scale_by: attachment.scale_by.clone(),
                change_color,
                def: Arc::clone(&def),
            });
        }
    }
    found
}

/// A `contrail_point_datum`.
#[derive(Debug, Clone)]
struct Point {
    place: [f32; 3],
    velocity: [f32; 3],
    /// Before the first state until the first update.
    state: i32,
    age: f32,
    inverse: f32,
    moving_on: bool,
    done: bool,
    /// The game's first update leaves a new point where it was let go.
    new: bool,
    scale: f32,
}

impl Point {
    fn new(place: [f32; 3], velocity: [f32; 3], scale: f32) -> Self {
        Self {
            place,
            velocity,
            state: -1,
            age: 0.0,
            inverse: 0.0,
            moving_on: true,
            done: false,
            new: true,
            scale,
        }
    }
}

fn next_random(random: &mut u32) -> f32 {
    *random = lcg_step(*random);
    high16_over_65536(*random)
}

#[derive(Debug, Clone, Default)]
struct RunningContrail {
    /// Newest first, as the game links them: a deque, as a point joins at
    /// the front every spawn.
    points: VecDeque<Point>,
    /// Time to the next point: the countdown of `sub_1C0910`, untouched
    /// while the contrail is off.
    until_next: f32,
    /// The function's on-bit as last seen; none before `contrail_new`.
    on: Option<bool>,
    /// The function value of the last step, which the ribbon's texture
    /// repeats scale by.
    value: f32,
    sequence: ContrailSequence,
    /// The texture's u and v offsets.
    scroll: [f32; 2],
    random: u32,
}

/// `contrail_point_scaled_range`, with `flag` the scale flag of the lower bound.
fn scaled_range(bounds: [f32; 2], scaled: [bool; 6], flag: usize, scale: f32, random: f32) -> f32 {
    let lower = bounds[0] * if scaled[flag] { scale } else { 1.0 };
    let delta = (bounds[1] - bounds[0]) * if scaled[flag + 1] { scale } else { 1.0 };
    lower + random * delta
}

/// `contrail_update_points`: time in a state, then on the way to the next.
fn step_point(point: &mut Point, states: &[PointState], dt: f32, random: &mut u32) {
    if point.done {
        return;
    }
    point.age += point.inverse * dt;
    while point.inverse == 0.0 || point.age > 1.0 {
        let seconds = if point.moving_on {
            point.state += 1;
            point.moving_on = false;
            let state = &states[point.state as usize];
            scaled_range(
                state.duration,
                state.scaled,
                0,
                point.scale,
                next_random(random),
            )
        } else if point.state as usize + 1 >= states.len() {
            point.done = true;
            return;
        } else {
            point.moving_on = true;
            let state = &states[point.state as usize];
            scaled_range(
                state.transition,
                state.scaled,
                2,
                point.scale,
                next_random(random),
            )
        };
        point.age = 0.0;
        point.inverse = if seconds != 0.0 { seconds.recip() } else { 0.0 };
    }
    if point.new {
        point.new = false;
    } else {
        let state = &states[point.state as usize];
        if let Some(physics) = &state.physics {
            physics.step(&mut point.place, &mut point.velocity, state.width * 0.5, dt);
        }
    }
}

/// Width and color, blended on the way between two states.
fn point_look(point: &Point, states: &[PointState]) -> (f32, [f32; 4]) {
    let at = |state: &PointState| {
        let color_by = if state.scaled[5] { point.scale } else { 1.0 };
        let [low, high] = state.colors;
        let color: [f32; 4] =
            std::array::from_fn(|channel| low[channel] + (high[channel] - low[channel]) * color_by);
        (
            state.width * if state.scaled[4] { point.scale } else { 1.0 },
            color,
        )
    };
    let (width, color) = at(&states[point.state.max(0) as usize]);
    if !point.moving_on {
        return (width, color);
    }
    let (next_width, next) = at(&states[(point.state + 1) as usize]);
    (
        width + (next_width - width) * point.age,
        std::array::from_fn(|channel| {
            color[channel] + (next[channel] - color[channel]) * point.age
        }),
    )
}

impl H2ContrailAt {
    pub(crate) fn scale_name(&self) -> &str {
        &self.scale_by
    }

    /// Every image of its bitmap, by index.
    pub(crate) fn frames(&self) -> &[Option<Arc<Image>>] {
        &self.def.frames
    }

    pub(crate) fn blend(&self) -> Gen3Blend {
        self.def.blend
    }
}

/// One ribbon segment: its corners (place, then u and v) and each corner's
/// colour, as the vertex builder writes one per vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct H2ContrailQuad {
    pub(crate) corners: [[f32; 5]; 4],
    pub(crate) colors: [[f32; 4]; 4],
}

impl H2ContrailQuad {
    /// One colour for the whole segment: the mean of its corners'.
    #[cfg(test)]
    pub(crate) fn mean_color(&self) -> [f32; 4] {
        crate::app::model_preview::common::sprites::mean_color(&self.colors)
    }
}

/// `sub_1C09E0`: `count` points let go at the marker `origin`, aimed into
/// the tag's cone round `forward`, spread from the head point to the marker
/// (one only, with no head); `density` is the function value they are born
/// with.
fn add_points(
    def: &H2ContrailDef,
    running: &mut RunningContrail,
    origin: [f32; 3],
    forward: [f32; 3],
    density: f32,
    count: usize,
) {
    let cone = scaled_by(def.cone, def.scales.cone, density);
    let head = running
        .points
        .front()
        .map(|point| (point.place, point.velocity, point.scale));
    let count = if head.is_none() { count.min(1) } else { count };
    for added in 1..=count {
        // A full pool refuses the point; the game's is shared.
        if running.points.len() >= MOST_POINTS {
            break;
        }
        // `random_vector3d_in_cone`, near enough for what is mostly a narrow one.
        let spread = cone * next_random(&mut running.random);
        let turn = next_random(&mut running.random) * std::f32::consts::TAU;
        let side = cross(forward, [0.0, 0.0, 1.0]);
        let side = checked_unit(side).unwrap_or([0.0, 1.0, 0.0]);
        let lift = cross(side, forward);
        let direction: [f32; 3] = std::array::from_fn(|axis| {
            forward[axis] * spread.cos()
                + (side[axis] * turn.cos() + lift[axis] * turn.sin()) * spread.sin()
        });
        // `contrail_scale_random_value`: lower and delta each by their flag.
        let lower = scaled_by(def.speed[0], def.scales.velocity[0], density);
        let delta = scaled_by(def.speed[1] - def.speed[0], def.scales.velocity[1], density);
        let speed = lower + delta * next_random(&mut running.random);
        let velocity = direction.map(|axis| axis * speed);
        let (place, velocity, scale) = spread_point(head, (origin, velocity, density), added, count);
        running.points.push_front(Point::new(place, velocity, scale));
    }
}

/// What a slot keeps of its contrails.
#[derive(Debug, Clone, Default)]
pub(crate) struct H2ContrailField {
    clock: SimClock,
    running: Vec<RunningContrail>,
}

impl H2ContrailField {
    pub(crate) fn advance<'v>(
        &mut self,
        contrails: &[H2ContrailAt],
        values: impl Fn(u8) -> Option<&'v FunctionValues>,
        bones: Option<&[[f32; 4]]>,
        time: f32,
        load: u64,
    ) {
        if self.clock.needs_reset(time, load) {
            self.running = contrails
                .iter()
                .enumerate()
                .map(|(at, contrail)| {
                    let mut running = RunningContrail {
                        random: at as u32 * 977 + 1,
                        ..Default::default()
                    };
                    // `contrail_new` starts at frame 0 of a random sequence.
                    let def = &contrail.def;
                    let RunningContrail {
                        sequence, random, ..
                    } = &mut running;
                    sequence.next_frame(&def.sequences, def.first_sequence, def.sequence_count, || {
                        next_random(random)
                    });
                    running
                })
                .collect();
            self.clock.start(time - PRE_ROLL);
        }
        // `game_frame` runs `contrails_update` each frame, by the frame's time.
        let now = self.clock.resume(time, PRE_ROLL);
        // What each contrail spawns at, read once for the frame: it is the frame's function
        // value and the contrail's own name, so every step in the loop below would answer the
        // same question -- and a field that has just reset replays its pre-roll, which is
        // `PRE_ROLL / (1/60)` = 240 steps. `values` scans the objects
        // attached to the frame, so the repetition was a scan per contrail per step.
        let scales: Vec<f32> = contrails
            .iter()
            .map(|contrail| {
                if contrail.scale_by.is_empty() {
                    1.0
                } else {
                    attachment_value(&contrail.scale_by, values(contrail.object))
                }
            })
            .collect();
        for step in frame_steps(now, time) {
            for ((contrail, &value), running) in
                contrails.iter().zip(&scales).zip(&mut self.running)
            {
                let def = &*contrail.def;
                let (origin, forward) =
                    posed_on(contrail.node, contrail.position, contrail.forward, bones);
                // A unit again: a scaled node's rows would throw every point
                // that much faster.
                let forward = unit_unless_under_micro(forward);
                // `object_get_function_value`'s on-bit: the frame carries
                // values alone, so a value above nothing is on.
                let on = value > 0.0;
                running.value = value;
                match running.on {
                    // `contrail_new` lets go one point if it starts on.
                    None => {
                        if on {
                            add_points(def, running, origin, forward, value, 1);
                        }
                    }
                    // Turning on or off lets go one point of no density.
                    Some(was) if was != on => {
                        add_points(def, running, origin, forward, 0.0, 1);
                    }
                    Some(_) => {}
                }
                running.on = Some(on);
                if on {
                    let rate = scaled_by(def.rate, def.scales.rate, value);
                    let due = points_due(&mut running.until_next, rate, step, MOST_POINTS);
                    if due > 0 {
                        add_points(def, running, origin, forward, value, due);
                    }
                }
                // `contrails_update` scrolls and steps the sequence only for a
                // tag whose own texture animation moves (0x1C0536).
                if def.scroll[0] > 0.0 || def.scroll[1] > 0.0 {
                    let scroll = |at: usize| scaled_by(def.scroll[at], def.scales.scroll[at], value);
                    running.scroll[0] -= scroll(0) * step;
                    running.scroll[1] += scroll(1) * step;
                    let rate = scaled_by(def.animation_rate, def.scales.animation_rate, value);
                    let RunningContrail {
                        sequence, random, ..
                    } = &mut *running;
                    sequence.advance(
                        rate,
                        step,
                        &def.sequences,
                        def.first_sequence,
                        def.sequence_count,
                        || next_random(random),
                    );
                }
                let RunningContrail { points, random, .. } = &mut *running;
                for point in points.iter_mut() {
                    step_point(point, &def.states, step, random);
                }
                trim_done_tail(points, |point| point.done);
            }
        }
        self.clock.record(time);
    }

    /// The image of its bitmap contrail `index` shows: image 0 before it runs.
    pub(crate) fn image(&self, index: usize, contrail: &H2ContrailAt) -> usize {
        self.running
            .get(index)
            .map_or(0, |running| running.sequence.image(&contrail.def.sequences))
    }

    /// The vertex builder (0x14A480), a quad between each two points into
    /// `quads`, each point's colour tinted by its object's `change_colors`
    /// channel the contrail takes, if any (white otherwise), and faded by
    /// `contrail_fade`.
    pub(crate) fn quads(
        &self,
        index: usize,
        contrail: &H2ContrailAt,
        view: &ViewFrame,
        change_colors: &[[f32; 3]; 4],
        quads: &mut Vec<H2ContrailQuad>,
    ) {
        quads.clear();
        let Some(running) = self
            .running
            .get(index)
            .filter(|running| running.points.len() >= 2)
        else {
            return;
        };
        let def = &*contrail.def;
        // The game logs the rest as unsupported, and draws nothing.
        let Some(shape) = def.shape else {
            return;
        };
        let points = &running.points;
        let last = points.len() - 1;
        // After the point's colour lerp, before the alpha fade: red, green
        // and blue by the change colour, alpha untouched.
        let tint = contrail
            .change_color
            .and_then(|channel| change_colors.get(channel))
            .copied()
            .unwrap_or([1.0; 3]);
        let repeats_u = scaled_by(def.repeats[0], def.scales.repeats[0], running.value);
        let repeats_v = scaled_by(def.repeats[1], def.scales.repeats[1], running.value);
        let [u_offset, v_offset] = running.scroll;
        let vertex = |at: usize| {
            let point = &points[at];
            let (width, [alpha, red, green, blue]) = point_look(point, &def.states);
            let (across, normal) = ribbon_axes(shape, points, at, view.eye);
            let to_eye: [f32; 3] = std::array::from_fn(|axis| view.eye[axis] - point.place[axis]);
            let fade = contrail_fade(def.fade_mode, def.edge_fades_slowly, normal, to_eye);
            let alpha = (alpha * fade).clamp(0.0, 1.0);
            // The head's pair and the tail's go clear unless flagged unfaded,
            // however few points there are.
            let ends = (at == 0 && !def.first_point_unfaded) || (at == last && !def.last_point_unfaded);
            let alpha = if ends { 0.0 } else { alpha };
            let across = across.map(|axis| axis * width * 0.5);
            let u = u_offset - at as f32 * repeats_u;
            let place = point.place;
            let side = |sign: f32, v: f32| -> [f32; 5] {
                let [x, y, z] = std::array::from_fn(|axis| place[axis] + across[axis] * sign);
                [x, y, z, u, v]
            };
            (
                side(1.0, v_offset),
                side(-1.0, v_offset + repeats_v),
                [red * tint[0], green * tint[1], blue * tint[2], alpha],
            )
        };
        let mut current = vertex(0);
        for at in 0..last {
            let (top, bottom, near) = current;
            let next = vertex(at + 1);
            current = next;
            let (next_top, next_bottom, far) = next;
            quads.push(H2ContrailQuad {
                corners: [top, next_top, bottom, next_bottom],
                colors: [near, far, near, far],
            });
        }
    }
}

/// Which way the ribbon lies across point `at` of `points` (newest first),
/// and the normal `contrail_fade` takes, by `shape`. `along` runs from the
/// newer point to the older (the head takes its older neighbour); the side
/// `across` points to gets v at the offset.
fn ribbon_axes(
    shape: ContrailShape,
    points: &VecDeque<Point>,
    at: usize,
    eye: [f32; 3],
) -> ([f32; 3], [f32; 3]) {
    let (newer, older) = if at == 0 {
        (&points[0], &points[1])
    } else {
        (&points[at - 1], &points[at])
    };
    let along: [f32; 3] = std::array::from_fn(|axis| older.place[axis] - newer.place[axis]);
    let up = [0.0, 0.0, 1.0];
    let flat = checked_unit([-along[1], along[0], 0.0]);
    match shape {
        ContrailShape::Vertical => (up, flat.unwrap_or(up)),
        ContrailShape::Horizontal => (flat.unwrap_or(up), up),
        ContrailShape::ViewerFacing => {
            let to_eye: [f32; 3] = std::array::from_fn(|axis| eye[axis] - newer.place[axis]);
            let across = checked_unit(cross(to_eye, along)).unwrap_or(up);
            (across, unit_or_up(cross(along, across)))
        }
    }
}

attached!(keeps function: H2ContrailAt);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::common::clock::resume_point;

    /// A contrail's scale is the frame's function value, read per contrail -- not per
    /// contrail per step. A field that has just reset replays `PRE_ROLL` of its own history,
    /// which is 240 steps, and each one used to ask the frame again.
    #[test]
    fn a_contrail_step_reads_the_frames_values_once_per_contrail() {
        use std::cell::Cell;

        let mut values = FunctionValues::new();
        values.insert("speed".to_owned(), 2.0);
        values.insert("thin".to_owned(), 0.25);
        let contrails = vec![
            contrail(0, "speed"),
            contrail(1, "thin"),
            contrail(0, ""),
            contrail(2, "speed"),
        ];
        let asks = Cell::new(0usize);
        let mut field = H2ContrailField::default();
        field.advance(
            &contrails,
            |object| {
                asks.set(asks.get() + 1);
                values_for(&values, object)
            },
            None,
            0.5,
            0,
        );
        let steps = frame_steps(0.5 - PRE_ROLL, 0.5).count();
        assert!(
            steps > 100,
            "a reset is supposed to replay its pre-roll; this one stepped {steps}"
        );
        // The third names no function, so it never asks: reading them is what `scale_by` is for.
        let named = contrails.iter().filter(|c| !c.scale_by.is_empty()).count();
        assert_eq!(
            asks.get(),
            named,
            "one frame asked the frame for its values {} times for {} contrails ({} of them \
             with a scale name), across {steps} steps -- the step loop still reads them per step",
            asks.get(),
            contrails.len(),
            named
        );

        // It is a read, not a skip: the value reached the points it spawns, and a different
        // value would have spawned differently.
        let scales: Vec<f32> = field
            .running
            .iter()
            .filter_map(|running| running.points.back())
            .map(|point| point.scale)
            .collect();
        assert!(
            !scales.is_empty(),
            "nothing spawned, so asking nothing would have passed too"
        );
        let mut quiet = H2ContrailField::default();
        quiet.advance(&contrails, |_| None, None, 0.5, 0);
        let without: Vec<f32> = quiet
            .running
            .iter()
            .filter_map(|running| running.points.back())
            .map(|point| point.scale)
            .collect();
        assert_ne!(
            scales, without,
            "the frame's values make no difference to what a contrail spawns at"
        );
        // The step asks once per contrail whether there are points to fill or not.
        let asks = Cell::new(0usize);
        let mut again = H2ContrailField::default();
        again.advance(
            &contrails,
            |object| {
                asks.set(asks.get() + 1);
                values_for(&values, object)
            },
            None,
            1.5,
            0,
        );
        assert_eq!(
            asks.get(),
            named,
            "a second frame asked {} times for {} contrails that name a function",
            asks.get(),
            named
        );

        fn values_for(values: &FunctionValues, object: u8) -> Option<&FunctionValues> {
            // Object 0 and 1 carry functions; 2 has none attached, as a real frame answers.
            (object <= 1).then_some(values)
        }
    }

    /// A contrail held at its point cap owes nothing for what the cap
    /// refused, so once its function turns it off it lets go of nothing more.
    #[test]
    fn a_saturated_contrail_turned_off_spawns_no_backlog() {
        let mut fast = contrail(0, "on");
        let def = Arc::make_mut(&mut fast.def);
        def.rate = 10_000.0;
        def.states = vec![state(0.05, 0.0), state(0.0, 0.0)];
        let contrails = vec![fast];
        let on = FunctionValues::from([("on".to_owned(), 1.0)]);
        let off = FunctionValues::from([("on".to_owned(), 0.0)]);
        let mut field = H2ContrailField::default();
        field.advance(&contrails, |_| Some(&on), None, 0.5, 0);
        assert!(!field.running[0].points.is_empty(), "it was spawning");
        field.advance(&contrails, |_| Some(&off), None, 2.0, 0);
        assert!(
            field.running[0].points.is_empty(),
            "{} points let go after the contrail was turned off",
            field.running[0].points.len()
        );
    }

    /// A contrail lets go of its rate a second, newest first, over the
    /// pre-roll a fresh field replays; time run back starts it over.
    #[test]
    fn a_contrail_spawns_at_its_rate_newest_first_and_starts_over_when_time_runs_back() {
        let mut slow = contrail(0, "");
        let def = Arc::make_mut(&mut slow.def);
        def.rate = 10.0;
        def.states = vec![state(100.0, 0.0), state(0.0, 0.0)];
        let contrails = vec![slow];
        let mut field = H2ContrailField::default();
        field.advance(&contrails, |_| None, None, 0.5, 0);
        // `contrail_new`'s point, then one at once and one every tenth of a
        // second after.
        let count = field.running[0].points.len();
        assert!((40..=43).contains(&count), "{count} points over the 4 s pre-roll");
        let points = &field.running[0].points;
        assert!(
            points.front().unwrap().age <= points.back().unwrap().age,
            "the newest point is first"
        );
        // A 9.5 s jump is a stall: it picks up at `resume_point`, one frame
        // gap past the pre-roll before 10 s, and spawns at the rate from there.
        field.advance(&contrails, |_| None, None, 10.0, 0);
        let resumed = resume_point(0.5, 10.0, PRE_ROLL);
        let owed = ((10.0 - resumed) * 10.0) as usize;
        let after = field.running[0].points.len();
        assert!(
            (count + owed - 2..=count + owed + 2).contains(&after),
            "{after} points after resuming at {resumed} s from {count}"
        );
        field.advance(&contrails, |_| None, None, 0.5, 0);
        let again = field.running[0].points.len();
        assert!((40..=43).contains(&again), "{again} points after time ran back");
    }

    /// Points let go of the tail as they finish their last state, oldest
    /// first, so a short-lived contrail holds about a life's worth.
    #[test]
    fn finished_points_go_from_the_tail() {
        let mut brief = contrail(0, "");
        let def = Arc::make_mut(&mut brief.def);
        def.rate = 10.0;
        def.states = vec![state(0.5, 0.0), state(0.0, 0.0)];
        let contrails = vec![brief];
        let mut field = H2ContrailField::default();
        field.advance(&contrails, |_| None, None, 0.5, 0);
        let count = field.running[0].points.len();
        assert!(count < 10, "{count} points held; about half a second's should be");
        // `contrail_update_points` keeps one done point as the tail's anchor
        // until the point before it is done too (WP15-a-S7-01): only the
        // tail may be done.
        let points = &field.running[0].points;
        assert!(points.iter().take(count - 1).all(|point| !point.done));
    }

    /// A ribbon is a quad between each two points, none for a render type
    /// the game does not draw, each corner coloured by its own point.
    #[test]
    fn a_ribbon_is_a_quad_between_each_two_points_its_ends_faded() {
        let view = ViewFrame {
            eye: [0.0, -10.0, 0.0],
            forward: [0.0, 1.0, 0.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
        };
        let mut drawn = contrail(0, "");
        let def = Arc::make_mut(&mut drawn.def);
        def.rate = 10.0;
        def.states = vec![state(100.0, 0.0), state(0.0, 0.0)];
        def.shape = Some(ContrailShape::ViewerFacing);
        let contrails = vec![drawn];
        let mut field = H2ContrailField::default();
        field.advance(&contrails, |_| None, None, 0.5, 0);
        let count = field.running[0].points.len();
        assert!(count > 2);
        let white = [[1.0; 3]; 4];
        let mut quads = Vec::new();
        field.quads(0, &contrails[0], &view, &white, &mut quads);
        assert_eq!(quads.len(), count - 1);
        // WP15-a-S5-01: the ends go clear at their own corners, the
        // neighbouring corners keep their point's alpha.
        assert_eq!(quads[0].colors[0][3], 0.0, "the head's corners");
        assert_eq!(quads[0].colors[2][3], 0.0);
        assert!(quads[0].colors[1][3] > 0.0, "the next point's corners keep theirs");
        let tail = quads.last().unwrap();
        assert_eq!(tail.colors[1][3], 0.0, "the tail's corners");
        assert_eq!(tail.colors[3][3], 0.0);
        assert!(tail.colors[0][3] > 0.0);
        assert!(quads[0].mean_color()[3] < quads[count / 2].mean_color()[3]);
        let unsupported = H2ContrailAt {
            def: Arc::new(H2ContrailDef {
                shape: None,
                ..(*contrails[0].def).clone()
            }),
            ..contrails[0].clone()
        };
        let mut none = vec![quads[0]];
        field.quads(0, &unsupported, &view, &white, &mut none);
        assert!(none.is_empty(), "and the list is cleared, not appended to");
        // WP15-a-S4-01: a contrail that takes change colour B is tinted by
        // it in red, green and blue, its alpha untouched; one that takes
        // none stays as its states colour it.
        let colors = [[1.0; 3], [0.5, 0.25, 0.0], [1.0; 3], [1.0; 3]];
        let tinted = H2ContrailAt {
            change_color: Some(1),
            ..contrails[0].clone()
        };
        let mut by_b = Vec::new();
        field.quads(0, &tinted, &view, &colors, &mut by_b);
        let middle = count / 2;
        let [red, green, blue, alpha] = quads[middle].colors[0];
        assert_eq!(by_b[middle].colors[0], [red * 0.5, green * 0.25, blue * 0.0, alpha]);
        let mut plain = Vec::new();
        field.quads(0, &contrails[0], &view, &colors, &mut plain);
        assert_eq!(plain, quads);
    }

    /// WP15-a-S5-01: a two-point contrail fades both ends -- the old rule
    /// spared the head below three points -- and `first point unfaded` /
    /// `last point unfaded` keep theirs.
    #[test]
    fn a_two_point_contrail_fades_both_ends_unless_flagged() {
        let view = ViewFrame {
            eye: [0.0, -10.0, 0.0],
            forward: [0.0, 1.0, 0.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
        };
        let mut at = contrail(0, "");
        Arc::make_mut(&mut at.def).shape = Some(ContrailShape::Vertical);
        let mut field = two_points([0.0; 3], [1.0, 0.0, 0.0]);
        let mut quads = Vec::new();
        field.quads(0, &at, &view, &[[1.0; 3]; 4], &mut quads);
        assert_eq!(quads.len(), 1);
        assert!(quads[0].colors.iter().all(|color| color[3] == 0.0));
        let def = Arc::make_mut(&mut at.def);
        def.first_point_unfaded = true;
        def.last_point_unfaded = true;
        field = two_points([0.0; 3], [1.0, 0.0, 0.0]);
        field.quads(0, &at, &view, &[[1.0; 3]; 4], &mut quads);
        assert!(quads[0].colors.iter().all(|color| color[3] > 0.0));
    }

    /// A field holding two points, the head at `head` and the
    /// tail at `tail`, in state 0.
    fn two_points(head: [f32; 3], tail: [f32; 3]) -> H2ContrailField {
        let point = |place| {
            let mut point = Point::new(place, [0.0; 3], 1.0);
            point.state = 0;
            point.moving_on = false;
            point.inverse = 1.0;
            point
        };
        H2ContrailField {
            running: vec![RunningContrail {
                points: VecDeque::from([point(head), point(tail)]),
                value: 1.0,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    /// WP15-a-S8-01: across a horizontal ribbon is along turned a quarter
    /// anticlockwise about z, across a viewer-facing one is the eye crossed
    /// with along; the side across points to takes v at the offset.
    #[test]
    fn a_ribbon_lies_across_as_the_vertex_builder_lays_it() {
        // Newest first: along runs from the head at the origin to +x.
        let points = VecDeque::from([
            Point::new([0.0; 3], [0.0; 3], 1.0),
            Point::new([1.0, 0.0, 0.0], [0.0; 3], 1.0),
        ]);
        let eye = [0.0, -10.0, 0.0];
        let (across, normal) = ribbon_axes(ContrailShape::Horizontal, &points, 0, eye);
        assert_eq!(across, [0.0, 1.0, 0.0]);
        assert_eq!(normal, [0.0, 0.0, 1.0]);
        let (across, normal) = ribbon_axes(ContrailShape::Vertical, &points, 1, eye);
        assert_eq!(across, [0.0, 0.0, 1.0]);
        assert_eq!(normal, [0.0, 1.0, 0.0]);
        // to_eye = eye - head = (0, -10, 0); cross((0, -10, 0), (1, 0, 0))
        // = (0, 0, 10), CE's `render_contrail` sign.
        let (across, _) = ribbon_axes(ContrailShape::ViewerFacing, &points, 0, eye);
        assert_eq!(across, [0.0, 0.0, 1.0]);
        let mut at = contrail(0, "");
        Arc::make_mut(&mut at.def).shape = Some(ContrailShape::Horizontal);
        let field = two_points([0.0; 3], [1.0, 0.0, 0.0]);
        let mut quads = Vec::new();
        let view = ViewFrame {
            eye,
            forward: [0.0, 1.0, 0.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
        };
        field.quads(0, &at, &view, &[[1.0; 3]; 4], &mut quads);
        let [top, _, bottom, _] = quads[0].corners;
        assert!(top[1] > 0.0 && top[4] == 0.0, "+across takes v = 0: {top:?}");
        assert!(bottom[1] < 0.0 && bottom[4] == 1.0, "-across takes v = repeats: {bottom:?}");
    }

    /// WP15-a-S5-02: a contrail that fades when perpendicular is clear seen
    /// edge on and whole seen face on; with no fade mode, whole either way.
    #[test]
    fn a_point_fades_by_how_its_ribbon_faces_the_eye() {
        let mut at = contrail(0, "");
        let def = Arc::make_mut(&mut at.def);
        def.shape = Some(ContrailShape::Horizontal);
        def.first_point_unfaded = true;
        def.last_point_unfaded = true;
        def.fade_mode = FadeMode::WhenPerpendicular;
        let field = two_points([0.0; 3], [1.0, 0.0, 0.0]);
        let looking = |eye: [f32; 3]| ViewFrame {
            eye,
            forward: [0.0, 1.0, 0.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
        };
        let mut quads = Vec::new();
        field.quads(0, &at, &looking([0.0, 0.0, 10.0]), &[[1.0; 3]; 4], &mut quads);
        let face_on = quads[0].colors[0][3];
        field.quads(0, &at, &looking([0.0, -10.0, 0.0]), &[[1.0; 3]; 4], &mut quads);
        let edge_on = quads[0].colors[0][3];
        assert!(face_on > 0.9 && edge_on < 0.01, "{face_on} {edge_on}");
        Arc::make_mut(&mut at.def).fade_mode = FadeMode::None;
        field.quads(0, &at, &looking([0.0, -10.0, 0.0]), &[[1.0; 3]; 4], &mut quads);
        assert_eq!(quads[0].colors[0][3], face_on);
    }

    /// WP15-a-S3-03: the texture scrolls u down and v up by the scaled
    /// animation rates, and the repeats scale by the function value, where
    /// the root scale flags say; a tag whose raw animation is nothing does
    /// not scroll.
    #[test]
    fn a_contrail_scrolls_and_repeats_by_its_scale_flags() {
        let mut at = contrail(0, "half");
        let def = Arc::make_mut(&mut at.def);
        def.scroll = [2.0, 4.0];
        def.scales.scroll = [true, false];
        def.repeats = [3.0, 1.0];
        def.scales.repeats = [true, false];
        def.shape = Some(ContrailShape::Vertical);
        let half = FunctionValues::from([("half".to_owned(), 0.5)]);
        let mut field = H2ContrailField::default();
        field.advance(std::slice::from_ref(&at), |_| Some(&half), None, 0.0, 0);
        field.advance(std::slice::from_ref(&at), |_| Some(&half), None, 1.0, 0);
        let [u, v] = field.running[0].scroll;
        let seconds = 1.0 + PRE_ROLL;
        assert!((u + 1.0 * seconds).abs() < 0.05, "u -= 2 * 0.5 a second: {u}");
        assert!((v - 4.0 * seconds).abs() < 0.05, "v += 4 a second, unscaled: {v}");
        let view = ViewFrame {
            eye: [0.0, -10.0, 0.0],
            forward: [0.0, 1.0, 0.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
        };
        let mut quads = Vec::new();
        field.quads(0, &at, &view, &[[1.0; 3]; 4], &mut quads);
        let [top, next_top, ..] = quads[0].corners;
        assert!((top[3] - u).abs() < 1e-4 && (top[4] - v).abs() < 1e-4);
        assert!((top[3] - next_top[3] - 1.5).abs() < 1e-4, "repeats u 3 * 0.5 a point");
        // Raw animation of nothing: no scroll, even scaled.
        let still = H2ContrailAt {
            def: Arc::new(H2ContrailDef {
                scroll: [0.0, 0.0],
                ..(*at.def).clone()
            }),
            ..at.clone()
        };
        let mut field = H2ContrailField::default();
        field.advance(std::slice::from_ref(&still), |_| Some(&half), None, 1.0, 0);
        assert_eq!(field.running[0].scroll, [0.0, 0.0]);
    }

    /// WP15-a-S3-03: the point generation rate scales by the function
    /// value where its scale flag is set, and not where it is not.
    #[test]
    fn a_contrail_lets_go_at_its_scaled_rate() {
        let points_at = |scaled: bool| {
            let mut at = contrail(0, "half");
            let def = Arc::make_mut(&mut at.def);
            def.rate = 10.0;
            def.states = vec![state(100.0, 0.0), state(0.0, 0.0)];
            def.scales.rate = scaled;
            let half = FunctionValues::from([("half".to_owned(), 0.5)]);
            let mut field = H2ContrailField::default();
            field.advance(&[at], |_| Some(&half), None, 0.0, 0);
            field.running[0].points.len()
        };
        let (scaled, unscaled) = (points_at(true), points_at(false));
        assert!((19..=23).contains(&scaled), "5 a second over the pre-roll: {scaled}");
        assert!((39..=43).contains(&unscaled), "10 a second: {unscaled}");
    }

    /// WP15-a-S4-02: a contrail starts at frame 0 of a sequence of the tag's
    /// range, steps at the animation rate while its texture animates, and
    /// shows that frame's image.
    #[test]
    fn a_contrail_steps_through_its_sequence() {
        let mut at = contrail(0, "");
        let def = Arc::make_mut(&mut at.def);
        def.sequences = vec![[0, 1], [1, 4]];
        def.first_sequence = 1;
        def.sequence_count = 1;
        def.animation_rate = 10.0;
        def.scroll = [0.0, 1.0];
        let mut field = H2ContrailField::default();
        field.advance(std::slice::from_ref(&at), |_| None, None, 0.0, 0);
        let image = field.image(0, &at);
        assert!((1..5).contains(&image), "an image of sequence 1, not image 0: {image}");
        let first = field.running[0].sequence;
        field.advance(std::slice::from_ref(&at), |_| None, None, 0.15, 0);
        assert_ne!(field.running[0].sequence.frame, first.frame, "it stepped");
        // Without texture animation it holds its frame (0x1C0536).
        let still = H2ContrailAt {
            def: Arc::new(H2ContrailDef {
                scroll: [0.0, 0.0],
                ..(*at.def).clone()
            }),
            ..at.clone()
        };
        let mut field = H2ContrailField::default();
        field.advance(std::slice::from_ref(&still), |_| None, None, 0.0, 0);
        let held = field.running[0].sequence;
        field.advance(std::slice::from_ref(&still), |_| None, None, 0.15, 0);
        assert_eq!(field.running[0].sequence, held);
        assert_eq!(held.frame, 0);
    }

    /// WP15-a-S7-02: turning off lets go exactly one point, of no density,
    /// and an off contrail owes nothing for the time it was off.
    #[test]
    fn turning_off_lets_go_one_point_of_no_density() {
        let mut at = contrail(0, "on");
        let def = Arc::make_mut(&mut at.def);
        def.rate = 0.3;
        def.states = vec![state(100.0, 0.0), state(0.0, 0.0)];
        let on = FunctionValues::from([("on".to_owned(), 1.0)]);
        let off = FunctionValues::from([("on".to_owned(), 0.0)]);
        let contrails = [at];
        let mut field = H2ContrailField::default();
        field.advance(&contrails, |_| Some(&on), None, 0.0, 0);
        let before = field.running[0].points.len();
        field.advance(&contrails, |_| Some(&off), None, 1.0 / 60.0, 0);
        let running = &field.running[0];
        assert_eq!(running.points.len(), before + 1);
        assert_eq!(running.points[0].scale, 0.0);
        field.advance(&contrails, |_| Some(&off), None, 3.0, 0);
        assert_eq!(field.running[0].points.len(), before + 1, "nothing while off");
        // A point every 3.3 s, the next under 2.7 s away when it went off:
        // the 3 s off would have brought it due had the countdown run.
        field.advance(&contrails, |_| Some(&on), None, 3.0 + 1.0 / 60.0, 0);
        assert_eq!(
            field.running[0].points.len(),
            before + 2,
            "turning on lets go one, and owes nothing for the 3 s off"
        );
    }

    /// WP15-a-S7-03: a frame's points spread from the head to the marker:
    /// 120 a second at 60 a second on a marker moving a unit a frame lands
    /// them half a unit apart. Each lives a second, so the pre-roll leaves
    /// the 256-point pool room for the frame's new ones.
    #[test]
    fn a_frames_points_spread_toward_the_marker() {
        let mut at = contrail(0, "");
        let def = Arc::make_mut(&mut at.def);
        def.rate = 120.0;
        def.states = vec![state(1.0, 0.0), state(0.0, 0.0)];
        def.speed = [0.0, 0.0];
        let mut field = H2ContrailField::default();
        let step = 1.0 / 60.0;
        // Node 0's rows, carrying it a unit along x each frame.
        let bones_at = |x: f32| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let mut time = 0.0;
        let bones = bones_at(0.0);
        field.advance(std::slice::from_ref(&at), |_| None, Some(&bones[..]), time, 0);
        for frame in 1..4 {
            time += step;
            let bones = bones_at(frame as f32);
            field.advance(std::slice::from_ref(&at), |_| None, Some(&bones[..]), time, 0);
        }
        // Two or so a frame: the newest on the marker, the one before part
        // way back to the last frame's head -- not both on the marker.
        let points = &field.running[0].points;
        assert_eq!(points[0].place[0], 3.0);
        let gap = points[0].place[0] - points[1].place[0];
        assert!(gap > 0.2 && gap < 0.8, "{gap}");
    }

    /// A contrail at `object`, scaled by `scale_by` if it has one.
    fn contrail(object: u8, scale_by: &str) -> H2ContrailAt {
        H2ContrailAt {
            object,
            only_under: None,
            node: 0,
            position: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            scale_by: scale_by.to_owned(),
            change_color: None,
            def: Arc::new(H2ContrailDef {
                rate: 30.0,
                speed: [1.0, 1.0],
                cone: 0.0,
                scales: ContrailScales::default(),
                shape: None,
                repeats: [1.0, 1.0],
                scroll: [0.0, 0.0],
                animation_rate: 0.0,
                sequences: Vec::new(),
                first_sequence: 0,
                sequence_count: 0,
                first_point_unfaded: false,
                last_point_unfaded: false,
                edge_fades_slowly: false,
                fade_mode: FadeMode::None,
                blend: blend_named(""),
                own_color: false,
                states: vec![state(1.0, 0.2), state(0.0, 0.0)],
                frames: Vec::new(),
            }),
        }
    }

    const SMOKE: LoadedPointPhysics = LoadedPointPhysics {
        mass: 0.001 * MASS_OF_DENSITY,
        density: 0.001,
        air_friction: 10.0,
        no_gravity: false,
    };

    fn state(duration: f32, transition: f32) -> PointState {
        PointState {
            duration: [duration; 2],
            transition: [transition; 2],
            physics: Some(SMOKE),
            width: 0.1,
            colors: [[0.0; 4], [1.0; 4]],
            scaled: [false, false, false, false, false, true],
        }
    }

    fn fresh() -> Point {
        Point::new([0.0; 3], [1.0, 0.0, 0.0], 0.5)
    }

    #[test]
    fn a_point_holds_moves_on_and_ends_at_the_last_state() {
        let states = [state(0.0, 1.0), state(0.0, 0.0)];
        let (mut point, mut random) = (fresh(), 1);
        step_point(&mut point, &states, 0.1, &mut random);
        assert!(
            point.moving_on,
            "a state of no duration goes straight to its way out"
        );
        assert_eq!(point.state, 0);
        for _ in 0..12 {
            step_point(&mut point, &states, 0.1, &mut random);
        }
        assert!(point.done, "and the last state has nowhere to go");
    }

    #[test]
    fn a_first_update_leaves_a_point_where_it_was_let_go() {
        let states = [state(1.0, 1.0), state(0.0, 0.0)];
        let (mut point, mut random) = (fresh(), 1);
        step_point(&mut point, &states, 0.1, &mut random);
        assert_eq!(point.place, [0.0; 3]);
        step_point(&mut point, &states, 0.1, &mut random);
        assert!(point.place[0] > 0.0);
    }

    #[test]
    fn what_has_no_physics_stays_where_it_was_let_go() {
        let mut still = state(1.0, 1.0);
        still.physics = None;
        let states = [still, state(0.0, 0.0)];
        let (mut point, mut random) = (fresh(), 1);
        for _ in 0..3 {
            step_point(&mut point, &states, 0.1, &mut random);
        }
        assert_eq!(point.place, [0.0; 3]);
    }

    #[test]
    fn smoke_lighter_than_air_rises_and_what_is_heavier_falls() {
        let rise = |physics: LoadedPointPhysics| {
            let (mut place, mut velocity) = ([0.0; 3], [0.0; 3]);
            for _ in 0..30 {
                physics.step(&mut place, &mut velocity, 0.05, 1.0 / 30.0);
            }
            place[2]
        };
        assert!(rise(SMOKE) > 0.0);
        assert!(
            rise(LoadedPointPhysics {
                density: 1.0,
                mass: MASS_OF_DENSITY,
                ..SMOKE
            }) < 0.0
        );
        assert_eq!(
            rise(LoadedPointPhysics {
                no_gravity: true,
                ..SMOKE
            }),
            0.0
        );
    }

    #[test]
    fn friction_takes_up_what_a_point_was_thrown_with() {
        let (mut place, mut velocity) = ([0.0; 3], [1.0, 0.0, 0.0]);
        SMOKE.step(&mut place, &mut velocity, 0.05, 1.0 / 30.0);
        assert!(velocity[0] < 1.0 && velocity[0] > 0.0);
        let free = LoadedPointPhysics {
            air_friction: 0.0,
            ..SMOKE
        };
        let mut velocity = [1.0, 0.0, 0.0];
        free.step(&mut place, &mut velocity, 0.05, 1.0 / 30.0);
        assert_eq!(velocity[0], 1.0);
    }

    #[test]
    fn a_range_is_scaled_only_where_the_tag_says() {
        let plain = [false; 6];
        assert_eq!(scaled_range([1.0, 3.0], plain, 0, 0.5, 0.5), 2.0);
        let lower = [true, false, false, false, false, false];
        assert_eq!(scaled_range([1.0, 3.0], lower, 0, 0.5, 0.5), 1.5);
        let delta = [false, true, false, false, false, false];
        assert_eq!(scaled_range([1.0, 3.0], delta, 0, 0.5, 0.5), 1.5);
        assert_eq!(
            scaled_range([1.0, 3.0], lower, 2, 0.5, 0.5),
            2.0,
            "the transition's flags are its own"
        );
    }

    #[test]
    fn a_shape_comes_from_its_render_type_and_the_unsupported_have_none() {
        assert_eq!(ContrailShape::named("vertical orientation"), Some(ContrailShape::Vertical));
        assert_eq!(ContrailShape::named("media mapped"), Some(ContrailShape::Horizontal));
        assert_eq!(ContrailShape::named("viewer facing"), Some(ContrailShape::ViewerFacing));
        assert_eq!(ContrailShape::named("parallel orientation"), None);
    }

    #[test]
    fn a_blend_comes_from_its_option_name() {
        assert_eq!(blend_named("add"), Gen3Blend::Additive);
        assert_eq!(blend_named("alpha blend"), Gen3Blend::AlphaBlend);
        assert_eq!(blend_named("alpha-multiply add"), Gen3Blend::PreMultiplied);
        assert_eq!(blend_named("multiply"), Gen3Blend::Multiply);
        assert_eq!(blend_named("double multiply"), Gen3Blend::DoubleMultiply);
        assert_eq!(blend_named("component max"), Gen3Blend::Maximum);
        assert_eq!(blend_named("none"), Gen3Blend::Opaque);
        for unmatched in ["subtract", "component min", "constant color blend", "inverse constant color blend"] {
            assert_eq!(blend_named(unmatched), Gen3Blend::AlphaBlend, "{unmatched}");
        }
    }

    #[test]
    fn color_is_scaled_where_the_tag_says() {
        let states = [state(1.0, 1.0), state(0.0, 0.0)];
        let (mut point, mut random) = (fresh(), 1);
        step_point(&mut point, &states, 0.01, &mut random);
        assert_eq!(point_look(&point, &states).1, [0.5; 4]);
        let mut plain = state(1.0, 1.0);
        plain.scaled = [false; 6];
        assert_eq!(
            point_look(&point, &[plain, plain]).1,
            [1.0; 4],
            "the upper bound, without"
        );
    }
}
