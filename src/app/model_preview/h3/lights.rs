//! Halo 3's lights on objects: `objects\lights.cpp` works one out, and
//! `c_lights_view::submit_visibility_and_render` draws it through each
//! shader's `dynamic_light` entry.

use crate::app::model_preview::common::marker::markers_named;
use crate::app::model_preview::common::attached::attachments_of;
use std::sync::Arc;

use blam_tags::{TagFile, TagStruct};

use crate::app::model_preview::common::fields::{
    function_slot_of, has_flag, has_flag_labelled,
};
use crate::app::model_preview::common::view::posed_on;
use crate::app::model_preview::effects::{
    EffectTimes, for_each_attached_part, marker_name, part_frame, read_part_placement,
};
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::common::marker::MarkerFrame;

use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::common::named_function::NamedFunction;
use crate::app::model_preview::gen3::effects::flares::{
    FlareLight, FlareLightAt, Gen3EffectScale, Gen3Flare, Gen3FlareAt, light_flare, read_h3_flare,
};
use crate::app::model_preview::gen3::lights::SHADOWS_AND_GELS;
use crate::app::model_preview::{
    data::RenderModelPreviewMarker, load::TagReader, materials::decode_image,
};
use crate::app::model_preview::common::attached::attached;
use crate::app::model_preview::common::math::{SMALLEST, cross, dot, unit_unless_under_micro};
use crate::core::shader_translate::SamplerKind;

/// What `add_simple_light_to_draw_list` falls back on.
const FALLBACK_DISTANCE: f32 = 5.0;
const FALLBACK_CONE: f32 = 0.5;
/// The cone angle a sphere passes: a full turn, lit every way. Not
/// [`FALLBACK_CONE`], which only a cone of zero or less falls back on.
const SPHERE_CONE: f32 = std::f32::consts::TAU;
/// `light_update`'s range until something names one.
const DEFAULT_RANGE: f32 = 0.5;

#[derive(Debug, Clone)]
struct H3Channel(NamedFunction);

impl std::ops::Deref for H3Channel {
    type Target = NamedFunction;

    fn deref(&self) -> &NamedFunction {
        &self.0
    }
}

impl H3Channel {
    fn read(root: TagStruct<'_>, name: &str) -> Option<Self> {
        NamedFunction::read(root, name).map(Self)
    }

    /// `light_update`: seconds alive, unless an object function is named.
    fn sample(&self, values: Option<&FunctionValues>, time: f32) -> (f32, f32) {
        let named = |name: &str| {
            values
                .and_then(|values| values.get(name))
                .copied()
                .unwrap_or(0.0)
        };
        let input = if self.input.is_empty() {
            time
        } else {
            named(&self.input)
        };
        let range = if self.range.is_empty() {
            DEFAULT_RANGE
        } else {
            named(&self.range)
        };
        (input, range)
    }
}

/// A `light` at the marker an object attaches it to.
#[derive(Debug, Clone)]
pub(crate) struct H3Light {
    /// `use parent position but world orientation`: its axes do not turn.
    world_oriented: bool,
    /// When its effect's event runs, for a light an attached effect makes.
    event: Option<(Arc<EffectTimes>, usize)>,
    /// `destroy light after`, seconds from then.
    destroy_after: f32,
    pub(crate) object: u8,
    pub(in crate::app::model_preview) node: usize,
    pub(in crate::app::model_preview) position: [f32; 3],
    pub(in crate::app::model_preview) forward: [f32; 3],
    up: [f32; 3],
    /// The region and permutation its marker belongs to, if only one.
    pub(in crate::app::model_preview) only_under: Option<(String, String)>,
    pub(in crate::app::model_preview) scale_by: String,
    /// Set for a light an attached effect makes.
    by_effect: Option<Gen3EffectScale>,
    /// `light_update` multiplies in the object's change color.
    change_color: Option<usize>,
    frustum: bool,
    maximum_distance: f32,
    near_width: f32,
    height_scale: f32,
    /// Radians.
    field_of_view: f32,
    diffusion: f32,
    smoothness: f32,
    spherical: f32,
    color: H3Channel,
    intensity: H3Channel,
    pub(crate) gel: Option<Arc<Image>>,
    /// Its `Lens Flare`, which `light_submit_lens_flares` draws at it.
    pub(in crate::app::model_preview) flare: Option<Arc<Gen3Flare>>,
}

/// What a frame's pass reads of a light.
pub(crate) struct H3LitLight {
    /// `s_simple_light`, as `simple_lights` holds it.
    pub(crate) rows: [[f32; 4]; 5],
    /// `Shadow_Projection`, a plain column matrix.
    pub(crate) projection: [f32; 16],
}

/// `c_lights_view::initialize_simple_light`.
/// A cone angle as `simple_light` takes it: the fallback for none.
fn cone_or_fallback(cone: f32) -> f32 {
    if cone > 0.0 { cone } else { FALLBACK_CONE }
}

/// How a simple light falls off: its size, its reach, its cone angle and
/// the cone edge's smoothness, and how spherical it is.
#[derive(Clone, Copy)]
struct LightFalloff {
    size: f32,
    max_distance: f32,
    cone: f32,
    smoothness: f32,
    spherical: f32,
}

fn simple_light(
    position: [f32; 3],
    direction: [f32; 3],
    color: [f32; 3],
    falloff: LightFalloff,
) -> [[f32; 4]; 5] {
    let LightFalloff {
        size,
        max_distance,
        cone,
        smoothness,
        spherical,
    } = falloff;
    let max_distance = if max_distance > 0.0 {
        max_distance
    } else {
        FALLBACK_DISTANCE
    };
    let cone = cone_or_fallback(cone);
    let smoothness = if smoothness > 0.0 { smoothness } else { 1.0 };
    let squared = max_distance * max_distance;
    let cos_edge = (cone * 0.5).cos();
    let cone_scale = (1.0 - spherical).powf(1.0 / smoothness) / (1.0 - cos_edge);
    let (cone_scale, cone_offset) = if cone < SMALLEST {
        (0.0, 1.0)
    } else {
        (cone_scale, -cone_scale * cos_edge)
    };
    let color = color.map(|channel| channel / size.max(SMALLEST));
    [
        [position[0], position[1], position[2], size],
        [-direction[0], -direction[1], -direction[2], spherical],
        [color[0], color[1], color[2], smoothness],
        [
            size * (size + squared) / squared,
            cone_scale,
            -size / squared,
            cone_offset,
        ],
        [squared, 0.0, 0.0, 0.0],
    ]
}

impl H3Light {
    pub(crate) fn inputs(&self) -> impl Iterator<Item = &str> {
        [
            &self.color.input,
            &self.color.range,
            &self.intensity.input,
            &self.intensity.range,
        ]
        .into_iter()
        .chain([&self.scale_by])
        .map(String::as_str)
    }

    /// Whether it changes with time alone: a function on the clock, or an
    /// effect's light going on and off with its event, or out after
    /// `destroy light after`, as [`Self::light_state`] has it.
    pub(crate) fn animates(&self) -> bool {
        let timed = self.event.as_ref().is_some_and(|(times, _)| {
            times.moves() || self.destroy_after > 0.0
        });
        timed
            || [&self.color, &self.intensity]
                .iter()
                .any(|channel| channel.input.is_empty() && channel.function.as_constant().is_none())
    }

    #[cfg(test)]
    pub(crate) fn scale_name(&self) -> &str {
        &self.scale_by
    }

    /// `light_update`'s `state.color` and `state.current_scale` this frame,
    /// or none while the light is out.
    pub(crate) fn light_state(
        &self,
        values: Option<&FunctionValues>,
        change_colors: &[[f32; 3]; 4],
        time: f32,
        onset: f32,
    ) -> Option<([f32; 3], f32)> {
        // Its functions run on its age: an effect's light from its event's
        // start, so its curve starts over each time the event does; an
        // attachment's on the preview's clock, as it lives as long.
        let age = match &self.event {
            Some((times, event)) => {
                let elapsed = times.elapsed(*event, time - onset)?;
                if self.destroy_after > 0.0 && elapsed >= self.destroy_after {
                    return None;
                }
                elapsed
            }
            None => time,
        };
        let (input, range) = self.color.sample(values, age);
        let color = self.color.function.evaluate_color(input, range);
        let (input, range) = self.intensity.sample(values, age);
        let mut intensity = self.intensity.function.evaluate(input, range);
        let mut scale = 1.0;
        if !self.scale_by.is_empty() {
            let value = values
                .and_then(|values| values.get(&self.scale_by))
                .copied()
                .unwrap_or(0.0);
            scale = self.by_effect.map_or(value, |effect| effect.of(value));
            intensity *= scale;
        }
        let tint = self
            .change_color
            .and_then(|channel| change_colors.get(channel))
            .copied();
        let [red, green, blue] = tint.unwrap_or([1.0; 3]);
        let color = [color.red * red, color.green * green, color.blue * blue]
            .map(|channel| channel * intensity);
        if color.iter().all(|channel| *channel <= 0.0) {
            return None;
        }
        Some((color, scale))
    }

    /// The light this frame, or none while it is out.
    pub(crate) fn lit(
        &self,
        values: Option<&FunctionValues>,
        change_colors: &[[f32; 3]; 4],
        bones: Option<&[[f32; 4]]>,
        time: f32,
        onset: f32,
    ) -> Option<H3LitLight> {
        let (color, _) = self.light_state(values, change_colors, time, onset)?;
        let (position, mut forward) = posed_on(self.node, self.position, self.forward, bones);
        let (_, mut up) = posed_on(self.node, self.position, self.up, bones);
        if self.world_oriented {
            (forward, up) = (self.forward, self.up);
        }
        // Units again, as Halo 4's are: the skinning rows carry the node's
        // scale, which would push the apex back and skew the cone and gel.
        let (forward, up) = (unit_unless_under_micro(forward), unit_unless_under_micro(up));
        // The fallback resolved here too, so the origin and gel are those
        // of the cone that is lit.
        let (cone, near) = if self.frustum {
            (cone_or_fallback(self.field_of_view), self.near_width)
        } else {
            (0.0, 0.0)
        };
        // A sphere has no cone: it passes a full turn as `cone_angle_radians`.
        let cone_angle = if self.frustum { cone } else { SPHERE_CONE };
        let tangent = (cone.max(SMALLEST) * 0.5).tan();
        let behind = if self.frustum {
            near * 0.5 / tangent
        } else {
            0.0
        };
        let origin: [f32; 3] = std::array::from_fn(|axis| position[axis] - forward[axis] * behind);
        let rows = simple_light(
            origin,
            forward,
            color,
            LightFalloff {
                size: self.diffusion,
                max_distance: self.maximum_distance,
                cone: cone_angle,
                smoothness: self.smoothness,
                spherical: self.spherical,
            },
        );
        // `setup_shadow_camera_and_projection`'s axes, into a gel's 0 to 1.
        let across = unit_unless_under_micro(cross(forward, up));
        let along = cross(across, forward);
        let aspect = if self.height_scale > 0.0 {
            self.height_scale
        } else {
            1.0
        };
        let x: [f32; 3] =
            std::array::from_fn(|axis| across[axis] * 0.5 / tangent + forward[axis] * 0.5);
        let y: [f32; 3] = std::array::from_fn(|axis| {
            along[axis] * 0.5 / (tangent * aspect) + forward[axis] * 0.5
        });
        let to_origin = |row: [f32; 3]| -dot(row, origin);
        let mut projection = [0.0; 16];
        for axis in 0..3 {
            projection[axis * 4] = x[axis];
            projection[axis * 4 + 1] = y[axis];
            projection[axis * 4 + 3] = forward[axis];
        }
        projection[12] = to_origin(x);
        projection[13] = to_origin(y);
        projection[15] = to_origin(forward);
        Some(H3LitLight { rows, projection })
    }
}

fn read_h3_light(reader: &TagReader, path: &str) -> Option<H3LightTag> {
    let tag = reader.load(path, "light", *b"ligh").ok()?;
    let root = tag.root();
    if has_flag(root, "flags", "render first person only") {
        return None;
    }
    let gel = root
        .read_tag_ref_path("gel bitmap")
        .filter(|gel| !gel.is_empty());
    let gel = gel
        .filter(|_| has_flag_labelled(root, "flags", &SHADOWS_AND_GELS))
        .and_then(|gel| decode_image(reader, &gel, SamplerKind::Texture2D, 0))
        .map(Arc::new);
    Some(H3LightTag {
        frustum: root
            .field("type")
            .is_some_and(|field| field.enum_is("frustum")),
        destroy_after: root.read_real("destroy light after").unwrap_or(0.0),
        maximum_distance: root.read_real("maximum distance").unwrap_or(0.0),
        near_width: root.read_real("frustum near width").unwrap_or(0.0),
        height_scale: root.read_real("frustum height scale").unwrap_or(1.0),
        field_of_view: root
            .read_real("frustum field of view")
            .unwrap_or(0.0)
            .to_radians(),
        diffusion: root.read_real("distance diffusion").unwrap_or(0.0),
        smoothness: root.read_real("angular smoothness").unwrap_or(0.0),
        spherical: root.read_real("percent spherical").unwrap_or(0.0),
        color: H3Channel::read(root, "color")?,
        intensity: H3Channel::read(root, "intensity")?,
        gel,
        flare: root
            .read_tag_ref_path("Lens Flare")
            .filter(|path| !path.is_empty())
            .and_then(|path| read_h3_flare(reader, &path))
            .map(Arc::new),
    })
}

/// A `light`, before a marker places it.
#[derive(Clone)]
struct H3LightTag {
    destroy_after: f32,
    frustum: bool,
    maximum_distance: f32,
    near_width: f32,
    height_scale: f32,
    field_of_view: f32,
    diffusion: f32,
    smoothness: f32,
    spherical: f32,
    color: H3Channel,
    intensity: H3Channel,
    gel: Option<Arc<Image>>,
    flare: Option<Arc<Gen3Flare>>,
}

/// Where and by what a marker places an [`H3LightTag`].
struct H3LightPlacement {
    place: MarkerFrame,
    node: usize,
    only_under: Option<(String, String)>,
    scale_by: String,
    change_color: Option<usize>,
    by_effect: Option<Gen3EffectScale>,
    event: Option<(Arc<EffectTimes>, usize)>,
    world_oriented: bool,
}

/// Where a light attached to an object hangs
/// (`light_adjust_position_from_attachment`, Ares `objects/lights.cpp`
/// 2359-2381): the game asks for one marker of the name, the first in tag
/// order among the shown permutations, and an empty name is node 0. The
/// preview cannot pick "the first shown" once for every permutation, so it
/// places one light at each marker of the name, under that marker's region
/// and permutation; this differs only where two shown markers share a name.
/// A name no marker answers places none (the light is off), `root` included.
fn light_attachment_markers(
    markers: &[RenderModelPreviewMarker],
    name: &str,
) -> Vec<RenderModelPreviewMarker> {
    if name.is_empty() {
        return vec![RenderModelPreviewMarker {
            node_index: 0,
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 1.0,
            ..Default::default()
        }];
    }
    markers_named(markers, name).cloned().collect()
}

/// An object's attached `light`s, at the marker of each name (see
/// [`light_attachment_markers`]), and those its attached effects make,
/// `light_new_unattached` at each of a location's.
pub(in crate::app::model_preview) fn read_h3_lights(
    reader: &TagReader,
    object: &TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> Vec<H3Light> {
    let mut lights = Vec::new();
    // An object with no attachments block reads no attached effects either.
    if crate::app::model_preview::common::fields::object_block(object, "attachments").is_none() {
        return lights;
    }
    let light_group = u32::from_be_bytes(*b"ligh");
    let place_light = |tag: H3LightTag, placement: H3LightPlacement| {
        let H3LightPlacement {
            place,
            node,
            only_under,
            scale_by,
            change_color,
            by_effect,
            event,
            world_oriented,
        } = placement;
        H3Light {
            event,
            world_oriented,
            destroy_after: tag.destroy_after,
            object: owner,
            node,
            position: place.position,
            forward: place.axes[0],
            up: place.axes[2],
            only_under,
            scale_by,
            by_effect,
            change_color,
            frustum: tag.frustum,
            maximum_distance: tag.maximum_distance,
            near_width: tag.near_width,
            height_scale: tag.height_scale,
            field_of_view: tag.field_of_view,
            diffusion: tag.diffusion,
            smoothness: tag.smoothness,
            spherical: tag.spherical,
            color: tag.color,
            intensity: tag.intensity,
            gel: tag.gel,
            flare: tag.flare,
        }
    };
    for (path, attachment) in attachments_of(object, light_group) {
        let Some(tag) = read_h3_light(reader, &path) else {
            continue;
        };
        let name = marker_name(attachment, "marker");
        let scale_by = attachment
            .read_string_id("primary scale")
            .unwrap_or_default();
        let change_color = function_slot_of(attachment, "change color");
        for marker in light_attachment_markers(markers, &name) {
            let (place, node) = frame(&marker);
            lights.push(place_light(
                tag.clone(),
                H3LightPlacement {
                    place,
                    node,
                    only_under: marker.only_under,
                    scale_by: scale_by.clone(),
                    change_color,
                    by_effect: None,
                    event: None,
                    world_oriented: false,
                },
            ));
        }
    }
    for_each_attached_part(reader, object, |part| {
        if part.group != light_group {
            return;
        }
        let (offset, yaw, pitch) = read_part_placement(part.part);
        // Read once for every location, not once per marker.
        let Some(tag) = read_h3_light(reader, &part.path) else {
            return;
        };
        for marker in &part.effect.locations(markers, &part.marker, &frame) {
            let tag = tag.clone();
            let (place, node) = frame(marker);
            let (place, node, _) = part.placed(place, node);
            let place = part_frame(&place, offset, yaw, pitch);
            let by_effect = Some(Gen3EffectScale {
                scaled: part.scaled,
            });
            let only_under = marker.only_under.clone();
            let event = Some((Arc::clone(&part.times), part.event));
            let (scale_by, change_color) = (part.effect.scale_by.clone(), part.effect.change_color);
            lights.push(place_light(
                tag,
                H3LightPlacement {
                    place,
                    node,
                    only_under,
                    scale_by,
                    change_color,
                    by_effect,
                    event,
                    world_oriented: part.world_oriented,
                },
            ));
        }
    });
    lights
}

attached!(H3Light);

impl FlareLight for H3Light {
    fn state(
        &self,
        values: Option<&FunctionValues>,
        change_colors: &[[f32; 3]; 4],
        time: f32,
        onset: f32,
    ) -> Option<([f32; 3], f32)> {
        self.light_state(values, change_colors, time, onset)
    }

    fn moves(&self) -> bool {
        self.animates()
    }
}

/// `light_submit_lens_flares`: each light with a `Lens Flare` draws it where
/// the light is, by the light's color and scale. Take `lights` once they are
/// final, renamed for what they hang on.
pub(in crate::app::model_preview) fn light_flares(lights: &[H3Light]) -> Vec<Gen3FlareAt> {
    let flare_of = |light: &H3Light| {
        let at = FlareLightAt {
            object: light.object,
            node: light.node,
            position: light.position,
            forward: light.forward,
            only_under: light.only_under.clone(),
            scale_by: light.scale_by.clone(),
            world_oriented: light.world_oriented,
        };
        let flare = Arc::clone(light.flare.as_ref()?);
        Some(light_flare(at, flare, Arc::new(light.clone())))
    };
    lights.iter().filter_map(flare_of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WP16-a-S3-01: an attached light goes to each marker of its name with
    /// that marker's permutation (not the first only, never shown always),
    /// an empty name to node 0, and a name no marker answers nowhere.
    #[test]
    fn an_attached_light_keeps_each_markers_permutation() {
        let marker = |permutation: &str, node: i16| RenderModelPreviewMarker {
            name: "light".to_owned(),
            node_index: node,
            scale: 1.0,
            only_under: Some(("lights".to_owned(), permutation.to_owned())),
            ..Default::default()
        };
        let markers = [marker("on", 2), marker("broken", 5)];
        let found = light_attachment_markers(&markers, "light");
        assert_eq!(found.len(), 2);
        assert_eq!(
            found[0].only_under,
            Some(("lights".to_owned(), "on".to_owned()))
        );
        assert_eq!(found[1].node_index, 5);
        let root = light_attachment_markers(&markers, "");
        assert_eq!(root.len(), 1);
        assert_eq!((root[0].node_index, root[0].only_under.clone()), (0, None));
        assert!(light_attachment_markers(&markers, "root").is_empty());
    }

    fn falloff(
        size: f32,
        max_distance: f32,
        cone: f32,
        smoothness: f32,
        spherical: f32,
    ) -> LightFalloff {
        LightFalloff {
            size,
            max_distance,
            cone,
            smoothness,
            spherical,
        }
    }

    #[test]
    fn a_light_reaches_zero_at_its_maximum_distance() {
        let rows = simple_light([0.0; 3], [1.0, 0.0, 0.0], [1.0; 3], falloff(2.0, 10.0, 1.0, 1.0, 0.0));
        let [[_, _, _, size], _, _, [scale, _, offset, _], _] = rows;
        assert_eq!(size, 2.0, "the size is stored in the first row");
        let at = |distance: f32| (1.0 / (size + distance * distance)) * scale + offset;
        assert!(at(10.0).abs() < 1e-5);
        // Full at the light, and between there and the edge, short of full.
        assert!((at(0.0) - 1.0).abs() < 1e-5, "{}", at(0.0));
        let middle = at(5.0);
        assert!(middle > 0.0 && middle < 1.0, "{middle}");
    }

    /// A frustum with no field of view lights the fallback cone, so its
    /// origin and gel are worked out from that cone, not a sliver.
    #[test]
    fn a_cone_of_nothing_resolves_to_the_fallback_once() {
        assert_eq!(cone_or_fallback(0.0), FALLBACK_CONE);
        assert_eq!(cone_or_fallback(-1.0), FALLBACK_CONE);
        assert_eq!(cone_or_fallback(0.25), 0.25);
        assert_eq!(cone_or_fallback(cone_or_fallback(0.0)), FALLBACK_CONE);
    }

    #[test]
    fn a_cone_closes_at_half_its_angle() {
        let rows = simple_light([0.0; 3], [1.0, 0.0, 0.0], [1.0; 3], falloff(1.0, 5.0, 1.0, 2.0, 0.0));
        let [_, _, _, [_, scale, _, offset], _] = rows;
        let at = |angle: f32| angle.cos() * scale + offset;
        assert!(at(0.5).abs() < 1e-5, "the edge is dark");
        assert!((at(0.0) - 1.0).abs() < 1e-4, "the axis is full");
    }

    #[test]
    fn a_light_with_no_distance_takes_the_game_s_fallback() {
        let rows = simple_light([0.0; 3], [1.0, 0.0, 0.0], [1.0; 3], falloff(1.0, 0.0, 1.0, 1.0, 0.0));
        assert_eq!(rows[4][0], FALLBACK_DISTANCE * FALLBACK_DISTANCE);
    }

    #[test]
    fn the_stored_direction_points_back_at_the_light() {
        let rows = simple_light([0.0; 3], [0.0, 0.0, 1.0], [1.0; 3], falloff(1.0, 5.0, 1.0, 1.0, 0.25));
        assert_eq!(rows[1], [0.0, 0.0, -1.0, 0.25]);
    }
}
