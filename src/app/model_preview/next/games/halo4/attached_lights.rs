//! The `light`s a Halo 4 level's objects attach, as screen-space lights
//! beside the `stli` Dynamic ones ([`super::lights`]).
//!
//! `attachments_new` (the 360's 0x84A4DC88) gives every created object its
//! attached lights, one per marker of the attachment's name
//! (`light_new_attached` 0x84AC4B50), and `attachments_update` (0x84A4E458,
//! run at once) keeps a light while its attachment is `force always on`,
//! its `primary scale` is unset, or `object_get_function_value` answers for
//! the scale, deleting the rest; `light_update_state` (0x84AC6788) scales
//! the intensity by the scale's value and `light_update_active_status`
//! (0x84AC6B28) leaves a dark light, and a loose weapon's that is not
//! `always on for weapon`, inactive. At rest a light shines exactly while
//! its scale is on; the scale's value is the object's at rest
//! ([`Halo3LevelObjects::function_values_at_rest`], Halo 4's exporters).
//!
//! Each is the GL preview's `H4Light::lit` at its marker in the world, at
//! the still's game time, drawn as an `H4ScreenLight` at its own technique
//! (`H4LitLight::technique`). Markers follow
//! `internal_object_get_markers_by_string_id` (Halo 4's as Reach's: a
//! missing name gives no marker, `root` or no name the root node;
//! `reach::attached_lights::world_markers`).
//!
//! `cheap_light`s (most Halo 4 vehicles' running lights) are
//! `H4CheapLight::lit`'s artistic diffuse points, drawn while their
//! attachment's scale is on, as the object view draws them.
//!
//! Not drawn: forward-drawn spots (`H4Light::lit` gives
//! none), and the camera distance fade (`ApplyThrottles`), which a static
//! light list cannot follow per view: each light is lit as seen from its
//! own place.

use blam_sim::objects::object_placement::ObjectType;

use blam_sim::objects::object_lights_halo4::H4Light;
use blam_sim::objects::object_lights_halo4::H4LitLight;
use blam_sim::objects::object_lights_halo4::read_h4_lights;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::effects::scenery::object_group_tag;
use crate::app::model_preview::next::games::halo3::device_animation::{DeviceAnimation, DeviceFunctions};
use crate::app::model_preview::next::games::halo3::lights::OBJECT_FUNCTION_TIME;
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use crate::app::model_preview::next::games::reach::attached_lights::{AttachedLightCounts, attachment_markers, world_frame};
use crate::core::source::TagSource;

/// How a turning gear's attached light shines at a scene time (none: dark
/// then).
pub(in crate::app::model_preview) type H4Relight = std::sync::Arc<dyn Fn(f32) -> Option<H4LitLight> + Send + Sync>;

/// An attached light of a turning gear ([`h4_attached_lights`]): the light
/// at its scale's full value (what its pass is built from: whether it adds
/// or takes away) and how it shines on the clock.
pub(in crate::app::model_preview) struct H4TurningLight {
    pub built: H4LitLight,
    pub relight: H4Relight,
}

/// Every attached light of `objects` that shines at rest (module doc), and
/// apart from them every attached light of a turning gear (`turning`, by
/// object index: `halo3::device_animation::halo3_device_poses`), lit per
/// frame from the gear's function values at its position then: the game
/// updates its objects' attachments each tick (`attachments_update`, and
/// `light_update_state` scales the intensity by the scale's value each
/// update), so a light whose scale follows the gear's `position` shines
/// and dims as it turns. Its place stays the marker's at rest
/// `[not followed: the marker riding the turning node]`.
pub(in crate::app::model_preview) fn h4_attached_lights(
    objects: &Halo3LevelObjects,
    source: &TagSource,
    turning: &[Option<std::sync::Arc<DeviceAnimation>>],
) -> (Vec<H4LitLight>, Vec<H4TurningLight>, AttachedLightCounts) {
    let reader = TagReader::new(source);
    let mut counts = AttachedLightCounts::default();
    let mut out = Vec::new();
    let mut turning_out = Vec::new();
    for (index, object) in objects.objects.iter().enumerate() {
        let Some(definition) = objects.definition_of(index) else { continue };
        let Some(group) = object_group_tag(&definition.tag.group) else { continue };
        let Ok(tag) = reader.load(&definition.tag.path, &definition.tag.group, group) else { continue };
        counts.objects += 1;
        let markers = attachment_markers(objects, index, &tag);
        let loose_weapon = object.kind == ObjectType::Weapon && object.parent.is_none();
        let (lights, cheap) = read_h4_lights(&reader, &tag, 0, &markers, world_frame, loose_weapon);
        let gear = turning.get(index).cloned().flatten().zip(DeviceFunctions::of(objects, index));
        for light in lights {
            counts.placed += 1;
            if let Some((animation, device)) = &gear {
                if let Some(turning) = turning_light(&light, object.change_colors, std::sync::Arc::clone(animation), device.clone()) {
                    turning_out.push(turning);
                }
                continue;
            }
            let wanted: Vec<String> = light.inputs().filter(|n| !n.is_empty()).map(str::to_owned).collect();
            let values = objects.function_values_at_rest(index, &wanted, OBJECT_FUNCTION_TIME);
            // Lit from its own place, so no camera fade (module doc): the
            // marker the light sits on is the one whose place `lit` gives
            // back as the light's.
            let at_own_place = markers.iter().find_map(|marker| {
                light
                    .lit(Some(&values), &object.change_colors, None, OBJECT_FUNCTION_TIME, marker.position)
                    .filter(|lit| (0..3).all(|k| (lit.position[k] - marker.position[k]).abs() < 1e-4))
            });
            let scale = light.inputs().next().unwrap_or_default().to_owned();
            match at_own_place {
                Some(lit) => {
                    counts.shine(&scale);
                    out.push(lit);
                }
                None => counts.darken(&scale),
            }
        }
        // `render_object_attachments`' cheap lights (X360 0x82AD1AE8): drawn
        // while the scale (times the secondary) is on, at the still's time.
        for light in cheap {
            counts.placed += 1;
            let wanted: Vec<String> = light.inputs().filter(|n| !n.is_empty()).map(str::to_owned).collect();
            let values = objects.function_values_at_rest(index, &wanted, OBJECT_FUNCTION_TIME);
            let scale = light.inputs().next().unwrap_or_default().to_owned();
            match light.lit(Some(&values), &object.change_colors, None, OBJECT_FUNCTION_TIME) {
                Some(lit) => {
                    counts.shine(&scale);
                    out.push(lit);
                }
                None => counts.darken(&scale),
            }
        }
    }
    (out, turning_out, counts)
}

/// `light` of a turning gear lit on the clock: at scene time `t` from the
/// gear's values at its position then ([`DeviceFunctions::values_at`],
/// `H4Light::lit` at its own place), built from its light at its scale's
/// full value; none for a light that is dark even then.
fn turning_light(light: &H4Light, change_colors: [[f32; 3]; 4], animation: std::sync::Arc<DeviceAnimation>, device: DeviceFunctions) -> Option<H4TurningLight> {
    let eye = light.position;
    let scale = light.inputs().next().unwrap_or_default().to_owned();
    let mut full = device.values_at(0.0, OBJECT_FUNCTION_TIME);
    if !scale.is_empty() {
        full.insert(scale, 1.0);
    }
    let built = light.lit(Some(&full), &change_colors, None, OBJECT_FUNCTION_TIME, eye)?;
    let light = light.clone();
    let relight: H4Relight = std::sync::Arc::new(move |time: f32| {
        let values = device.values_at(animation.position_at(time), OBJECT_FUNCTION_TIME);
        light.lit(Some(&values), &change_colors, None, OBJECT_FUNCTION_TIME, eye)
    });
    Some(H4TurningLight { built, relight })
}

/// The cheap lights (`gldf` parts) every started effect of a Halo 4 level
/// draws at rest, each with its camera fades: `EffectsSubmitCheapParts` (X360
/// 0x82F0B0D8) walks every live effect each frame and, for each event whose
/// part is a `ligh`, `gldf` or `cpem`, calls `EffectsSubmitCheapAttachment`
/// (0x82F0A568); the `gldf` case, while the event lasts (`*(event + 0x18) >
/// 0`), values the light at its `function input` (the event's age over its
/// duration, or the effect's scale A / B) and adds one at every location
/// instance of the part (`effect_get_part_to_world`), faded from the camera
/// (`h4::lights::cheap_light_fade`). The effects are the objects' started
/// attachments (`attachments_update`: while the primary scale is unset or on;
/// an event effect waits on an event a level at rest never sends) and the
/// `structure_meta` flags' (`effects::spawned_flag_effects`, read on the
/// spawn's stand-in object at the flag, its scales A and B 1 as
/// `effect_creation_data_initialize` sets them). Not ported: the effect's
/// runtime flag 29, which skips its cheap lights and is not set at rest
/// `[inferred]`.
pub(in crate::app::model_preview) fn h4_effect_cheap_lights(
    objects: &Halo3LevelObjects,
    flags: &[&blam_sim::scenario::scenario_level_assembly_halo4::Halo4AttachedAtFlag],
    source: &TagSource,
    definitions: &std::path::Path,
) -> Vec<(H4LitLight, [f32; 3])> {
    let mut out = Vec::new();
    effect_hosts(objects, flags, source, definitions, &mut |reader, tag, markers, scale_of, to_world| {
        effect_cheap_parts(reader, tag, markers, scale_of, &mut |mut light, fades| {
            if let Some(to_world) = to_world {
                light.position = blam_sim::math::bounds::transform_point(to_world, light.position);
            }
            out.push((light, fades));
        });
    });
    out
}

/// The marker lights (`ligh` parts) every started effect of a Halo 4 level
/// draws at rest: `EffectsSubmitCheapAttachment`'s `ligh` case (X360
/// 0x82F0A568, MCC 0x14036B960), unless the effect's runtime flag 29 is set
/// (not set at rest `[inferred]`, as the cheap lights), while the event
/// lasts, one per location instance of the part at its part-to-world frame
/// ([`crate::app::model_preview::h4::lights::H4MarkerLight::lit_at`] at the
/// still's game time). The effects are [`h4_effect_cheap_lights`]'.
pub(in crate::app::model_preview) fn h4_effect_marker_lights(
    objects: &Halo3LevelObjects,
    flags: &[&blam_sim::scenario::scenario_level_assembly_halo4::Halo4AttachedAtFlag],
    source: &TagSource,
    definitions: &std::path::Path,
) -> Vec<H4LitLight> {
    use blam_sim::math::bounds::transform_point;
    use blam_sim::math::bounds::transform_vector;
    let mut out = Vec::new();
    effect_hosts(objects, flags, source, definitions, &mut |reader, tag, markers, scale_of, to_world| {
        effect_parts_lasting(reader, tag, markers, scale_of, *b"ligh", &mut |part, _, place| {
            let Some(light) = blam_sim::objects::object_lights_halo4::read_marker_light(reader, &part.path) else { return };
            let (mut position, mut forward, mut up) = (place.position, place.axes[0], place.axes[2]);
            if let Some(to_world) = to_world {
                position = transform_point(to_world, position);
                forward = transform_vector(to_world, forward);
                up = transform_vector(to_world, up);
            }
            out.extend(light.lit_at(OBJECT_FUNCTION_TIME, position, forward, up));
        });
    });
    out
}

/// The hosts of a level's started effects at rest: each object's started
/// attachments (`attachments_update`: while the primary scale is unset or
/// on), and each `structure_meta` flag's effect on its spawn's stand-in
/// object at the flag. `visit` takes the host's tag, its effect markers,
/// its function values at rest (an attachment's scales; the flag effect's
/// scales A and B, 1 as `effect_creation_data_initialize` sets them), and
/// a flag's frame (objects' markers are in the world already).
#[allow(clippy::type_complexity)]
pub(in crate::app::model_preview) fn effect_hosts(
    objects: &Halo3LevelObjects,
    flags: &[&blam_sim::scenario::scenario_level_assembly_halo4::Halo4AttachedAtFlag],
    source: &TagSource,
    definitions: &std::path::Path,
    visit: &mut dyn FnMut(&TagReader, &blam_tags::TagFile, &[blam_sim::models::render_model_markers::RenderModelPreviewMarker], &dyn Fn(&str) -> f32, Option<&[f32; 12]>),
) {
    use blam_sim::objects::object_functions::object_value;
    use crate::app::model_preview::next::games::reach::attached_lights::effect_markers;
    let reader = TagReader::new(source);
    for index in 0..objects.objects.len() {
        let Some(definition) = objects.definition_of(index) else { continue };
        let Some(group) = object_group_tag(&definition.tag.group) else { continue };
        let Ok(tag) = reader.load(&definition.tag.path, &definition.tag.group, group) else { continue };
        let markers = effect_markers(objects, index, &tag, &reader);
        let scale_of = |name: &str| {
            if name.is_empty() {
                return 1.0;
            }
            let values = objects.function_values_at_rest(index, &[name.to_owned()], OBJECT_FUNCTION_TIME);
            object_value(Some(&values), name)
        };
        visit(&reader, &tag, &markers, &scale_of, None);
    }
    for flag in flags {
        let path = flag.tag.path.as_str();
        let Ok(object) = crate::app::model_preview::next::effects::weather::stand_in_object(definitions, crate::app::model_preview::next::games::halo4::engine_game(reader.source.game()), path) else { continue };
        let Ok(effect) = reader.load(path, "effect", *b"effe") else { continue };
        let names: Vec<String> = std::iter::once(String::new())
            .chain(blam_sim::tag_files::tag_fields::elements(effect.root(), "locations").into_iter().map(|location| blam_sim::effects::effects::marker_name(location, "marker name")))
            .collect();
        let markers = super::effects::flag_markers(&names);
        let to_world = super::effects::flag_transform(flag.position, flag.facing);
        let scale_of = |_: &str| 1.0;
        visit(&reader, &object, &markers, &scale_of, Some(&to_world));
    }
}

/// [`h4_effect_cheap_lights`] for one object (or a flag's stand-in) `tag`
/// whose effect locations are among `markers`, `scale_of` its function
/// values at rest (an attachment's primary scale; the effect's scales A and
/// B): `found` takes each lit light (placed among `markers`) and its fades.
fn effect_cheap_parts(
    reader: &TagReader,
    tag: &blam_tags::TagFile,
    markers: &[blam_sim::models::render_model_markers::RenderModelPreviewMarker],
    scale_of: &dyn Fn(&str) -> f32,
    found: &mut dyn FnMut(H4LitLight, [f32; 3]),
) {
    effect_parts_lasting(reader, tag, markers, scale_of, *b"gldf", &mut |part, age, place| {
        let Some(light) = blam_sim::objects::object_lights_halo4::read_cheap_light(reader, &part.path) else { return };
        // `function input`: the age, else the effect's scale A or B (an
        // attachment's primary and secondary scale; 1 at a flag).
        let input = if light.reads_age() { age } else { scale_of(&part.effect.scale_by) };
        if let Some(lit) = light.lit_at(input, place.position) {
            found(lit, light.fades);
        }
    });
}

/// `EffectsSubmitCheapAttachment`'s walk for parts of `group`: each started
/// effect's part (not a one-shot) whose scale is on, while its event runs at
/// the still (its `*(event + 0x18) > 0` always holds once baked), at every location
/// instance (`effect_get_part_to_world`): `found` takes the part, its
/// event's age and its frame (placed among `markers`).
pub(in crate::app::model_preview) fn effect_parts_lasting(
    reader: &TagReader,
    tag: &blam_tags::TagFile,
    markers: &[blam_sim::models::render_model_markers::RenderModelPreviewMarker],
    scale_of: &dyn Fn(&str) -> f32,
    group: [u8; 4],
    found: &mut dyn FnMut(&blam_sim::effects::effects::EffectPart<'_>, f32, &blam_sim::objects::object_markers::MarkerFrame),
) {
    use blam_sim::effects::effects::part_frame;
    use blam_sim::effects::effects::read_part_placement;
    use crate::app::model_preview::next::games::reach::attached_lights::world_frame;
    let wanted = u32::from_be_bytes(group);
    blam_sim::effects::effects::for_each_attached_part(reader, tag, |part| {
        if part.group != wanted || part.effect.once {
            return;
        }
        if !part.effect.scale_by.is_empty() && scale_of(&part.effect.scale_by) <= 0.0 {
            return;
        }
        // The event runs at the still. Its duration (`event + 0x18`) is past
        // 0: the effect postprocess (MCC 0x1403AF650) bakes an event of no
        // duration to a tick (`bakes_event_durations`), which `age` sees at 0.
        let Some(age) = part.times.age(part.event, OBJECT_FUNCTION_TIME) else { return };
        let (offset, yaw, pitch) = read_part_placement(part.part);
        for marker in part.effect.locations(markers, &part.marker, &world_frame) {
            let (place, node) = world_frame(&marker);
            let (place, _, _) = part.placed(place, node);
            let place = part_frame(&place, offset, yaw, pitch);
            found(&part, age, &place);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::games::reach::attached_lights::tests::kit_objects;

    /// With the Halo 4 kit: m80_ar_machine is a gear whose `light_a`
    /// imports `position` and scales its `fx_light_a` light. Turning (a full
    /// turn in 10 s), the light it makes shines differently over the turn;
    /// the control: the same gear standing still (velocity 0) shines the
    /// same at every time.
    #[test]
    fn a_turning_gears_attached_light_follows_its_position() {
        use blam_sim::objects::object_functions::DeviceRestValues;
        use blam_sim::objects::object_functions::halo3_rest_inputs;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use blam_sim::tag_files::TagRef;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let path = "environments\\solo\\m80_delta\\device_machines\\m80_ar_machine\\m80_ar_machine";
        let file = tags.join(format!("{}.device_machine", path.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo4, &definitions);
        let tag = TagRef { group: "device_machine".to_owned(), path: path.to_owned() };
        let mut warnings = Vec::new();
        let (definition, model) = crate::app::model_preview::next::games::halo3::objects::halo3_object_definition(&mut provider, &tag, &mut warnings).expect("reads");
        let model = model.expect("a model");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo4);
        let reader = TagReader::new(&source);
        let machine = reader.load(path, "device_machine", *b"mach").expect("loads");
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let marker = blam_sim::models::render_model_markers::RenderModelPreviewMarker {
            name: "fx_light_a".to_owned(),
            node_index: 0,
            position: [1.0, 2.0, 3.0],
            axes: identity,
            scale: 1.0,
            only_under: None,
        };
        let (lights, _) = read_h4_lights(&reader, &machine, 0, &[marker], crate::app::model_preview::next::games::reach::attached_lights::world_frame, false);
        let light = lights.iter().find(|l| l.scale_by == "light_a").expect("the `light_a` light");
        let inputs = halo3_rest_inputs(0, None, Some(DeviceRestValues { position: 0.0, power: 1.0 }));
        let device = DeviceFunctions::new(definition.functions, inputs, 1.0, 0);
        let colors = |velocity: f32| {
            let animation = std::sync::Arc::new(DeviceAnimation::new(&model.nodes, &[], &[Vec::new()], 0.0, velocity));
            let turning = turning_light(light, [[1.0; 3]; 4], animation, device.clone()).expect("lit at its scale's full value");
            (0..20).map(|k| (turning.relight)(k as f32 * 0.5).map(|lit| lit.color)).collect::<Vec<_>>()
        };
        let turning = colors(0.1);
        println!("m80_ar_machine light_a over a turn: {turning:?}");
        assert!(turning.iter().any(|c| *c != turning[0]), "the light changes as the gear turns: {turning:?}");
        let still = colors(0.0);
        assert!(still.iter().all(|c| *c == still[0]), "control: standing still it stays as it is");
    }

    /// Halo 4 ca_blood_crash: each storm warthog makes its variant's
    /// children (gun and nav point); every light and cheap light on
    /// `driver_seat_power` (headlight beam, dashboard, the ghosts' antigrav
    /// glow) stays dark parked, as does the force-always-on damaged
    /// dashboard (its scale is off: undamaged). The map's one unscaled
    /// light, the outside cannons' grav-lift `light`, sits on `fx_gravlift`,
    /// a marker their render model lacks: Halo 4's
    /// `internal_object_get_markers_by_string_id` gives no marker, so no
    /// light is made (Halo 3's root fallback would place it). The control
    /// gives the cannons that marker: the light is then placed, one per
    /// cannon, and stays dark (its definition's colour is black, so
    /// `light_color_too_dark` drops it).
    #[test]
    fn blood_crash_vehicles_carry_their_turrets_and_rest_dark() {
        let Some((objects, source)) = kit_objects(blam_tags::game::GameId::Halo4, "levels\\multi\\ca_blood_crash\\ca_blood_crash") else { return };
        let path_of = |i: usize| objects.definition_of(i).map(|d| d.tag.path.to_ascii_lowercase()).unwrap_or_default();
        let hogs: Vec<usize> = (0..objects.objects.len()).filter(|&i| path_of(i) == "objects\\vehicles\\human\\storm_warthog\\storm_warthog").collect();
        println!(
            "ca_blood_crash: {} objects, {} warthogs, {} variant children: {:?}",
            objects.objects.len(),
            hogs.len(),
            objects.variant_children.len(),
            objects.variant_children.iter().map(|c| path_of(c.object as usize)).collect::<Vec<_>>()
        );
        assert!(!hogs.is_empty(), "ca_blood_crash places storm warthogs");
        for &hog in &hogs {
            let parent = &objects.objects[hog];
            let wants = objects.definition_of(hog).map_or(0, |d| d.variant_children(&parent.variant).len());
            let made = objects.variant_children.iter().filter(|c| c.parent as usize == hog).count();
            assert!(wants >= 2, "a storm warthog's variant lists its gun and nav point (variant {:?})", parent.variant);
            assert_eq!(made, wants, "warthog {hog}");
        }
        let (lights, _, counts) = h4_attached_lights(&objects, &source, &[]);
        println!("ca_blood_crash attached lights: {}; lit {:?}; dark {:?}", counts.summary(), counts.lit_scales, counts.dark_scales);
        assert!(counts.dark_scales.iter().any(|s| s == "driver_seat_power"), "parked vehicles' driver lights are placed, and dark");
        for off in ["driver_seat_power", "dam_dash_light", "brakelights", "illumination"] {
            assert!(!counts.lit_scales.iter().any(|s| s == off), "{off} is off at rest: {:?}", counts.lit_scales);
        }
        assert!(counts.lit_scales.is_empty(), "nothing shines parked: {:?}", counts.lit_scales);
        assert!(!counts.dark_scales.iter().any(String::is_empty), "the cannons' unscaled light is not placed at a marker they lack");
        assert!(lights.is_empty());
        // The control: the cannons with an `fx_gravlift` marker (at `up`'s
        // place) make their light, unscaled, one per cannon.
        let placed_without = counts.placed;
        let cannons: Vec<u32> = (0..objects.objects.len())
            .filter(|&i| path_of(i) == "objects\\ca\\levels\\ca_crash\\outsidecannon\\outsidecannon")
            .filter_map(|i| objects.objects[i].model)
            .collect();
        assert!(!cannons.is_empty(), "ca_blood_crash places the outside cannons");
        let mut marked = objects;
        for &model in &cannons {
            let model = &mut marked.models[model as usize];
            if model.markers.iter().any(|m| m.group.eq_ignore_ascii_case("fx_gravlift")) {
                continue;
            }
            let up = model.markers.iter().find(|m| m.group.eq_ignore_ascii_case("up")).cloned().expect("the cannon's `up` marker");
            model.markers.push(crate::app::model_preview::next::games::halo3::objects::ModelMarker { group: "fx_gravlift".to_owned(), ..up });
        }
        let (lights, _, counts) = h4_attached_lights(&marked, &source, &[]);
        println!("with the marker: {}; lit {:?}; dark {:?}", counts.summary(), counts.lit_scales, counts.dark_scales);
        let unscaled = counts.dark_scales.iter().filter(|s| s.is_empty()).count() + counts.lit_scales.iter().filter(|s| s.is_empty()).count();
        assert_eq!(unscaled, cannons.len(), "the control: each cannon's grav-lift light is made at a marker it has");
        assert_eq!(counts.placed, placed_without + cannons.len(), "the control adds exactly the cannons' lights");
        assert_eq!(lights.len(), counts.lit_scales.len());
        assert!(lights.iter().all(|l| l.end > 0.0 && l.color.iter().any(|c| c.abs() > 0.0)));
    }

    /// With the Halo 4 kit: ca_warhouse's grav lift effect (a
    /// `structure_meta` flag's) adds its `gldf` cheap light at the flag
    /// (`EffectsSubmitCheapAttachment` at the event's age), lit and carrying
    /// its tag's camera fades; the flag's frame moves it with the flag. The
    /// controls: the valhalla launch pad effect (particles only) adds none,
    /// and no flag and no object adds none.
    #[test]
    fn warhouse_grav_lift_effect_adds_its_cheap_light() {
        use blam_sim::scenario::scenario_level_assembly_halo4::Halo4AttachedAtFlag;
        use blam_sim::tag_files::TagRef;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::Halo4) else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let objects = Halo3LevelObjects::default();
        let flag = |path: &str, position: [f32; 3]| Halo4AttachedAtFlag { bsp: 0, position, facing: [0.0; 3], tag: TagRef { group: "effect".to_owned(), path: path.to_owned() } };
        let lift = flag("levels\\multi\\ca_warhouse\\fx\\ca_gravlift_warhouse_01a", [10.0, 20.0, 3.0]);
        let lights = h4_effect_cheap_lights(&objects, &[&lift], &source, &definitions);
        println!("grav lift cheap lights: {lights:?}");
        assert!(!lights.is_empty(), "the grav lift's cheap light is not added");
        for (light, _) in &lights {
            assert!(light.color.iter().any(|c| *c > 0.0) && light.end > 0.0, "{light:?}");
            assert!((0..3).map(|k| (light.position[k] - lift.position[k]).powi(2)).sum::<f32>().sqrt() < 10.0, "far from its flag: {:?}", light.position);
        }
        let moved = flag(&lift.tag.path, [110.0, 20.0, 3.0]);
        let there = h4_effect_cheap_lights(&objects, &[&moved], &source, &definitions);
        assert_eq!(there.len(), lights.len());
        assert!((there[0].0.position[0] - lights[0].0.position[0] - 100.0).abs() < 1e-3, "the light follows its flag");
        let pad = flag("levels\\firefight\\ff92_valhalla\\fx\\energy\\valhalla_launchpad_energy_rt", [0.0; 3]);
        assert!(h4_effect_cheap_lights(&objects, &[&pad], &source, &definitions).is_empty(), "the control: a particles-only effect adds none");
        assert!(h4_effect_cheap_lights(&objects, &[], &source, &definitions).is_empty(), "the control: nothing started, nothing lit");
    }

    /// With the Halo 4 kit: ca_warhouse's burner effect (a `structure_meta`
    /// flag's) adds its `ligh` marker light at the flag
    /// (`EffectsSubmitCheapAttachment`'s `ligh` case, MCC 0x14036B960), lit;
    /// moving the flag moves the light, and turning the flag a quarter turn
    /// about up turns the light's forward with it. The controls: the grav
    /// lift effect (a cheap light, no `ligh`) adds no marker light, and no
    /// flag adds none.
    #[test]
    fn warhouse_burner_effect_adds_its_marker_light() {
        use blam_sim::scenario::scenario_level_assembly_halo4::Halo4AttachedAtFlag;
        use blam_sim::tag_files::TagRef;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::Halo4) else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let objects = Halo3LevelObjects::default();
        let flag = |path: &str, position: [f32; 3], facing: [f32; 3]| Halo4AttachedAtFlag { bsp: 0, position, facing, tag: TagRef { group: "effect".to_owned(), path: path.to_owned() } };
        let burner = flag("levels\\multi\\ca_warhouse\\fx\\ca_burner_01a", [10.0, 20.0, 3.0], [0.0; 3]);
        let lights = h4_effect_marker_lights(&objects, &[&burner], &source, &definitions);
        println!("burner marker lights: {lights:?}");
        assert!(!lights.is_empty(), "the burner's marker light is not added");
        for light in &lights {
            assert!(light.color.iter().any(|c| *c > 0.0) && light.end > 0.0, "{light:?}");
            assert!((0..3).map(|k| (light.position[k] - burner.position[k]).powi(2)).sum::<f32>().sqrt() < 10.0, "far from its flag: {:?}", light.position);
        }
        let moved = flag(&burner.tag.path, [110.0, 20.0, 3.0], [0.0; 3]);
        let there = h4_effect_marker_lights(&objects, &[&moved], &source, &definitions);
        assert_eq!(there.len(), lights.len());
        assert!((there[0].position[0] - lights[0].position[0] - 100.0).abs() < 1e-3, "the light follows its flag");
        let turned = flag(&burner.tag.path, burner.position, [std::f32::consts::FRAC_PI_2, 0.0, 0.0]);
        let turned = h4_effect_marker_lights(&objects, &[&turned], &source, &definitions);
        // The part's own forward: the unturned flag's columns undone.
        let unturned = super::super::effects::flag_transform(burner.position, [0.0; 3]);
        let local: [f32; 3] = std::array::from_fn(|c| (0..3).map(|i| unturned[3 * c + i] * lights[0].forward[i]).sum());
        let to_world = super::super::effects::flag_transform(burner.position, [std::f32::consts::FRAC_PI_2, 0.0, 0.0]);
        let expected = blam_sim::math::bounds::transform_vector(&to_world, local);
        assert!((0..3).any(|k| (expected[k] - lights[0].forward[k]).abs() > 1e-2), "the control: the quarter turn moves this forward");
        assert!((0..3).all(|k| (turned[0].forward[k] - expected[k]).abs() < 1e-3), "the light turns with its flag: {:?} vs {expected:?}", turned[0].forward);
        let lift = flag("levels\\multi\\ca_warhouse\\fx\\ca_gravlift_warhouse_01a", [0.0; 3], [0.0; 3]);
        assert!(h4_effect_marker_lights(&objects, &[&lift], &source, &definitions).is_empty(), "the control: a cheap light is not a marker light");
        assert!(h4_effect_marker_lights(&objects, &[], &source, &definitions).is_empty(), "the control: nothing started, nothing lit");
    }
}
