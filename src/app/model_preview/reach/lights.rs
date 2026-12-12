//! Reach's lights on objects: the `light`s and `cheap_light`s an object
//! attaches. A light's `light method` decides how it draws: screen space, a
//! pass of its own over the lit frame (`c_lights_view::render`), or inline, the
//! `simple_lights` the static pass reads. Cheap lights draw in screen space.

use std::sync::Arc;

use blam_tags::{TagFile, TagFunction};

use crate::app::model_preview::common::fields::{has_flag, has_flag_labelled};
use crate::app::model_preview::common::named_function::{NamedFunction, tag_function_at};
use crate::app::model_preview::common::view::posed_on;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::functions::object_value;
use crate::app::model_preview::gen3::lights::SHADOWS_AND_GELS;
use crate::app::model_preview::{data::RenderModelPreviewMarker, load::TagReader};
use crate::app::model_preview::common::attached::attached;
use crate::app::model_preview::common::attached::{
    AttachedLightReaders, ObjectAttachment, Placement, read_attached_lights,
};
use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::common::math::{cross, unit_unless_under_micro};

/// `light_update_state`'s range when no function names one.
const DEFAULT_RANGE: f32 = 0.5;
const SMALLEST: f32 = 1e-4;

/// `default.performance_throttles`' `max gpu dynamic lights`, the inline
/// lights `build_simple_light_draw_list` takes; `simple_lights` holds 8.
const MOST_INLINE_LIGHTS: usize = 6;
pub(crate) const SIMPLE_LIGHT_ROWS: usize = 8;

/// `cheap_light_albedo_blend` in `rasterizer_globals`, `material_coeff.x`.
pub(crate) const CHEAP_ALBEDO_BLEND: f32 = 1.0;

/// How a `light` draws: its `light method`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReachLightMethod {
    Screenspace,
    Inline,
    /// Shadow-mapped, re-rendering what it lights. No attached object light
    /// in the kit uses it, and it is not drawn.
    Rerender,
}

/// A `light` as the game has it after `light_definition_version_update` and
/// `light_postprocess` (tool 0x141787D10): the kit's tags are not
/// postprocessed, and still hold degrees.
#[derive(Debug, Clone)]
struct ReachLightTag {
    method: ReachLightMethod,
    first_person_only: bool,
    specular: bool,
    frustum: bool,
    end: f32,
    start: f32,
    near_width: f32,
    height_scale: f32,
    /// Radians.
    field_of_view: f32,
    hotspot: f32,
    falloff_speed: f32,
    near_fading: f32,
    color: NamedFunction,
    intensity: NamedFunction,
    /// Version 2 and before: the intensity rescaled by `1 / distance diffusion`.
    intensity_scale: f32,
    /// `destroy light after` (offset 148): an effect's light lives this long,
    /// its functions reading its age over it (`light_new_unattached` sets
    /// datum flag 0x10 for it above 0); 0 lives on, reading seconds.
    destroy_after: f32,
}

fn read_light_tag(reader: &TagReader, path: &str) -> Option<ReachLightTag> {
    let tag = reader.load(path, "light", *b"ligh").ok()?;
    let root = tag.root();
    let real = |name: &str| root.read_real(name).unwrap_or(0.0);
    let version = root.read_int_any("version").unwrap_or(4);
    let flagged = |wanted: &str| has_flag(root, "flags", wanted);
    let mut method = match root.read_enum_option("light method").as_deref() {
        Some("Inline") => ReachLightMethod::Inline,
        Some("Re-render") => ReachLightMethod::Rerender,
        _ => ReachLightMethod::Screenspace,
    };
    let end = real("attenuation end distance");
    let mut start = real("attenuation start distance");
    let mut field_of_view = real("frustum field of view");
    let mut hotspot = real("angular hotspot");
    let mut falloff_speed = real("angular falloff speed");
    // `light_definition_version_update`: version 0's first flag picks the
    // method, which it then clears; nothing below reads that flag.
    if version == 0 {
        method = if has_flag_labelled(root, "flags", &SHADOWS_AND_GELS) {
            ReachLightMethod::Rerender
        } else {
            ReachLightMethod::Inline
        };
    }
    if version <= 2 {
        start = end / 3.0;
        hotspot = field_of_view.min(30.0);
    }
    if version <= 3 && falloff_speed <= 0.0 {
        falloff_speed = 5.0;
    }
    // `light_postprocess`: degrees to radians, the cone clamped.
    field_of_view = field_of_view.clamp(0.0, 160.0).to_radians();
    hotspot = hotspot.to_radians();
    let height_scale = match real("frustum height scale") {
        0.0 => 1.0,
        scale => scale,
    };
    let color = NamedFunction::read(root, "color")?;
    let intensity = NamedFunction::read(root, "intensity")?;
    // The old intensity scaled by `distance diffusion`, 10 when unset.
    let diffusion = real("distance diffusion");
    let intensity_scale = match (version <= 2, diffusion <= SMALLEST) {
        (false, _) => 1.0,
        (true, true) => 0.1,
        (true, false) => 1.0 / diffusion,
    };
    Some(ReachLightTag {
        method,
        first_person_only: flagged("render first person only"),
        specular: flagged("screenspace specular lighting"),
        frustum: root
            .field("type")
            .is_some_and(|kind| kind.enum_is("frustum")),
        end,
        start,
        near_width: real("frustum near width"),
        height_scale,
        field_of_view,
        hotspot,
        falloff_speed,
        near_fading: real("near fading distance"),
        color,
        intensity,
        intensity_scale,
        destroy_after: real("destroy light after"),
    })
}

/// A `light` at a marker of the object it is attached to.
#[derive(Debug, Clone)]
pub(crate) struct ReachLight {
    pub(crate) object: u8,
    node: usize,
    position: [f32; 3],
    forward: [f32; 3],
    up: [f32; 3],
    only_under: Option<(String, String)>,
    /// The attachment's `primary scale`, which scales the intensity and,
    /// while off, leaves the light dark. `force always on` only keeps the
    /// datum alive meanwhile (see `lit`), so it is not kept.
    scale_by: String,
    change_color: Option<usize>,
    tag: Arc<ReachLightTag>,
}

/// A `cheap_light` at a marker.
#[derive(Debug, Clone)]
pub(crate) struct CheapLight {
    pub(crate) object: u8,
    node: usize,
    position: [f32; 3],
    only_under: Option<(String, String)>,
    scale_by: String,
    secondary_by: String,
    change_color: Option<usize>,
    color: Arc<TagFunction>,
    intensity: Arc<TagFunction>,
    radius: Arc<TagFunction>,
    falloff: f32,
    /// `closeup fading distance`, which an effect's cheap light fades by
    /// (RH-FX; reach_tag_test 0x140372B60, offset 112).
    pub(crate) near_fading: f32,
}

/// A light as one frame draws it, in screen space or inline.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReachLitLight {
    pub(crate) method: ReachLightMethod,
    pub(crate) specular: bool,
    pub(crate) frustum: bool,
    /// The volume's origin: the light, or a frustum's apex behind it.
    pub(crate) origin: [f32; 3],
    /// The light itself, which inline lights take.
    pub(crate) position: [f32; 3],
    pub(crate) forward: [f32; 3],
    /// The datum's colour, intensity in.
    pub(crate) color: [f32; 3],
    /// `light_colour_falloff_power.w`: the cone's falloff power.
    pub(crate) falloff_power: f32,
    /// `light_attenuation`: where it ends, from its origin; `1 / (end -
    /// start)`; the cone's cosine cutoff; and the cone's falloff ratio.
    pub(crate) attenuation: [f32; 4],
    /// `light_rotation`'s three rows.
    pub(crate) rotation: [[f32; 3]; 3],
    /// For an inline light: `end`, `start`.
    pub(crate) range: [f32; 2],
    /// Exposure the screen-space pass folds into the colour, at the frame's
    /// stops: tag lights take `g_exposure.r`, cheap lights the exposure whole.
    pub(crate) cheap: bool,
    /// `near fading distance`.
    pub(crate) near_fading: f32,
}

/// `light_attenuation`'s cone terms: the cosine cutoff, and the falloff ratio.
/// A sphere's cutoff of -2 leaves every direction full.
fn cone(frustum: bool, field_of_view: f32, hotspot: f32) -> [f32; 2] {
    if !frustum {
        return [-2.0, 1.0];
    }
    let cutoff = (field_of_view * 0.5).cos();
    let spread = (hotspot * 0.5).cos() - cutoff;
    [
        cutoff,
        if spread >= SMALLEST {
            1.0 / spread
        } else {
            1.0
        },
    ]
}

impl ReachLight {
    pub(crate) fn inputs(&self) -> impl Iterator<Item = &str> {
        let tag = &self.tag;
        [
            &tag.color.input,
            &tag.color.range,
            &tag.intensity.input,
            &tag.intensity.range,
            &self.scale_by,
        ]
        .into_iter()
        .map(String::as_str)
    }

    /// What turns it on, whose onset its age counts from.
    pub(crate) fn scale_name(&self) -> &str {
        &self.scale_by
    }

    /// Whether it changes with no one touching the object: an intensity that
    /// runs on the light's age. An unnamed colour input on an attached light
    /// reads 1.0 (`object_get_function_value`'s fallback), so it never does.
    pub(crate) fn animates(&self) -> bool {
        self.tag.intensity.input.is_empty() && self.tag.intensity.function.as_constant().is_none()
    }

    /// `light_update_state` for an attached light this frame, or none while
    /// it does not exist or gives no light. `age` is seconds since it came on.
    pub(crate) fn lit(
        &self,
        values: Option<&FunctionValues>,
        change_colors: &[[f32; 3]; 4],
        bones: Option<&[[f32; 4]]>,
        age: f32,
    ) -> Option<ReachLitLight> {
        let tag = &*self.tag;
        if tag.method == ReachLightMethod::Rerender {
            return None;
        }
        // While its scale is off a light gives none, `force always on` or
        // not. `attachments_update` (X360 0x82B64898) creates the light while
        // the flag is set or the scale answers, and deletes an unforced one
        // when the scale stops answering. A forced one lives on, but
        // `light_update_state` (0x82B75170) multiplies its intensity by the
        // scale (datum dword 21, `light_new_attached` 0x82B73078) every
        // update, and `light_update_active_status` (0x82B756B0) leaves an
        // attached light (datum flag 0) whose colour is 0 inactive.
        let scale = object_value(values, &self.scale_by);
        if !self.scale_by.is_empty() && scale <= 0.0 {
            return None;
        }
        let range = |name: &str| {
            if name.is_empty() {
                DEFAULT_RANGE
            } else {
                object_value(values, name)
            }
        };
        // `light_update_state` (X360 0x82B75170) reads an attached light's
        // colour input through `object_get_function_value`, which gives 1.0
        // for an unnamed one; only the intensity runs on the light's age.
        let color = tag
            .color
            .function
            .evaluate_color(object_value(values, &tag.color.input), range(&tag.color.range));
        let input = |name: &str| {
            if name.is_empty() {
                age
            } else {
                object_value(values, name)
            }
        };
        let mut intensity = tag
            .intensity
            .function
            .evaluate(input(&tag.intensity.input), range(&tag.intensity.range))
            * tag.intensity_scale;
        let mut tint = [1.0; 3];
        if let Some(channel) = self.change_color {
            tint = change_colors.get(channel).copied().unwrap_or([1.0; 3]);
        }
        // `light_update_state` scales the intensity of every light on a live
        // object by its attachment's scale, whether or not it takes a change
        // colour; the tint is a separate step before it.
        if !self.scale_by.is_empty() {
            intensity *= scale;
        }
        let color = [
            color.red * tint[0],
            color.green * tint[1],
            color.blue * tint[2],
        ]
        .map(|channel| channel * intensity);
        self.shine(color, bones)
    }

    /// An effect part's light (REACH-FX-AUDIT): `event_generate_part`'s
    /// `ligh` case (the 360's 0x82EB4FB8) makes it with
    /// `light_new_unattached` (0x82B73578) at the part's place, its forward
    /// and up the part's.
    pub(in crate::app::model_preview) fn effect_light(reader: &TagReader, path: &str, place: &MarkerFrame) -> Option<Self> {
        let tag = read_light_tag(reader, path)?;
        Some(Self {
            object: 0,
            node: 0,
            position: place.position,
            forward: place.axes[0],
            up: place.axes[2],
            only_under: None,
            scale_by: String::new(),
            change_color: None,
            tag: Arc::new(tag),
        })
    }

    /// `destroy light after`, 0 for none.
    pub(crate) fn destroy_after(&self) -> f32 {
        self.tag.destroy_after
    }

    /// Whether only a first-person view draws it.
    pub(crate) fn first_person_only(&self) -> bool {
        self.tag.first_person_only
    }

    /// `light_update_state` (the 360's 0x82B75170) for an effect's light
    /// `age` seconds after it was made: an input it does not name reads its
    /// age over `destroy light after` where that is above 0 (datum flag
    /// 0x10), else its age in seconds, colour and intensity alike; one it
    /// names reads its object's function (`values`); a range it does not
    /// name reads 0.5. No change colour: no scale multiplies it (that step
    /// is the change colour's). `light_expired` (0x82B75AB0): none once its
    /// age passes `destroy light after`.
    pub(crate) fn lit_effect(&self, values: Option<&FunctionValues>, age: f32) -> Option<ReachLitLight> {
        let tag = &*self.tag;
        if tag.method == ReachLightMethod::Rerender {
            return None;
        }
        if tag.destroy_after > 0.0 && age > tag.destroy_after {
            return None;
        }
        let clock = if tag.destroy_after > 0.0 { age / tag.destroy_after.max(SMALLEST) } else { age };
        let read = |name: &str, unnamed: f32| if name.is_empty() { unnamed } else { object_value(values, name) };
        let color = tag.color.function.evaluate_color(read(&tag.color.input, clock), read(&tag.color.range, DEFAULT_RANGE));
        let intensity = tag.intensity.function.evaluate(read(&tag.intensity.input, clock), read(&tag.intensity.range, DEFAULT_RANGE)) * tag.intensity_scale;
        self.shine([color.red, color.green, color.blue].map(|channel| channel * intensity), None)
    }

    /// The light of `color` (intensity in) at its place, as a frame draws
    /// it; none where `light_theoretically_produces_light` says it gives none.
    fn shine(&self, color: [f32; 3], bones: Option<&[[f32; 4]]>) -> Option<ReachLitLight> {
        let tag = &*self.tag;
        // `light_theoretically_produces_light`.
        if color.iter().all(|channel| *channel <= 0.01) || tag.end <= SMALLEST {
            return None;
        }
        // The node's rows carry its scale; the light's packed forward and up
        // are unit vectors the game renormalises on decode.
        let (position, forward) = posed_on(self.node, self.position, self.forward, bones);
        let forward = unit_unless_under_micro(forward);
        let (_, up) = posed_on(self.node, self.position, self.up, bones);
        let (left, up) = light_axes(forward, unit_unless_under_micro(up));
        let [cutoff, ratio] = cone(tag.frustum, tag.field_of_view, tag.hotspot);
        // A frustum's apex sits behind it, and its rotation rows divide by
        // the angle's tangent. The game takes the tangent of the raw angle
        // (MCC 0x14082DE80); holding the angle off 0 and a half turn here is
        // a guard of ours, which differs only where the game's would run to
        // infinity.
        let wide = tag
            .field_of_view
            .clamp(0.005_555_6, std::f32::consts::PI - 0.005_555_6);
        let behind = if tag.frustum {
            (tag.near_width.max(SMALLEST) / (wide * 0.5).tan()) * 0.5
        } else {
            0.0
        };
        let origin = std::array::from_fn(|axis| position[axis] - forward[axis] * behind);
        let rotation = if tag.frustum {
            let cot = 1.0 / (wide * 0.5).tan();
            let row = |side: [f32; 3], by: f32| {
                std::array::from_fn(|axis| 0.5 * (forward[axis] - side[axis] * by))
            };
            [row(up, cot / tag.height_scale), row(left, cot), forward]
        } else {
            [up, left, forward]
        };
        Some(ReachLitLight {
            method: tag.method,
            specular: tag.specular,
            frustum: tag.frustum,
            origin,
            position,
            forward,
            color,
            falloff_power: tag.falloff_speed,
            attenuation: [
                tag.end + behind,
                1.0 / (tag.end - tag.start).max(SMALLEST),
                cutoff,
                ratio,
            ],
            rotation,
            range: [tag.end, tag.start],
            cheap: false,
            near_fading: tag.near_fading,
        })
    }
}

impl CheapLight {
    /// The light at `position` in the world, on no node (an effect part's,
    /// at its location's marker).
    pub(crate) fn placed_at(&self, position: [f32; 3]) -> Self {
        Self { node: 0, position, ..self.clone() }
    }

    pub(crate) fn inputs(&self) -> impl Iterator<Item = &str> {
        [&self.scale_by, &self.secondary_by]
            .into_iter()
            .map(String::as_str)
    }

    pub(crate) fn animates(&self) -> bool {
        [&self.color, &self.intensity, &self.radius]
            .iter()
            .any(|function| function.as_constant().is_none())
    }

    /// `render_object_attachments`' cheap light this frame. Its functions run
    /// on render time, not the object's; the attachment's scale only decides
    /// whether it draws.
    pub(crate) fn lit(
        &self,
        values: Option<&FunctionValues>,
        change_colors: &[[f32; 3]; 4],
        bones: Option<&[[f32; 4]]>,
        time: f32,
    ) -> Option<ReachLitLight> {
        let scale = object_value(values, &self.scale_by) * object_value(values, &self.secondary_by);
        if scale <= 0.0 {
            return None;
        }
        let color = self.color.evaluate_color(time, 1.0);
        let intensity = self.intensity.evaluate(time, 1.0);
        let radius = self.radius.evaluate(time, 1.0);
        let tint = self
            .change_color
            .and_then(|channel| change_colors.get(channel))
            .copied()
            .unwrap_or([1.0; 3]);
        let color = [
            color.red * tint[0],
            color.green * tint[1],
            color.blue * tint[2],
        ]
        .map(|channel| channel * intensity);
        // `add_cheap_screenspace_light_to_draw_list`.
        if color.iter().all(|channel| *channel <= 0.0) || radius <= SMALLEST {
            return None;
        }
        let (position, _) = posed_on(self.node, self.position, [1.0, 0.0, 0.0], bones);
        let wide = radius * self.falloff;
        let ratio = if wide >= SMALLEST { 1.0 / wide } else { 0.0 };
        Some(ReachLitLight {
            method: ReachLightMethod::Screenspace,
            specular: false,
            frustum: false,
            origin: position,
            position,
            forward: [1.0, 0.0, 0.0],
            color,
            falloff_power: 5.0,
            attenuation: [radius, ratio, -2.0, 1.0],
            rotation: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
            range: [radius, 0.0],
            cheap: true,
            near_fading: 0.0,
        })
    }
}

impl ReachLitLight {
    /// `add_simple_light_callback`'s five rows of `simple_lights`: no apex
    /// offset, and the colour unexposed, as the static pass exposes itself.
    pub(crate) fn simple_light_rows(&self) -> [[f32; 4]; 5] {
        let [end, start] = self.range;
        let end = if end <= 0.0 { 5.0 } else { end };
        let [_, _, cutoff, ratio] = self.attenuation;
        let [x, y, z] = self.position;
        let [i, j, k] = self.forward;
        let [r, g, b] = self.color;
        [
            [x, y, z, 0.0],
            [-i, -j, -k, 0.0],
            [r, g, b, 0.0],
            [cutoff, ratio, self.falloff_power, 0.0],
            [end * end, end, 1.0 / (end - start).max(SMALLEST), 0.0],
        ]
    }
}

/// An object's attached `light`s and `cheap_light`s, at every marker of each
/// name (`light_new_attached`), first-person-only lights left out of a third
/// person view.
pub(crate) fn read_reach_lights(
    reader: &TagReader,
    object: &TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> (Vec<ReachLight>, Vec<CheapLight>) {
    read_attached_lights(
        object,
        markers,
        &frame,
        AttachedLightReaders {
            read_light: |path: &str| read_light_tag(reader, path),
            first_person_only: |tag: &ReachLightTag| tag.first_person_only,
            read_cheap: |path: &str| read_cheap_light(reader, path),
            place_light: |attachment: &ObjectAttachment, placement: Placement, tag: &Arc<ReachLightTag>| {
                let Placement { place, node, only_under } = placement;
                ReachLight {
                    object: owner,
                    node,
                    position: place.position,
                    forward: place.axes[0],
                    up: place.axes[2],
                    only_under,
                    scale_by: attachment.scale_by.clone(),
                    change_color: attachment.change_color,
                    tag: Arc::clone(tag),
                }
            },
            place_cheap: |attachment: &ObjectAttachment, placement: Placement, read: &CheapLight| {
                let Placement { place, node, only_under } = placement;
                CheapLight {
                    object: owner,
                    node,
                    position: place.position,
                    only_under,
                    scale_by: attachment.scale_by.clone(),
                    secondary_by: attachment.secondary_by.clone(),
                    change_color: attachment.change_color,
                    ..read.clone()
                }
            },
        },
    )
}

pub(crate) fn read_cheap_light(reader: &TagReader, path: &str) -> Option<CheapLight> {
    let tag = reader.load(path, "cheap_light", *b"gldf").ok()?;
    let root = tag.root();
    let function = |name: &str| {
        root.descend(name)
            .and_then(|holder| tag_function_at(&holder, "Mapping"))
            .map(Arc::new)
    };
    Some(CheapLight {
        object: 0,
        node: 0,
        position: [0.0; 3],
        only_under: None,
        scale_by: String::new(),
        secondary_by: String::new(),
        change_color: None,
        color: function("color")?,
        intensity: function("intensity")?,
        radius: function("radius")?,
        // `cheap_light_postprocess` clamps it.
        falloff: root.read_real("falloff").unwrap_or(0.0).clamp(0.0, 1.0),
        near_fading: root.read_real("closeup fading distance").unwrap_or(0.0).max(0.0),
    })
}

/// `build_simple_light_draw_list`: the inline lights the static pass reads,
/// as many as the throttles allow.
pub(crate) fn inline_rows(lit: &[ReachLitLight]) -> Vec<[[f32; 4]; 5]> {
    lit.iter()
        .filter(|light| light.method == ReachLightMethod::Inline)
        .take(MOST_INLINE_LIGHTS.min(SIMPLE_LIGHT_ROWS))
        .map(ReachLitLight::simple_light_rows)
        .collect()
}

attached!(ReachLight, CheapLight);

/// The light's left and up square to its forward, as
/// `render_screenspace_light` (Reach X360 0x826A1270) builds its matrix
/// through `real_vector3d_build_axes_from_vectors` (0x82D57860): left is
/// `up × forward`, and up is made square again as `forward × left`.
/// `render_screenspace_light_internal` (0x826A06E8) fills `light_rotation`
/// from them. An up along the forward falls back on world up, or on world
/// forward for a light facing straight up or down.
fn light_axes(forward: [f32; 3], up: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let tiny = |a: [f32; 3]| a.iter().map(|axis| axis * axis).sum::<f32>() < 1e-12;
    let mut left = cross(up, forward);
    if tiny(left) {
        let world = if forward[0] == 0.0 && forward[1] == 0.0 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        left = cross(world, forward);
    }
    let left = unit_unless_under_micro(left);
    let up = unit_unless_under_micro(cross(forward, left));
    (left, up)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sphere_has_no_cone_and_a_frustum_closes_at_half_its_angle() {
        assert_eq!(cone(false, 1.0, 0.5), [-2.0, 1.0]);
        let [cutoff, ratio] = cone(true, 1.0, 0.5);
        assert!((cutoff - 0.5f32.cos()).abs() < 1e-6);
        assert!((ratio - 1.0 / (0.25f32.cos() - 0.5f32.cos())).abs() < 1e-3);
        assert_eq!(cone(true, 1.0, 1.0)[1], 1.0, "no spread falls back to 1");
    }

    fn lit(method: ReachLightMethod) -> ReachLitLight {
        ReachLitLight {
            method,
            specular: false,
            frustum: true,
            origin: [0.0, 0.0, -1.0],
            position: [0.0, 0.0, 0.0],
            forward: [0.0, 0.0, 1.0],
            color: [1.0, 0.5, 0.25],
            falloff_power: 5.0,
            attenuation: [5.0, 0.25, 0.9, 2.0],
            rotation: [[0.0; 3]; 3],
            range: [4.0, 0.0],
            cheap: false,
            near_fading: 0.0,
        }
    }

    /// A constant white colour and a constant intensity of 1.
    fn white_light_tag() -> ReachLightTag {
        let mut white = [0u8; 32];
        white[0] = 1; // Constant, unranged, scalar graph: colour stop 0.
        white[4..8].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        let mut one = [0u8; 32];
        one[0] = 1;
        one[4..8].copy_from_slice(&1.0f32.to_le_bytes());
        one[8..12].copy_from_slice(&1.0f32.to_le_bytes());
        let named = |bytes: &[u8; 32]| NamedFunction {
            input: String::new(),
            range: String::new(),
            function: Arc::new(TagFunction::parse(bytes).unwrap()),
        };
        ReachLightTag {
            method: ReachLightMethod::Inline,
            first_person_only: false,
            specular: false,
            frustum: false,
            end: 5.0,
            start: 1.0,
            near_width: 0.0,
            height_scale: 1.0,
            field_of_view: 0.0,
            hotspot: 0.0,
            falloff_speed: 5.0,
            near_fading: 0.0,
            color: named(&white),
            intensity: named(&one),
            intensity_scale: 1.0,
            destroy_after: 0.0,
        }
    }

    #[test]
    fn a_scaled_light_without_a_change_colour_still_takes_its_scale() {
        let light = ReachLight {
            object: 0,
            node: 0,
            position: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            only_under: None,
            scale_by: "power".to_owned(),
            change_color: None,
            tag: Arc::new(white_light_tag()),
        };
        let mut values = FunctionValues::default();
        values.insert("power".to_owned(), 0.5);
        let lit = light
            .lit(Some(&values), &[[1.0; 3]; 4], None, 0.0)
            .expect("lit while its scale is on");
        assert_eq!(lit.color, [0.5; 3], "half its scale, half its light");
        let tinted = ReachLight {
            change_color: Some(0),
            ..light
        };
        let lit = tinted
            .lit(Some(&values), &[[1.0, 0.5, 0.0]; 4], None, 0.0)
            .expect("lit while its scale is on");
        assert_eq!(lit.color, [0.5, 0.25, 0.0], "tinted, then scaled");
    }

    /// A light whose scale reads 0 gives none, `force always on` or not: the
    /// game keeps a forced one alive but scales its colour to 0 and leaves it
    /// inactive (`light_update_state`, `light_update_active_status`). The
    /// controls: the scale at 1, and a light that names no scale.
    #[test]
    fn a_light_gives_none_while_its_scale_reads_0() {
        let scaled = ReachLight {
            object: 0,
            node: 0,
            position: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            only_under: None,
            scale_by: "power".to_owned(),
            change_color: None,
            tag: Arc::new(white_light_tag()),
        };
        let at = |value: f32| -> FunctionValues { [("power".to_owned(), value)].into_iter().collect() };
        assert!(scaled.lit(Some(&at(0.0)), &[[1.0; 3]; 4], None, 0.0).is_none(), "dark at 0");
        assert!(scaled.lit(None, &[[1.0; 3]; 4], None, 0.0).is_none(), "an unanswered scale reads 0");
        let on = scaled
            .lit(Some(&at(1.0)), &[[1.0; 3]; 4], None, 0.0)
            .expect("the control: lit at 1");
        assert_eq!(on.color, [1.0; 3]);
        let unscaled = ReachLight {
            scale_by: String::new(),
            ..scaled
        };
        assert!(
            unscaled.lit(Some(&at(0.0)), &[[1.0; 3]; 4], None, 0.0).is_some(),
            "the control: no scale, always lit"
        );
    }

    /// With the Reach kit: the Forge teleporter's attached lights flagged
    /// `force always on` (its `teleporter_active` is a Forge import the
    /// preview never sets). Each gives none while that reads 0; how many
    /// light at 1 is printed.
    #[test]
    fn kit_reach_forced_lights_are_dark_while_their_scale_reads_0() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::HaloReach) else {
            return;
        };
        let teleporter = crate::app::export::load_referenced_tag_from_source(
            &source,
            "objects\\levels\\forge\\ff_teleporter_sender\\ff_teleporter_sender",
            "crate",
            *b"bloc",
        )
        .expect("the teleporter");
        let reader = TagReader::new(&source);
        let forced: Vec<ObjectAttachment> =
            crate::app::model_preview::common::attached::object_attachments(&teleporter, &[u32::from_be_bytes(*b"ligh")])
                .into_iter()
                .filter(|attachment| attachment.force_on)
                .collect();
        let lights: Vec<ReachLight> = forced
            .iter()
            .filter_map(|attachment| {
                Some(ReachLight {
                    object: 0,
                    node: 0,
                    position: [0.0; 3],
                    forward: [1.0, 0.0, 0.0],
                    up: [0.0, 0.0, 1.0],
                    only_under: None,
                    scale_by: attachment.scale_by.clone(),
                    change_color: attachment.change_color,
                    tag: Arc::new(read_light_tag(&reader, &attachment.path)?),
                })
            })
            .collect();
        let at = |value: f32| -> FunctionValues { [("teleporter_active".to_owned(), value)].into_iter().collect() };
        let lit_at = |value: f32| {
            lights
                .iter()
                .filter(|light| light.lit(Some(&at(value)), &[[1.0; 3]; 4], None, 1.0).is_some())
                .count()
        };
        let (off, on) = (lit_at(0.0), lit_at(1.0));
        eprintln!(
            "teleporter forced lights: {:?}; {} read, {off} lit at 0, {on} at 1",
            forced.iter().map(|attachment| (&attachment.path, &attachment.scale_by)).collect::<Vec<_>>(),
            lights.len()
        );
        assert!(!lights.is_empty(), "the teleporter has a forced light");
        assert!(
            forced.iter().all(|attachment| attachment.scale_by == "teleporter_active"),
            "its scale is teleporter_active"
        );
        assert_eq!(off, 0, "dark while its scale reads 0, forced or not");
    }

    /// The rotation's second row is the light's left, `up × forward`, and its
    /// up is made square to the forward.
    #[test]
    fn a_lights_axes_are_its_left_and_a_square_up() {
        let (left, up) = light_axes([1.0, 0.0, 0.0], [0.3, 0.0, 1.0]);
        assert!((left[1] - 1.0).abs() < 1e-6 && left[0].abs() < 1e-6, "{left:?}");
        assert!((up[2] - 1.0).abs() < 1e-6 && up[0].abs() < 1e-6, "{up:?}");
        // Up along the forward falls back on world up.
        let (left, _) = light_axes([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert!((left[1] - 1.0).abs() < 1e-6, "{left:?}");
        // A light facing straight up falls back on world forward.
        let (left, _) = light_axes([0.0, 0.0, 1.0], [0.0, 0.0, 1.0]);
        assert!((left[1] + 1.0).abs() < 1e-6, "{left:?}");
    }

    /// A frustum light with no field of view still hands the pass finite
    /// rotation rows, and a light on a node posed at twice its size faces
    /// along unit axes.
    #[test]
    fn a_frustum_with_no_angle_and_a_scaled_node_give_finite_unit_axes() {
        let light = ReachLight {
            object: 0,
            node: 0,
            position: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            only_under: None,
            scale_by: String::new(),
            change_color: None,
            tag: Arc::new(ReachLightTag {
                frustum: true,
                field_of_view: 0.0,
                ..white_light_tag()
            }),
        };
        let doubled = [
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 2.0, 0.0, 0.0],
            [0.0, 0.0, 2.0, 0.0],
        ];
        let lit = light
            .lit(None, &[[1.0; 3]; 4], Some(&doubled), 0.0)
            .expect("a white light gives light");
        assert!(
            lit.rotation.iter().flatten().all(|value| value.is_finite()),
            "{:?}",
            lit.rotation
        );
        assert_eq!(lit.forward, [1.0, 0.0, 0.0]);
    }

    #[test]
    fn an_inline_light_packs_its_rows_from_the_light_not_the_apex() {
        let rows = lit(ReachLightMethod::Inline).simple_light_rows();
        assert_eq!(rows[0], [0.0, 0.0, 0.0, 0.0], "the light's own position");
        assert_eq!(rows[1], [-0.0, -0.0, -1.0, 0.0]);
        assert_eq!(rows[3], [0.9, 2.0, 5.0, 0.0]);
        assert_eq!(rows[4], [16.0, 4.0, 0.25, 0.0]);
    }

    #[test]
    fn only_inline_lights_reach_the_static_pass_and_no_more_than_the_throttle() {
        let mut all = vec![lit(ReachLightMethod::Screenspace)];
        all.extend(std::iter::repeat_n(lit(ReachLightMethod::Inline), 9));
        assert_eq!(inline_rows(&all).len(), MOST_INLINE_LIGHTS);
        assert!(inline_rows(&[lit(ReachLightMethod::Screenspace)]).is_empty());
    }
}
