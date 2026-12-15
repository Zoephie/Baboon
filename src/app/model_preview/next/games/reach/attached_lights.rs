//! The `light`s a Reach level's objects attach, as screen-space lights
//! beside the `stli` ones ([`super::lights`]).
//!
//! `attachments_new` (the 360's 0x82B64148) gives every created object its
//! attached lights, one per marker of the attachment's name
//! (`light_new_attached`), and `attachments_update` (0x82B64898, run at
//! once) keeps a light while its attachment is `force always on`, its
//! `primary scale` is unset, or `object_get_function_value` answers for the
//! scale, deleting the rest. `light_update_state` (0x82B75170) then scales
//! the intensity by the scale's value, and `light_update_active_status`
//! (0x82B756B0) leaves a light of colour 0 inactive, and one on a weapon
//! with no parent inactive unless its tag is `always on for weapon`. So at
//! rest a light shines exactly while its scale is on: the warthog's
//! headlights and dashboard (`driver_seat_power`, unpowered with nobody in
//! the seat) stay dark. The scale's value is the object's at rest
//! ([`Halo3LevelObjects::function_values_at_rest`], Reach's exporters).
//!
//! Each light is the GL preview's `ReachLight::lit` at its marker in the
//! world, made a [`ReachScreenLight`]: the volume's origin, the light's
//! axes, its colour (intensity and scale in), attenuation and cone, a
//! frustum's half-angle tangent and height scale read back from its
//! rotation rows.
//!
//! Cheap lights (RH-FX): those an object attaches, shining while their
//! scale is on, and those its started effects' `gldf` parts place
//! ([`effect_cheap_lights`], reach_tag_test 0x140372B60), each a sphere
//! whose colour is exposed whole ([`cheap_exposure_ratio`]), an effect's
//! fading out near the eye by its `closeup fading distance`. A still holds
//! their functions and events at the still's moment.
//!
//! Markers (`internal_object_get_markers_by_string_id`, 0x82B45B00): every
//! marker of the name the object's regions draw (at most
//! [`MOST_MARKERS`]); none of the name gives the root node only for an
//! empty name or `root`, and nothing for any other name (Halo 3's falls
//! back to the root node for any name; Reach's returns no marker). Halo 4's
//! rule is the same (`super::super::halo4::attached_lights`).
//!
//! Not drawn: `Inline` lights (the static pass's `simple_lights`, which
//! the level fills from `stli` alone), `Re-render` lights (no kit object at
//! rest has one), the
//! per-view priority throttle's fade (each draws at full while among the
//! nearest `max screenspace dynamic lights`), and lights on a model
//! variant's child whose definition attaches none of its own.

use blam_sim::objects::object_placement::ObjectType;

use super::lights::ReachScreenLight;
use blam_sim::objects::object_markers::MarkerFrame;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::effects::scenery::object_group_tag;
use crate::app::model_preview::next::games::halo3::lights::OBJECT_FUNCTION_TIME;
use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObjects, compose};
use blam_sim::math::bounds::cross;
use blam_sim::math::bounds::normalize;
use blam_sim::objects::object_lights_reach::ReachLightMethod;
use blam_sim::objects::object_lights_reach::ReachLitLight;
use blam_sim::objects::object_lights_reach::read_reach_lights;
use crate::core::source::TagSource;

/// `light_new_attached`'s marker buffer: at most 8 markers of a name.
pub const MOST_MARKERS: usize = 8;

/// What [`reach_attached_lights`] made, and what it left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttachedLightCounts {
    /// Objects read (with a definition).
    pub objects: usize,
    /// Lights placed (one per marker).
    pub placed: usize,
    /// Lights left dark: a scale off, no colour, a loose weapon's.
    pub dark: usize,
    /// Lights that draw otherwise (inline, re-render).
    pub other_methods: usize,
    /// The `primary scale` of each light that shines, and of each left
    /// dark, in order (what the tests read).
    pub lit_scales: Vec<String>,
    pub dark_scales: Vec<String>,
    /// Cheap lights the objects attach that shine at rest, and those their
    /// started effects' `gldf` parts place (RH-FX).
    pub cheap: usize,
    pub effect_cheap: usize,
    /// Lights its started effects' `ligh` parts make that shine at rest
    /// (REACH-FX-AUDIT).
    pub effect_lights: usize,
}

impl AttachedLightCounts {
    /// One line for the compose's notes.
    pub fn summary(&self) -> String {
        format!(
            "{} objects, {} placed, {} shine, {} dark, {} drawn otherwise; cheap lights: {} attached, {} of effects",
            self.objects,
            self.placed,
            self.lit_scales.len(),
            self.dark,
            self.other_methods,
            self.cheap,
            self.effect_cheap
        )
    }

    pub(in crate::app::model_preview) fn shine(&mut self, scale: &str) {
        self.lit_scales.push(scale.to_owned());
    }

    pub(in crate::app::model_preview) fn darken(&mut self, scale: &str) {
        self.dark += 1;
        self.dark_scales.push(scale.to_owned());
    }
}

/// The world frames of `name`'s markers on object `index` (module doc):
/// each marker of the group whose region draws its permutation, at most
/// [`MOST_MARKERS`]; with none, the root node for an empty name or `root`,
/// else nothing. An object with no model has only its root.
pub(in crate::app::model_preview) fn world_markers(objects: &Halo3LevelObjects, index: usize, name: &str) -> Vec<RenderModelPreviewMarker> {
    let Some(object) = objects.objects.get(index) else { return Vec::new() };
    let model = object.model.and_then(|m| objects.models.get(m as usize));
    let mut frames: Vec<[f32; 12]> = model
        .map(|model| {
            model
                .markers
                .iter()
                .filter(|m| !name.is_empty() && m.group.eq_ignore_ascii_case(name))
                .filter(|m| match m.region {
                    Some(region) => {
                        let drawn = object.regions.permutations.get(usize::from(region)).copied().flatten();
                        drawn.is_some() && (m.permutation.is_none() || drawn == m.permutation)
                    }
                    None => true,
                })
                .take(MOST_MARKERS)
                .map(|m| compose(&object.transform, &m.frame))
                .collect()
        })
        .unwrap_or_default();
    if frames.is_empty() && (name.is_empty() || name.eq_ignore_ascii_case("root")) {
        frames.push(object.transform);
    }
    frames.into_iter().map(|frame| world_marker(name, &frame)).collect()
}

/// A world frame as a preview marker named `name` (axes unit length).
fn world_marker(name: &str, frame: &[f32; 12]) -> RenderModelPreviewMarker {
    let axis = |c: usize| normalize([frame[c * 3], frame[c * 3 + 1], frame[c * 3 + 2]]);
    RenderModelPreviewMarker {
        name: name.to_owned(),
        node_index: 0,
        position: [frame[9], frame[10], frame[11]],
        axes: [axis(0), axis(1), axis(2)],
        scale: 1.0,
        only_under: None,
    }
}

/// A world marker as the attach readers' frame: already in the world.
pub(in crate::app::model_preview) fn world_frame(marker: &RenderModelPreviewMarker) -> (MarkerFrame, usize) {
    (MarkerFrame { axes: marker.axes, position: marker.position, node: 0, bind: None }, 0)
}

/// Every marker object `index`'s attachments name, in the world: the
/// attachment readers' marker list.
pub(in crate::app::model_preview) fn attachment_markers(objects: &Halo3LevelObjects, index: usize, tag: &blam_tags::TagFile) -> Vec<RenderModelPreviewMarker> {
    let mut names: Vec<String> = Vec::new();
    for (_, _, attachment) in blam_sim::objects::object_attachments::attachment_refs(tag) {
        let marker = blam_sim::effects::effects::marker_name(attachment, "marker");
        let marker = if marker.is_empty() { "root".to_owned() } else { marker };
        if !names.iter().any(|known| known.eq_ignore_ascii_case(&marker)) {
            names.push(marker);
        }
    }
    names.iter().flat_map(|name| world_markers(objects, index, name)).collect()
}

/// [`attachment_markers`] and every marker the locations of the effects
/// object `index` attaches name, in the world: what its effects' parts
/// resolve their locations among (`effect_build_locations`). An effect
/// scenery's fire names its location `marker`, which no attachment does.
pub(in crate::app::model_preview) fn effect_markers(objects: &Halo3LevelObjects, index: usize, tag: &blam_tags::TagFile, reader: &TagReader) -> Vec<RenderModelPreviewMarker> {
    let mut markers = attachment_markers(objects, index, tag);
    let mut names: Vec<String> = Vec::new();
    blam_sim::effects::effects::for_each_attached_effect(reader, tag, |open| {
        for location in &open.locations {
            let name = blam_sim::effects::effects::marker_name(*location, "marker name");
            if !name.is_empty() && !names.iter().any(|known| known.eq_ignore_ascii_case(&name)) {
                names.push(name);
            }
        }
    });
    for name in names {
        if !markers.iter().any(|known| known.name.eq_ignore_ascii_case(&name)) {
            markers.extend(world_markers(objects, index, &name));
        }
    }
    markers
}

/// A lit light as the level's screen-space light (module doc); `None` for
/// one that draws otherwise. `up` is the marker's up, which the light's
/// rows were squared against.
pub(in crate::app::model_preview) fn screen_light_of(lit: &ReachLitLight, up: [f32; 3]) -> Option<ReachScreenLight> {
    if lit.method != ReachLightMethod::Screenspace || lit.cheap {
        return None;
    }
    let forward = normalize(lit.forward);
    let left = normalize(cross(normalize(up), forward));
    let up = cross(forward, left);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // A frustum's rows are `0.5·(forward − up·cot/height)` and
    // `0.5·(forward − left·cot)`: the tangent is `1 / cot`, the height scale
    // the ratio of the two.
    let frustum = lit.frustum.then(|| {
        let across = dot(lit.rotation[1], left).abs();
        let high = dot(lit.rotation[0], up).abs();
        let tangent = if across > 1e-6 { 0.5 / across } else { 0.0 };
        let aspect = if high > 1e-6 { across / high } else { 1.0 };
        [tangent, aspect]
    });
    Some(ReachScreenLight {
        bsp: 0,
        instance: u32::MAX,
        position: lit.origin,
        forward,
        left,
        up,
        color: lit.color,
        specular: lit.specular,
        fade_out: f32::MAX,
        fade_start: f32::MAX,
        attenuation: lit.attenuation,
        power: lit.falloff_power,
        frustum,
        near_fading: 0.0,
    })
}

/// Every attached light of `objects` that shines at rest (module doc).
/// The third list: the `Inline` lights of the objects' started effects
/// (REACH-FX-AUDIT), for the level's inline (`simple_lights`) list.
/// `level` (its collision and active BSPs) moves a light part marked
/// `offset origin away from geometry` off the geometry
/// (`next::effects::unobstructed`); none leaves it where it is.
pub(in crate::app::model_preview) fn reach_attached_lights(objects: &Halo3LevelObjects, source: &TagSource, level: Option<&blam_sim::scenario::scenario_zone_state::Level>) -> (Vec<ReachScreenLight>, AttachedLightCounts, Vec<super::lights::ReachSimpleLight>) {
    let reader = TagReader::new(source);
    let mut counts = AttachedLightCounts::default();
    let mut out = Vec::new();
    let mut inline = Vec::new();
    for (index, object) in objects.objects.iter().enumerate() {
        let Some(definition) = objects.definition_of(index) else { continue };
        let Some(group) = object_group_tag(&definition.tag.group) else { continue };
        let Ok(tag) = reader.load(&definition.tag.path, &definition.tag.group, group) else { continue };
        counts.objects += 1;
        let markers = attachment_markers(objects, index, &tag);
        let (lights, cheap) = read_reach_lights(&reader, &tag, 0, &markers, world_frame);
        // RH-FX: the cheap lights it attaches (`render_object_attachments`'
        // `gldf`, shining while their scale is on), and those its started
        // effects' `gldf` parts place.
        for light in &cheap {
            let wanted: Vec<String> = light.inputs().filter(|n| !n.is_empty()).map(str::to_owned).collect();
            let values = objects.function_values_at_rest(index, &wanted, OBJECT_FUNCTION_TIME);
            if let Some(lit) = light.lit(Some(&values), &object.change_colors, None, OBJECT_FUNCTION_TIME) {
                counts.cheap += 1;
                out.push(cheap_screen_light(&lit, 0.0));
            }
        }
        for made in effect_cheap_lights(objects, index, &tag, &reader) {
            counts.effect_cheap += 1;
            out.push(made);
        }
        // REACH-FX-AUDIT: the lights its started effects' `ligh` parts make.
        for (lit, up) in effect_part_lights(objects, index, &tag, &reader, level) {
            counts.effect_lights += 1;
            match lit.method {
                ReachLightMethod::Inline => inline.push(simple_light_of(&lit, up)),
                _ => out.extend(screen_light_of(&lit, up)),
            }
        }
        // `light_update_active_status`: a weapon lying loose.
        let loose_weapon = object.kind == ObjectType::Weapon && object.parent.is_none();
        for light in lights {
            counts.placed += 1;
            if loose_weapon && !always_on_for_weapon(&reader, &tag, light.scale_name()) {
                counts.darken(light.scale_name());
                continue;
            }
            let wanted: Vec<String> = light.inputs().filter(|n| !n.is_empty()).map(str::to_owned).collect();
            let values = objects.function_values_at_rest(index, &wanted, OBJECT_FUNCTION_TIME);
            let Some(lit) = light.lit(Some(&values), &object.change_colors, None, OBJECT_FUNCTION_TIME) else {
                counts.darken(light.scale_name());
                continue;
            };
            // The marker's up the reader placed the light by: the nearest
            // world marker to the light's own position.
            let up = markers
                .iter()
                .min_by(|a, b| distance2(a.position, lit.position).total_cmp(&distance2(b.position, lit.position)))
                .map_or([0.0, 0.0, 1.0], |m| m.axes[2]);
            match screen_light_of(&lit, up) {
                Some(made) => {
                    counts.shine(light.scale_name());
                    out.push(made);
                }
                None => counts.other_methods += 1,
            }
        }
    }
    (out, counts, inline)
}

/// An effect's `Inline` light as an entry of the level's inline list
/// (`simple_lights`): its place, forward, up and colour, its cone, its
/// `attenuation end`/`start` as the inline far bounds (`simple_light_rows`'
/// reading of `ReachLitLight::range`). It joins the `stli` inline lights
/// nearest first, unfaded: how `build_simple_light_draw_list` ranks dynamic
/// lights against the level's is not traced.
fn simple_light_of(lit: &ReachLitLight, up: [f32; 3]) -> super::lights::ReachSimpleLight {
    let [end, start] = lit.range;
    let [_, _, cutoff, ratio] = lit.attenuation;
    super::lights::ReachSimpleLight {
        bsp: 0,
        instance: u32::MAX,
        position: lit.position,
        forward: normalize(lit.forward),
        up: normalize(up),
        color: lit.color,
        cone: [cutoff, ratio, lit.falloff_power],
        far: [start, end],
        fade_out: f32::INFINITY,
        fade_start: f32::INFINITY,
        spot: lit.frustum,
    }
}

/// How much brighter a cheap light's colour is exposed than a tag light's:
/// `render_cheap_screenspace_lights` takes the exposure whole, a tag light
/// `g_exposure.r` (the exposure over the HDR target's dark multiple; the
/// GL preview's `screen_light_exposure`). The screen lights' material
/// exposes every colour by `g_exposure.r`, so a cheap light's carries the
/// ratio.
pub fn cheap_exposure_ratio() -> f32 {
    let [scaled, _, whole, _] = blam_sim::render::render_exposure::stops_exposure(0.0);
    whole / scaled
}

/// A lit cheap light as the level's screen-space light: a sphere at its
/// place with the GL preview's attenuation, its colour carrying
/// [`cheap_exposure_ratio`], fading by `near_fading` (an effect's).
pub(in crate::app::model_preview) fn cheap_screen_light(lit: &ReachLitLight, near_fading: f32) -> ReachScreenLight {
    let ratio = cheap_exposure_ratio();
    ReachScreenLight {
        bsp: 0,
        instance: u32::MAX,
        position: lit.origin,
        forward: [1.0, 0.0, 0.0],
        left: [0.0, 1.0, 0.0],
        up: [0.0, 0.0, 1.0],
        color: lit.color.map(|channel| channel * ratio),
        specular: false,
        fade_out: f32::MAX,
        fade_start: f32::MAX,
        attenuation: lit.attenuation,
        power: lit.falloff_power,
        frustum: None,
        near_fading,
    }
}

/// The cheap lights object `index`'s started effects place at rest
/// (reach_tag_test 0x140372B60, run every frame over each live effect: for
/// each running event's `gldf` part, at each of its location's markers, a
/// cheap screen-space light of the part's colour × intensity, radius and
/// falloff, each function at the event's age over its duration, faded by
/// its `closeup fading distance`). An effect starts while
/// its attachment's primary scale is unset or on (`attachments_update`);
/// an event effect (`once`) waits on its event, which a level at rest
/// never sends. Markers follow Reach's rule ([`world_markers`]).
fn effect_cheap_lights(objects: &Halo3LevelObjects, index: usize, tag: &blam_tags::TagFile, reader: &TagReader) -> Vec<ReachScreenLight> {
    use blam_sim::objects::object_functions::object_value;
    let Some(object) = objects.objects.get(index) else { return Vec::new() };
    let cheap_group = u32::from_be_bytes(*b"gldf");
    let markers = effect_markers(objects, index, tag, reader);
    let mut out = Vec::new();
    blam_sim::effects::effects::for_each_attached_part(reader, tag, |part| {
        if part.group != cheap_group || part.effect.once {
            return;
        }
        let scale = part.effect.scale_by.as_str();
        if !scale.is_empty() {
            let values = objects.function_values_at_rest(index, &[scale.to_owned()], OBJECT_FUNCTION_TIME);
            if object_value(Some(&values), scale) <= 0.0 {
                return;
            }
        }
        // The part's event is running and lasts (`*(event + 0x10) > 0`, its
        // duration); its functions read the event's age over its duration
        // (`*(event + 0xC) / *(event + 0x10)`), the range input 1
        // (0x140372E0C–0x140372E1D), not the clock.
        if part.times.duration(part.event).is_none_or(|duration| duration <= 0.0) {
            return;
        }
        let Some(age) = part.times.age(part.event, OBJECT_FUNCTION_TIME) else { return };
        let Some(light) = blam_sim::objects::object_lights_reach::read_cheap_light(reader, &part.path) else { return };
        for marker in part.effect.locations(&markers, &part.marker, &world_frame) {
            let placed = light.placed_at(marker.position);
            // No object scale reaches it (`lit` takes its input as the
            // functions' input: here the event's age).
            if let Some(lit) = placed.lit(None, &object.change_colors, None, age) {
                out.push(cheap_screen_light(&lit, light.near_fading));
            }
        }
    });
    out
}

/// The lights the started effects of object `index` make with their `ligh`
/// parts (REACH-FX-AUDIT), shining at the still. `event_generate_part`'s
/// `ligh` case (the 360's 0x82EB4FB8) makes one with `light_new_unattached`
/// (0x82B73578) at each of the part's locations as its event's pass starts
/// (`effect_start_event` → `event_generate_parts`), only while the event has
/// not run already unless the part is `create even when event loops back to
/// self` ([`EffectLightClock`], Halo 3's rule, which Reach's code shares:
/// `effect_start_event` 0x82EB1890 sets the running bit after the parts).
/// Each is valued by [`ReachLight::lit_effect`]; an effect starts while its
/// attachment's primary scale is unset or on, and an event effect waits on
/// its event, which a level at rest never sends.
fn effect_part_lights(objects: &Halo3LevelObjects, index: usize, tag: &blam_tags::TagFile, reader: &TagReader, level: Option<&blam_sim::scenario::scenario_zone_state::Level>) -> Vec<(ReachLitLight, [f32; 3])> {
    use blam_sim::effects::effects::part_frame;
    use blam_sim::effects::effects::read_part_placement;
    use blam_sim::objects::object_functions::object_value;
    use crate::app::model_preview::next::games::halo3::lights::EffectLightClock;
    use blam_sim::objects::object_lights_reach::ReachLight;
    let light_group = u32::from_be_bytes(*b"ligh");
    let markers = effect_markers(objects, index, tag, reader);
    let mut out = Vec::new();
    blam_sim::effects::effects::for_each_attached_part(reader, tag, |part| {
        if part.group != light_group || part.effect.once {
            return;
        }
        let scale = part.effect.scale_by.as_str();
        if !scale.is_empty() {
            let values = objects.function_values_at_rest(index, &[scale.to_owned()], OBJECT_FUNCTION_TIME);
            if object_value(Some(&values), scale) <= 0.0 {
                return;
            }
        }
        let Ok(effect) = reader.load(&part.effect.path, "effect", *b"effe") else { return };
        let reuse = !blam_sim::tag_files::tag_fields::has_flag(effect.root(), "flags", "do not re-use parts when looping");
        let every_pass = blam_sim::tag_files::tag_fields::has_flag(part.part, "flags", "create even when event loops back to self");
        let clock = EffectLightClock { times: std::sync::Arc::clone(&part.times), event: part.event, first_only: reuse && !every_pass && part.times.loops_back_to_itself(part.event) };
        let (offset, yaw, pitch) = read_part_placement(part.part);
        for marker in part.effect.locations(&markers, &part.marker, &world_frame) {
            let (place, node) = world_frame(&marker);
            let (place, _, _) = part.placed(place, node);
            let mut place = part_frame(&place, offset, yaw, pitch);
            // `offset origin away from geometry`: a radius drawn from the
            // part's `radius modifier bounds` (from the global seed: a light
            // part makes its effect deterministic, so the preview's stand-in
            // stream draws it), the origin moved off what that sphere meets.
            if let Some(level) = level
                && blam_sim::tag_files::tag_fields::has_flag(part.part, "flags", "offset origin away from geometry (lights)")
            {
                let bounds = part.part.read_real_bounds("radius modifier bounds");
                let seed = blam_sim::effects::effects::effect_seed(effect.root(), &part.effect.path) ^ (part.event as u32).wrapping_mul(0x9E37_79B9);
                let radius = blam_sim::math::random_math::Random(seed).range(bounds.lower, bounds.upper);
                let (center, _, _) = crate::app::model_preview::next::effects::unobstructed::level_unobstructed_point(&level.collision, level.active, place.position, radius);
                place.position = center;
            }
            let Some(light) = ReachLight::effect_light(reader, &part.path, &place) else { continue };
            if light.first_person_only() {
                continue;
            }
            let Some(age) = clock.age(OBJECT_FUNCTION_TIME, light.destroy_after()) else { continue };
            let wanted: Vec<String> = light.inputs().filter(|n| !n.is_empty()).map(str::to_owned).collect();
            let values = objects.function_values_at_rest(index, &wanted, OBJECT_FUNCTION_TIME);
            if let Some(lit) = light.lit_effect(Some(&values), age) {
                out.push((lit, place.axes[2]));
            }
        }
    });
    out
}

fn distance2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum()
}

/// Whether any `light` this object attaches under the scale `scale` is
/// `always on for weapon` (the reader keeps no flags, so the tag is asked).
fn always_on_for_weapon(reader: &TagReader, object: &blam_tags::TagFile, scale: &str) -> bool {
    let light = u32::from_be_bytes(*b"ligh");
    blam_sim::objects::object_attachments::attachments_of(object, light).any(|(path, attachment)| {
        attachment.read_string_id("primary scale").unwrap_or_default() == scale
            && reader
                .load(&path, "light", *b"ligh")
                .is_ok_and(|tag| blam_sim::tag_files::tag_fields::has_flag(tag.root(), "flags", "always on for weapon"))
    })
}

#[cfg(test)]
pub(in crate::app::model_preview) mod tests {
    use super::*;
    use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObject, Halo3ObjectModel, ModelMarker, frame};
    use crate::app::model_preview::next::scene::object::RegionMask;

    fn one_object(markers: Vec<ModelMarker>) -> Halo3LevelObjects {
        let transform = frame([[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], [10.0, 0.0, 0.0], 1.0);
        Halo3LevelObjects {
            objects: vec![Halo3LevelObject {
                created: 0,
                placement: 0,
                kind: ObjectType::Vehicle,
                definition: None,
                model: Some(0),
                name: None,
                variant: String::new(),
                regions: RegionMask { permutations: vec![Some(0)] },
                change_colors: [[1.0; 3]; 4],
                transform,
                sphere: Default::default(),
                parent: None,
                root: 0,
                bsps: Default::default(),
                cluster: None,
                device: None,
                light: 0,
                casts_shadow: false,
                cubemap: None,
                fade: Default::default(),
                instance: None,
                pose: None,
            }],
            instances: Vec::new(),
            definitions: Vec::new(),
            models: vec![Halo3ObjectModel { regions: vec![("hull".to_owned(), vec!["base".to_owned()])], markers, ..Halo3ObjectModel::default() }],
            lights: Vec::new(),
            variant_children: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn marker(group: &str, at: [f32; 3], region: Option<u16>, permutation: Option<u16>) -> ModelMarker {
        ModelMarker { group: group.to_owned(), region, permutation, frame: frame([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], at, 1.0) }
    }

    /// Every marker of the name the regions draw lands in the world (the
    /// object turned a quarter about z); one under a permutation not drawn
    /// does not; a missing name gives nothing (Reach's rule; the control:
    /// Halo 3's lookup gives the root node), and `root` or no name the
    /// object's origin.
    #[test]
    fn markers_follow_reachs_lookup() {
        let objects = one_object(vec![
            marker("headlight", [1.0, 0.0, 0.0], None, None),
            marker("headlight", [2.0, 0.0, 0.0], Some(0), Some(0)),
            marker("headlight", [3.0, 0.0, 0.0], Some(0), Some(1)),
        ]);
        let found = world_markers(&objects, 0, "headlight");
        assert_eq!(found.len(), 2, "the third's permutation is not drawn");
        assert!((found[0].position[0] - 10.0).abs() < 1e-5 && (found[0].position[1] - 1.0).abs() < 1e-5, "{:?}", found[0].position);
        assert!((found[1].position[1] - 2.0).abs() < 1e-5);
        assert!(world_markers(&objects, 0, "brakelight").is_empty(), "no marker of the name: none");
        assert!(objects.models[0].marker("brakelight", &objects.objects[0].regions).is_some(), "the control: Halo 3's lookup gives the root node");
        for root in ["", "root"] {
            let at = world_markers(&objects, 0, root);
            assert_eq!(at.len(), 1);
            assert_eq!(at[0].position, [10.0, 0.0, 0.0]);
        }
    }

    /// A sphere keeps its attenuation and axes; a frustum's tangent and
    /// height scale come back from its rows; an inline light is no screen
    /// light (the control).
    #[test]
    fn lit_lights_become_screen_lights() {
        let forward = [1.0, 0.0, 0.0];
        let up = [0.0, 0.0, 1.0];
        let left = [0.0, 1.0, 0.0];
        let cot: f32 = 1.0 / (0.4f32).tan();
        let height = 0.5;
        let row = |side: [f32; 3], by: f32| -> [f32; 3] { std::array::from_fn(|k| 0.5 * (forward[k] - side[k] * by)) };
        let lit = ReachLitLight {
            method: ReachLightMethod::Screenspace,
            specular: true,
            frustum: true,
            origin: [0.0; 3],
            position: [1.0, 0.0, 0.0],
            forward,
            color: [2.0, 1.0, 0.5],
            falloff_power: 3.0,
            attenuation: [5.0, 0.25, 0.9, 2.0],
            rotation: [row(up, cot / height), row(left, cot), forward],
            range: [5.0, 1.0],
            cheap: false,
            near_fading: 0.0,
        };
        let made = screen_light_of(&lit, up).expect("screen space");
        let [tangent, aspect] = made.frustum.expect("a frustum");
        assert!((tangent - 0.4f32.tan()).abs() < 1e-4, "{tangent}");
        assert!((aspect - height).abs() < 1e-4, "{aspect}");
        assert_eq!(made.attenuation, lit.attenuation);
        assert_eq!(made.color, lit.color);
        assert!(made.specular);
        let sphere = ReachLitLight { frustum: false, rotation: [up, left, forward], ..lit };
        assert!(screen_light_of(&sphere, up).expect("a sphere").frustum.is_none());
        let inline = ReachLitLight { method: ReachLightMethod::Inline, ..lit };
        assert!(screen_light_of(&inline, up).is_none());
    }

    /// A kit level's objects, through the engine and B-7's placement;
    /// `None` (skipped) without the kit.
    pub(in crate::app::model_preview) fn kit_objects(game: blam_tags::game::GameId, scenario: &str) -> Option<(Halo3LevelObjects, TagSource)> {
        kit_objects_with(game, scenario, None, &blam_sim::objects::object_placement::CreationOptions::default())
    }

    /// [`kit_objects`] with a zone set (by name; `None`: Sapien's first
    /// selection) and Sapien's creation options.
    pub(in crate::app::model_preview) fn kit_objects_with(
        game: blam_tags::game::GameId,
        scenario: &str,
        zone_set: Option<&str>,
        options: &blam_sim::objects::object_placement::CreationOptions,
    ) -> Option<(Halo3LevelObjects, TagSource)> {
        use crate::app::model_preview::next::games::halo3::objects::{Halo3ObjectInputs, halo3_level_objects};
        use blam_sim::scenario::scenario_zone_sets::BspSelection;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, game, &definitions);
        let mut level = level_load(&mut provider, scenario, None, options).expect("the level loads");
        if let Some(name) = zone_set {
            let index = level.scenario.zone_sets.iter().position(|z| z.name.eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("{scenario} has {name}"));
            level = level_load(&mut provider, scenario, Some(BspSelection::ZoneSet(index as u16)), options).expect("the zone set loads");
        }
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, game);
        Some((objects, source))
    }

    /// Reach 35_island: each warthog makes its variant's children (its
    /// chaingun at the `turret` marker); the parked vehicles' lights on
    /// `driver_seat_power` (warthog headlight and dashboard, ghost and
    /// mongoose lights) stay dark, and so does every light whose scale is a
    /// driver's; the banshee's unscaled engine light (`fx_engine_light`)
    /// shines (the control: an attached light is drawn at all).
    #[test]
    fn island_vehicles_carry_their_turrets_and_rest_dark() {
        let Some((objects, source)) = kit_objects(blam_tags::game::GameId::HaloReach, "levels\\multi\\35_island\\35_island") else { return };
        let path_of = |i: usize| objects.definition_of(i).map(|d| d.tag.path.to_ascii_lowercase()).unwrap_or_default();
        let hogs: Vec<usize> = (0..objects.objects.len()).filter(|&i| path_of(i) == "objects\\vehicles\\human\\warthog\\warthog").collect();
        println!(
            "35_island: {} objects, {} warthogs, {} variant children: {:?}",
            objects.objects.len(),
            hogs.len(),
            objects.variant_children.len(),
            objects.variant_children.iter().map(|c| path_of(c.object as usize)).collect::<Vec<_>>()
        );
        assert!(!hogs.is_empty(), "35_island places warthogs");
        for &hog in &hogs {
            let parent = &objects.objects[hog];
            let wants = objects.definition_of(hog).map_or(0, |d| d.variant_children(&parent.variant).len());
            let made: Vec<_> = objects.variant_children.iter().filter(|c| c.parent as usize == hog).collect();
            assert!(wants > 0, "a Reach warthog's variant lists its gun");
            assert_eq!(made.len(), wants, "warthog {hog} (variant {:?})", parent.variant);
            for child in made {
                let object = &objects.objects[child.object as usize];
                assert_eq!(object.parent, Some(hog as u32));
                assert!(path_of(child.object as usize).starts_with("objects\\vehicles\\human\\warthog\\weapons\\"), "{}", path_of(child.object as usize));
                let moved = (0..3).map(|k| (object.transform[9 + k] - parent.transform[9 + k]).powi(2)).sum::<f32>().sqrt();
                assert!(moved > 0.1, "the gun sits at the warthog's marker, off its origin");
            }
        }
        let (lights, counts, inline) = reach_attached_lights(&objects, &source, None);
        println!("35_island attached lights: {}; lit {:?}; dark {:?}", counts.summary(), counts.lit_scales, counts.dark_scales);
        assert!(counts.dark_scales.iter().any(|s| s == "driver_seat_power"), "parked vehicles' driver lights are placed, and dark");
        assert!(!counts.lit_scales.iter().any(|s| s == "driver_seat_power" || s == "gunner_seat_power" || s == "illumination"), "nobody drives or fires: {:?}", counts.lit_scales);
        assert!(counts.lit_scales.iter().any(String::is_empty), "the control: the banshee's unscaled engine light shines");
        // Tag lights, the objects' cheap lights and their effects' lights,
        // the inline ones drawn apart (35_island: one attached cheap light).
        assert_eq!(lights.len(), counts.lit_scales.len() + counts.cheap + counts.effect_cheap + counts.effect_lights - inline.len());
        assert!(lights.iter().all(|l| l.color.iter().any(|c| *c > 0.0) && l.attenuation[0] > 0.0));
    }

    /// A cheap light's colour stands at the exposure whole, eight times a tag
    /// light's `g_exposure.r` (the GL preview's `screen_light_exposure`);
    /// an effect's fades out within its `closeup fading distance` of the
    /// eye and is full past twice it. Control: with no closeup distance the
    /// fade is the instance fade alone, at any distance.
    #[test]
    fn cheap_lights_expose_whole_and_fade_near_the_eye() {
        use blam_sim::objects::object_lights_reach::ReachLightMethod;
        use blam_sim::objects::object_lights_reach::ReachLitLight;
        use crate::app::model_preview::next::games::reach::lights::light_fade;
        assert_eq!(cheap_exposure_ratio(), 8.0);
        let lit = ReachLitLight {
            method: ReachLightMethod::Screenspace,
            specular: false,
            frustum: false,
            origin: [10.0, 0.0, 0.0],
            position: [10.0, 0.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            color: [0.5, 0.25, 0.0],
            falloff_power: 5.0,
            attenuation: [2.0, 1.0, -2.0, 1.0],
            rotation: [[0.0; 3]; 3],
            range: [2.0, 0.0],
            cheap: true,
            near_fading: 0.0,
        };
        let light = cheap_screen_light(&lit, 4.0);
        assert_eq!(light.color, [4.0, 2.0, 0.0]);
        assert_eq!(light.position, [10.0, 0.0, 0.0]);
        assert_eq!(light_fade(&light, [8.0, 0.0, 0.0]), None, "within the closeup distance: not added");
        assert!((light_fade(&light, [4.0, 0.0, 0.0]).unwrap() - 0.5).abs() < 1e-6, "halfway: six from it");
        assert_eq!(light_fade(&light, [-10.0, 0.0, 0.0]), Some(1.0), "full past twice it");
        let plain = cheap_screen_light(&lit, 0.0);
        assert_eq!(light_fade(&plain, [9.0, 0.0, 0.0]), Some(1.0), "control: no closeup distance, no near fade");
    }

    /// With `BLAM_TEST_HREK` (RH-FX, REACH-REGRESS): m20's fires (the
    /// `m20_fire_*`, `m40_large_fire_*` effect scenery of its burning
    /// interior, `zoneset_interior`) place cheap lights through their
    /// effects' `gldf` parts, each with a colour and a radius. Control:
    /// ff20_courtyard carries the same fires, placed in m20's interior with
    /// no `can attach to bsp flags`, manual flags or origin BSP, so its four
    /// BSPs (m20_000/010/015/020) hold none of them and the game creates
    /// none (MCC Sapien `0x14109B1A0`: policy bits, stored flags and the
    /// geometric BSPs only); the tag lights the level's objects attach are
    /// counted apart (screen space only).
    #[test]
    fn kit_m20_fires_place_effect_cheap_lights() {
        use blam_sim::objects::object_placement::CreationOptions;
        let fires = |objects: &Halo3LevelObjects| -> usize {
            (0..objects.objects.len()).filter(|&i| objects.definition_of(i).is_some_and(|d| d.tag.path.contains("\\ambient\\") && d.tag.path.contains("fire"))).count()
        };
        let Some((objects, source)) = kit_objects_with(blam_tags::game::GameId::HaloReach, "levels\\solo\\m20\\m20", Some("zoneset_interior"), &CreationOptions::default()) else { return };
        let (lights, counts, inline) = reach_attached_lights(&objects, &source, None);
        println!("m20 zoneset_interior: {} fires; {}", fires(&objects), counts.summary());
        assert!(fires(&objects) >= 5, "the interior's fires are created");
        assert!(counts.effect_cheap >= 5, "the fires place cheap lights: {}", counts.effect_cheap);
        let cheap: Vec<_> = lights.iter().filter(|l| l.color.iter().any(|c| *c > 0.0) && l.frustum.is_none() && l.instance == u32::MAX && l.near_fading >= 0.0).collect();
        assert!(cheap.len() >= counts.effect_cheap);
        assert_eq!(lights.len(), counts.lit_scales.len() + counts.cheap + counts.effect_cheap + counts.effect_lights - inline.len(), "control: tag lights counted apart");
        assert!(lights.iter().all(|l| l.attenuation[0] > 0.0));

        let Some((courtyard, source)) = kit_objects(blam_tags::game::GameId::HaloReach, "levels\\firefight\\ff20_courtyard\\ff20_courtyard") else { return };
        let (_, counts, _) = reach_attached_lights(&courtyard, &source, None);
        println!("ff20_courtyard: {} fires; {}", fires(&courtyard), counts.summary());
        assert_eq!((fires(&courtyard), counts.effect_cheap), (0, 0), "control: ff20's BSPs hold none of the fires");
    }

    /// With `BLAM_TEST_HREK` (REACH-FX-AUDIT): cex_headlong's building fires
    /// (`flame30fps_direction`, a parallel effect whose one event makes the
    /// `Inline` `building_fire_small` light, `destroy light after` 0) light
    /// their places at rest: each is an inline light whose colour is the
    /// tag's at its age in seconds, none a screen light. Control: 30_settlement
    /// places no effect light.
    #[test]
    fn kit_headlong_fires_make_inline_effect_lights() {
        let Some((objects, source)) = kit_objects(blam_tags::game::GameId::HaloReach, "levels\\dlc\\cex_headlong\\cex_headlong") else { return };
        let (_, counts, inline) = reach_attached_lights(&objects, &source, None);
        println!("cex_headlong: {}; {} inline", counts.summary(), inline.len());
        assert!(!inline.is_empty(), "the fires light their places");
        assert!(inline.iter().all(|light| light.color.iter().any(|c| *c > 0.0) && light.far[1] > 0.0));
        let Some((objects, source)) = kit_objects(blam_tags::game::GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement") else { return };
        let (_, counts, inline) = reach_attached_lights(&objects, &source, None);
        assert_eq!((counts.effect_lights, inline.len()), (0, 0), "the control: no effect light part at rest");
    }

    /// With `BLAM_TEST_HREK` (REACH-FX-AUDIT): an effect's light reads its age
    /// over `destroy light after` and is gone once that passes
    /// (`light_update_state`, `light_expired`): the destroyed warthog's
    /// `body_destroyed` (20 s) shines at 5 s and is gone at 25 s. Control:
    /// the same light with no lifetime (headlong's `building_fire_small`,
    /// 0) still shines at 25 s.
    #[test]
    fn kit_effect_lights_expire_after_their_lifetime() {
        use blam_sim::objects::object_markers::MarkerFrame;
        use blam_sim::objects::object_lights_reach::ReachLight;
        let Some(root) = crate::app::model_preview::harness::kit::kit_root(blam_tags::game::GameId::HaloReach) else { return };
        let source = crate::app::model_preview::harness::kit::kit_source_at(&root, blam_tags::game::GameId::HaloReach);
        let reader = TagReader::new(&source);
        let place = MarkerFrame { axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], position: [0.0; 3], node: 0, bind: None };
        let warthog = ReachLight::effect_light(&reader, "objects\\vehicles\\human\\warthog\\fx\\destruction\\body_destroyed", &place).expect("the light reads");
        assert_eq!(warthog.destroy_after(), 20.0);
        assert!(warthog.lit_effect(None, 5.0).is_some(), "alive at 5 s");
        assert!(warthog.lit_effect(None, 25.0).is_none(), "expired at 25 s");
        let fire = ReachLight::effect_light(&reader, "levels\\dlc\\cex_headlong\\fx\\building_fire_small", &place).expect("the light reads");
        assert_eq!(fire.destroy_after(), 0.0);
        assert!(fire.lit_effect(None, 25.0).is_some(), "the control: no lifetime, still alive");
    }
}
