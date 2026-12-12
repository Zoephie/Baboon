//! Placing Halo 2's flares and lights on an object's markers, and the function values that scale them.

use crate::app::model_preview::h2::attachments::{LENS_FLARE_MARKERS, LIGHT_MARKERS, h2_attachments, h2_markers};
use crate::app::model_preview::{data::RenderModelPreviewMarker, load::TagReader};
use crate::app::model_preview::h2::effect_part::H2PartPlacement;
use super::flares::{H2Flare, H2FlareAt, H2FlareEffect, read_h2_flare};
use super::light::{H2GelLight, H2Light, H2PointLight, ReadLight, read_h2_light};
use super::{
    FunctionValues, H2EffectLight, H2EffectPart, MarkerFrame, elements, for_each_attached_part,
    object_input, part_markers, tag_function_at,
};
use blam_tags::{TagFile, TagFunction, TagStruct};
use std::sync::Arc;

/// `sub_946960`'s divisor for the near plane's edge, `dword_EB9D38`.
pub(super) const NEAR_EDGE_DIVISOR: f32 = 40.0;

/// What `sub_946960` leaves between the apex and the near plane's edge.
pub(super) const NEAR_EDGE_BIAS: f32 = 0.0078125;

/// The bounds tool's postprocess holds `field of view` to, in degrees.
pub(super) const FIELD_OF_VIEW: [f32; 2] = [1.0, 120.0];

/// What the brightness of `sub_8ED2A0` comes to, at most.
pub(super) const BRIGHTEST: f32 = 4.0;

/// The second of two fields that share a name, by its place in the struct.
pub(super) fn second_field_int(root: TagStruct<'_>, name: &str) -> Option<i128> {
    let field = root.fields().filter(|field| field.name() == name).nth(1)?;
    root.read_int_any(&format!("{name}#{}", field.ordinal()))
}

/// What a light's colors and size interpolate by: its attachment's function,
/// or for an effect's light, its clock. None while that light does not exist.
pub(super) fn light_value(
    light: &H2Light,
    effect: Option<&H2EffectLight>,
    scale_by: &str,
    values: Option<&FunctionValues>,
    time: f32,
    onset: f32,
) -> Option<f32> {
    let on = attachment_value(scale_by, values);
    match effect {
        Some(effect) => effect.value(light, on, time, onset),
        None => Some(on),
    }
}

/// What an attachment's `scale by` reads: full with none named, and the
/// idle object's input for a name nothing gave a value.
pub(in crate::app::model_preview) fn attachment_value(
    name: &str,
    values: Option<&FunctionValues>,
) -> f32 {
    if name.is_empty() {
        return 1.0;
    }
    let known = values.and_then(|values| values.get(name)).copied();
    known.unwrap_or_else(|| object_input(name))
}

pub(super) fn scale_function(entry: TagStruct<'_>, block: &str) -> Option<Arc<TagFunction>> {
    let element = *elements(entry, block).first()?;
    tag_function_at(&element, "function").map(Arc::new)
}

/// Where one light goes, and what drives it.
struct H2LightPlace {
    place: MarkerFrame,
    node: usize,
    marker_scale: f32,
    only_under: Option<(String, String)>,
    scale_by: String,
    change_color: Option<usize>,
    effect: Option<H2EffectLight>,
}

/// What [`read_h2_flares`] finds on an object.
#[derive(Default)]
pub(in crate::app::model_preview) struct H2LightsFound {
    pub(in crate::app::model_preview) flares: Vec<H2FlareAt>,
    pub(in crate::app::model_preview) points: Vec<H2PointLight>,
    pub(in crate::app::model_preview) gels: Vec<H2GelLight>,
}

/// What a light puts on the object: a sphere's light, a frustum's gel pass,
/// and the flare `light_submit_lens_flares` submits for it.
fn place_h2_light(
    reader: &TagReader,
    path: &str,
    owner: u8,
    at: H2LightPlace,
    found: &mut H2LightsFound,
) {
    let Some(ReadLight {
        light,
        lights_model,
        frustum,
        flare,
    }) = read_h2_light(reader, path)
    else {
        return;
    };
    let (place, node) = (at.place, at.node);
    if let Some(frustum) = frustum {
        found.gels.push(H2GelLight {
            object: owner,
            node,
            position: place.position,
            forward: place.axes[0],
            up: place.axes[2],
            scale_by: at.scale_by.clone(),
            light: light.clone(),
            frustum,
            effect: at.effect.clone(),
            only_under: at.only_under.clone(),
        });
    }
    if lights_model {
        found.points.push(H2PointLight {
            object: owner,
            node,
            position: place.position,
            scale_by: at.scale_by.clone(),
            light: light.clone(),
            effect: at.effect.clone(),
            only_under: at.only_under.clone(),
            path: path.to_owned(),
        });
    }
    // A preview is a third person view.
    let Some(flare) = flare.filter(|flare| !flare.flags.only_first_person) else {
        return;
    };
    found.flares.push(H2FlareAt {
        object: owner,
        node,
        position: place.position,
        forward: place.axes[0],
        marker_scale: at.marker_scale,
        only_under: at.only_under,
        scale_by: at.scale_by,
        change_color: at.change_color,
        light: Some(light),
        effect: at.effect.map(H2FlareEffect::Light),
        flare,
    });
}

/// `render_submit_object_attachments`' `lens_flare`s, at up to eight markers
/// of their names, and `light_submit_lens_flares`' lights, which take the
/// first; no name is the object's origin (`h2_markers`). Then
/// the lights its effects' events make, `effect_generate_part`'s only light,
/// and their `lens_flare` parts, which `sub_515280` submits at every marker
/// of their location: scale 1, tinted by the effect's color (its object's
/// change color, or white).
pub(in crate::app::model_preview) fn read_h2_flares(
    reader: &TagReader,
    object: &TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> H2LightsFound {
    let mut found = H2LightsFound::default();
    let lens_group = u32::from_be_bytes(*b"lens");
    let light_group = u32::from_be_bytes(*b"ligh");
    for attachment in h2_attachments(object) {
        let (group, path) = (attachment.group, attachment.path);
        let (scale_by, change_color) = (attachment.scale_by, attachment.change_color);
        if group == light_group {
            let Some(marker) = h2_markers(markers, &attachment.marker, LIGHT_MARKERS)
                .into_iter()
                .next()
            else {
                continue;
            };
            let (place, node) = frame(&marker);
            let at = H2LightPlace {
                place,
                node,
                marker_scale: marker.scale,
                only_under: marker.only_under,
                scale_by,
                change_color,
                effect: None,
            };
            place_h2_light(reader, &path, owner, at, &mut found);
            continue;
        }
        if group != lens_group {
            continue;
        }
        let Some(flare) = read_h2_flare(reader, &path).map(Arc::new) else {
            continue;
        };
        if flare.flags.only_first_person {
            continue;
        }
        for marker in h2_markers(markers, &attachment.marker, LENS_FLARE_MARKERS) {
            let (place, node) = frame(&marker);
            found.flares.push(H2FlareAt {
                object: owner,
                node,
                position: place.position,
                forward: place.axes[0],
                marker_scale: marker.scale,
                only_under: marker.only_under,
                scale_by: scale_by.clone(),
                change_color,
                light: None,
                effect: None,
                flare: Arc::clone(&flare),
            });
        }
    }
    for_each_attached_part(reader, object, |part| {
        if part.group == lens_group {
            let third_person = |flare: &H2Flare| !flare.flags.only_first_person;
            let Some(flare) = read_h2_flare(reader, &part.path).filter(third_person) else {
                return;
            };
            let flare = Arc::new(flare);
            let change_color = part.effect.change_color;
            for marker in part_markers(markers, &part.marker, part.effect.once) {
                let (place, node) = frame(&marker);
                let (place, node) = H2PartPlacement::Drawn.placed(place, node);
                found.flares.push(H2FlareAt {
                    object: owner,
                    node,
                    position: place.position,
                    forward: place.axes[0],
                    marker_scale: 1.0,
                    only_under: marker.only_under,
                    scale_by: part.effect.scale_by.clone(),
                    change_color,
                    light: None,
                    effect: Some(H2FlareEffect::Part(H2EffectPart::new(&part))),
                    flare: Arc::clone(&flare),
                });
            }
            return;
        }
        if part.group != light_group {
            return;
        }
        // `sub_8EBD10` takes the location's node, or none if not attached.
        let placement = H2PartPlacement::of(&part, true);
        let Some(marker) = part_markers(markers, &part.marker, part.effect.once)
            .into_iter()
            .next()
        else {
            return;
        };
        let (place, node) = frame(&marker);
        let (place, node) = placement.placed(place, node);
        let at = H2LightPlace {
            place,
            node,
            marker_scale: 1.0,
            only_under: marker.only_under,
            scale_by: part.effect.scale_by.clone(),
            change_color: None,
            effect: Some(H2EffectLight::new(
                Arc::clone(&part.times),
                part.event,
                part.scaled,
            )),
        };
        place_h2_light(reader, &part.path, owner, at, &mut found);
    });
    found
}
