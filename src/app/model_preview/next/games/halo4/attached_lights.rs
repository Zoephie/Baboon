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

use crate::app::model_preview::h4::lights::{H4LitLight, read_h4_lights};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::effects::scenery::object_group_tag;
use crate::app::model_preview::next::games::halo3::lights::OBJECT_FUNCTION_TIME;
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use crate::app::model_preview::next::games::reach::attached_lights::{AttachedLightCounts, attachment_markers, world_frame};
use crate::core::source::TagSource;

/// Every attached light of `objects` that shines at rest (module doc).
pub(in crate::app::model_preview) fn h4_attached_lights(objects: &Halo3LevelObjects, source: &TagSource) -> (Vec<H4LitLight>, AttachedLightCounts) {
    let reader = TagReader::new(source);
    let mut counts = AttachedLightCounts::default();
    let mut out = Vec::new();
    for (index, object) in objects.objects.iter().enumerate() {
        let Some(definition) = objects.definition_of(index) else { continue };
        let Some(group) = object_group_tag(&definition.tag.group) else { continue };
        let Ok(tag) = reader.load(&definition.tag.path, &definition.tag.group, group) else { continue };
        counts.objects += 1;
        let markers = attachment_markers(objects, index, &tag);
        let loose_weapon = object.kind == ObjectType::Weapon && object.parent.is_none();
        let (lights, cheap) = read_h4_lights(&reader, &tag, 0, &markers, world_frame, loose_weapon);
        for light in lights {
            counts.placed += 1;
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
    (out, counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::games::reach::attached_lights::tests::kit_objects;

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
        let (lights, counts) = h4_attached_lights(&objects, &source);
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
        let (lights, counts) = h4_attached_lights(&marked, &source);
        println!("with the marker: {}; lit {:?}; dark {:?}", counts.summary(), counts.lit_scales, counts.dark_scales);
        let unscaled = counts.dark_scales.iter().filter(|s| s.is_empty()).count() + counts.lit_scales.iter().filter(|s| s.is_empty()).count();
        assert_eq!(unscaled, cannons.len(), "the control: each cannon's grav-lift light is made at a marker it has");
        assert_eq!(counts.placed, placed_without + cannons.len(), "the control adds exactly the cannons' lights");
        assert_eq!(lights.len(), counts.lit_scales.len());
        assert!(lights.iter().all(|l| l.end > 0.0 && l.color.iter().any(|c| c.abs() > 0.0)));
    }
}
