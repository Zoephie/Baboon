//! Halo 2's `contrail`: points let go at a marker, each stepping through the
//! tag's `point states`, drawn as a ribbon. Unlike Halo 3's they keep coming
//! from something standing still.

use crate::app::model_preview::common::marker::markers_named;
use crate::app::model_preview::common::attached::attachments_of;
use std::sync::Arc;

use blam_tags::{TagFieldData, TagFile, TagStruct};

use super::super::common::fields::{elements, function_slot_of, has_flag};
use super::super::common::image::Image;
use super::super::common::view::{ViewFrame, posed_on};
use super::super::effects::marker_name;
use super::super::functions::FunctionValues;
use super::super::gen3::shaders::Gen3Blend;
use super::super::materials::decode_image;
use super::super::{RenderModelPreviewMarker, SimClock, TagReader, frame_steps};
use super::lights::attachment_value;
use crate::app::model_preview::common::attached::attached;
use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::common::math::{checked_unit, cross, unit_unless_under_micro};
use crate::app::model_preview::common::random::{high16_over_65536, lcg_step};
use crate::app::model_preview::common::sprites::AntennaQuad;
use crate::core::shader_translate::SamplerKind;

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
    rate: f32,
    speed: [f32; 2],
    cone: f32,
    /// `render type`, as the ribbon draws it; none for the types the game
    /// logs as unsupported and draws nothing for.
    shape: Option<ContrailShape>,
    repeats: f32,
    repeats_v: f32,
    fade_first: bool,
    fade_last: bool,
    blend: Gen3Blend,
    states: Arc<Vec<PointState>>,
    bitmap: Option<Arc<Image>>,
    /// The attachment's `change color` channel, which tints every point's
    /// colour; none when it names none or the contrail sets `dont't inherit
    /// object change color`.
    change_color: Option<usize>,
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

/// `object_attachment`s of group `cont`, at every marker of their name.
pub(in crate::app::model_preview) fn read_h2_contrails(
    reader: &TagReader,
    object: &TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> Vec<H2ContrailAt> {
    let group = u32::from_be_bytes(*b"cont");
    let mut found = Vec::new();
    for (path, attachment) in attachments_of(object, group) {
        let Ok(tag) = reader.load(&path, "contrail", *b"cont") else {
            continue;
        };
        let root = tag.root();
        let states: Vec<PointState> = elements(root, "point states")
            .into_iter()
            .filter_map(|state| read_state(reader, state))
            .collect();
        if states.len() < 2 {
            continue;
        }
        let flagged = |wanted: &str| has_flag(root, "flags", wanted);
        let speed = root.read_real_bounds("point velocity");
        let bitmap = root
            .read_tag_ref_path("bitmap")
            .filter(|path| !path.is_empty());
        let bitmap = bitmap
            .and_then(|path| decode_image(reader, &path, SamplerKind::Texture2D, 0))
            .map(Arc::new);
        let states = Arc::new(states);
        let name = marker_name(attachment, "marker");
        // `contrail_vertex_builder` (halo2_tag_test sub_6D15E0) takes the
        // attachment's change colour unless the contrail opts out.
        let change_color = (!flagged("dont't inherit object change color"))
            .then(|| function_slot_of(attachment, "change color"))
            .flatten();
        for marker in markers_named(markers, &name)
        {
            let (place, node) = frame(marker);
            found.push(H2ContrailAt {
                object: owner,
                only_under: marker.only_under.clone(),
                node,
                position: place.position,
                forward: place.axes[0],
                scale_by: attachment
                    .read_string_id("primary scale")
                    .unwrap_or_default(),
                rate: root.read_real("point generation rate").unwrap_or(0.0),
                speed: [speed.lower, speed.upper],
                cone: root.read_real("point velocity cone angle").unwrap_or(0.0),
                shape: root
                    .read_enum_option("render type")
                    .as_deref()
                    .and_then(ContrailShape::named),
                repeats: root.read_real("texture repeats u").unwrap_or(1.0),
                repeats_v: root.read_real("texture repeats v").unwrap_or(1.0),
                fade_first: !flagged("first point unfaded"),
                fade_last: !flagged("last point unfaded"),
                blend: blend_named(
                    &root
                        .read_enum_option("framebuffer blend function")
                        .unwrap_or_default(),
                ),
                states: Arc::clone(&states),
                bitmap: bitmap.clone(),
                change_color,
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
    points: std::collections::VecDeque<Point>,
    owed: f32,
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

    pub(crate) fn bitmap(&self) -> Option<&Arc<Image>> {
        self.bitmap.as_ref()
    }

    pub(crate) fn blend(&self) -> Gen3Blend {
        self.blend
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
            self.running = (0..contrails.len())
                .map(|at| RunningContrail {
                    random: at as u32 * 977 + 1,
                    ..Default::default()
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
            for ((contrail, &scale), running) in
                contrails.iter().zip(&scales).zip(&mut self.running)
            {
                if scale > 0.0 {
                    running.owed += contrail.rate * step;
                }
                let (origin, forward) =
                    posed_on(contrail.node, contrail.position, contrail.forward, bones);
                // A unit again: a scaled node's rows would throw every point
                // that much faster.
                let forward = unit_unless_under_micro(forward);
                while running.owed >= 1.0 {
                    running.owed -= 1.0;
                    // A full pool refuses the point, and the debt with it:
                    // kept, it would be paid back as points expire, long
                    // after the contrail's function turned it off.
                    if running.points.len() >= MOST_POINTS {
                        running.owed = running.owed.fract();
                        break;
                    }
                    // `random_vector3d_in_cone`, near enough for what is mostly a narrow one.
                    let spread = contrail.cone * next_random(&mut running.random);
                    let turn = next_random(&mut running.random) * std::f32::consts::TAU;
                    let side = cross(forward, [0.0, 0.0, 1.0]);
                    let side = checked_unit(side).unwrap_or([0.0, 1.0, 0.0]);
                    let lift = cross(side, forward);
                    let direction: [f32; 3] = std::array::from_fn(|axis| {
                        forward[axis] * spread.cos()
                            + (side[axis] * turn.cos() + lift[axis] * turn.sin()) * spread.sin()
                    });
                    let speed = contrail.speed[0]
                        + (contrail.speed[1] - contrail.speed[0])
                            * next_random(&mut running.random);
                    running.points.push_front(Point::new(
                        origin,
                        direction.map(|axis| axis * speed),
                        scale,
                    ));
                }
                let RunningContrail { points, random, .. } = running;
                for point in points {
                    step_point(point, &contrail.states, step, random);
                }
                while running.points.back().is_some_and(|point| point.done) {
                    running.points.pop_back();
                }
            }
        }
        self.clock.record(time);
    }

    /// `contrail_vertex_builder`, a quad between each two points, each
    /// point's colour tinted by its object's `change_colors` channel the
    /// contrail takes, if any (white otherwise).
    pub(crate) fn quads(
        &self,
        index: usize,
        contrail: &H2ContrailAt,
        view: &ViewFrame,
        change_colors: &[[f32; 3]; 4],
    ) -> Vec<AntennaQuad> {
        let Some(running) = self
            .running
            .get(index)
            .filter(|running| running.points.len() >= 2)
        else {
            return Vec::new();
        };
        // The game logs the rest as unsupported, and draws nothing.
        let Some(shape) = contrail.shape else {
            return Vec::new();
        };
        let points = &running.points;
        let last = points.len() - 1;
        let across_at = |at: usize| -> Option<[f32; 3]> {
            let (a, b) = if at == 0 {
                (&points[0], &points[1])
            } else {
                (&points[at - 1], &points[at])
            };
            let along: [f32; 3] = std::array::from_fn(|axis| b.place[axis] - a.place[axis]);
            let to_eye: [f32; 3] = std::array::from_fn(|axis| view.eye[axis] - a.place[axis]);
            match shape {
                ContrailShape::Vertical => Some([0.0, 0.0, 1.0]),
                ContrailShape::Horizontal => checked_unit([along[1], -along[0], 0.0]),
                ContrailShape::ViewerFacing => checked_unit(cross(along, to_eye)),
            }
        };
        // After the point's colour lerp, before the alpha fade: red, green
        // and blue by the change colour, alpha untouched.
        let tint = contrail
            .change_color
            .and_then(|channel| change_colors.get(channel))
            .copied()
            .unwrap_or([1.0; 3]);
        let vertex = |at: usize| {
            let (width, [alpha, red, green, blue]) = point_look(&points[at], &contrail.states);
            let [red, green, blue] = [red * tint[0], green * tint[1], blue * tint[2]];
            let ends = (at == 0 && contrail.fade_first && points.len() > 2)
                || (at == last && contrail.fade_last);
            let alpha = if ends { 0.0 } else { alpha.clamp(0.0, 1.0) };
            let across = across_at(at)
                .unwrap_or([0.0, 0.0, 1.0])
                .map(|axis| axis * width * 0.5);
            let u = at as f32 * -contrail.repeats;
            let place = points[at].place;
            let side = |sign: f32, v: f32| -> [f32; 5] {
                let [x, y, z] = std::array::from_fn(|axis| place[axis] + across[axis] * sign);
                [x, y, z, u, v]
            };
            (
                side(1.0, 0.0),
                side(-1.0, contrail.repeats_v),
                [red, green, blue, alpha],
            )
        };
        (0..last)
            .map(|at| {
                let (top, bottom, near) = vertex(at);
                let (next_top, next_bottom, far) = vertex(at + 1);
                let color = std::array::from_fn(|channel| (near[channel] + far[channel]) * 0.5);
                AntennaQuad {
                    corners: [top, next_top, bottom, next_bottom],
                    color,
                }
            })
            .collect()
    }
}

attached!(keeps function: H2ContrailAt);

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::super::resume_point;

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
        fast.rate = 10_000.0;
        fast.states = Arc::new(vec![state(0.05, 0.0), state(0.0, 0.0)]);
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
        slow.rate = 10.0;
        slow.states = Arc::new(vec![state(100.0, 0.0), state(0.0, 0.0)]);
        let contrails = vec![slow];
        let mut field = H2ContrailField::default();
        field.advance(&contrails, |_| None, None, 0.5, 0);
        let count = field.running[0].points.len();
        assert!((38..=42).contains(&count), "{count} points over the 4 s pre-roll");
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
        assert!((38..=42).contains(&again), "{again} points after time ran back");
    }

    /// Points let go of the tail as they finish their last state, oldest
    /// first, so a short-lived contrail holds about a life's worth.
    #[test]
    fn finished_points_go_from_the_tail() {
        let mut brief = contrail(0, "");
        brief.rate = 10.0;
        brief.states = Arc::new(vec![state(0.5, 0.0), state(0.0, 0.0)]);
        let contrails = vec![brief];
        let mut field = H2ContrailField::default();
        field.advance(&contrails, |_| None, None, 0.5, 0);
        let count = field.running[0].points.len();
        assert!(count < 10, "{count} points held; about half a second's should be");
        assert!(field.running[0].points.iter().all(|point| !point.done));
    }

    /// A ribbon is a quad between each two points, none for a render type
    /// the game does not draw, and its faded ends are clear.
    #[test]
    fn a_ribbon_is_a_quad_between_each_two_points_its_ends_faded() {
        let view = ViewFrame {
            eye: [0.0, -10.0, 0.0],
            forward: [0.0, 1.0, 0.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
        };
        let mut drawn = contrail(0, "");
        drawn.rate = 10.0;
        drawn.states = Arc::new(vec![state(100.0, 0.0), state(0.0, 0.0)]);
        drawn.shape = Some(ContrailShape::ViewerFacing);
        drawn.fade_first = true;
        drawn.fade_last = true;
        let contrails = vec![drawn];
        let mut field = H2ContrailField::default();
        field.advance(&contrails, |_| None, None, 0.5, 0);
        let count = field.running[0].points.len();
        assert!(count > 2);
        let white = [[1.0; 3]; 4];
        let quads = field.quads(0, &contrails[0], &view, &white);
        assert_eq!(quads.len(), count - 1);
        // Each end's colour is the mean of a clear end and its neighbour.
        let first_alpha = quads[0].color[3];
        let middle_alpha = quads[count / 2].color[3];
        assert!(first_alpha < middle_alpha, "{first_alpha} {middle_alpha}");
        let unsupported = H2ContrailAt {
            shape: None,
            ..contrails[0].clone()
        };
        assert!(field.quads(0, &unsupported, &view, &white).is_empty());
        // WP15-a-S4-01: a contrail that takes change colour B is tinted by
        // it in red, green and blue, its alpha untouched; one that takes
        // none stays as its states colour it.
        let colors = [[1.0; 3], [0.5, 0.25, 0.0], [1.0; 3], [1.0; 3]];
        let tinted = H2ContrailAt {
            change_color: Some(1),
            ..contrails[0].clone()
        };
        let by_b = field.quads(0, &tinted, &view, &colors);
        let middle = count / 2;
        let [red, green, blue, alpha] = quads[middle].color;
        assert_eq!(by_b[middle].color, [red * 0.5, green * 0.25, blue * 0.0, alpha]);
        assert_eq!(field.quads(0, &contrails[0], &view, &colors), quads);
    }

    /// A contrail at `object`, scaled by `scale_by` if it has one.
    fn contrail(object: u8, scale_by: &str) -> H2ContrailAt {
        let states = Arc::new(vec![state(1.0, 0.2), state(0.0, 0.0)]);
        H2ContrailAt {
            object,
            only_under: None,
            node: 0,
            position: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            scale_by: scale_by.to_owned(),
            rate: 30.0,
            speed: [1.0, 1.0],
            cone: 0.0,
            shape: None,
            repeats: 1.0,
            repeats_v: 1.0,
            fade_first: false,
            fade_last: false,
            blend: blend_named(""),
            states,
            bitmap: None,
            change_color: None,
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
