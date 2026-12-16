// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::math::color_math::rgb_colors_interpolate;
#[allow(unused_imports)]
use blam_sim::math::color_math::RgbInterpolation;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::function_slot_of;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag_in_any;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::FlareSprite;
#[allow(unused_imports)]
use blam_sim::effects::lens_flares::OcclusionOffset;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::render::render_view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use blam_sim::math::periodic_functions_halo1::periodic_evaluate;
#[allow(unused_imports)]
use blam_sim::math::function_definitions_halo1::transition_evaluate;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::argb;
#[allow(unused_imports)]
use blam_sim::math::real_math::UNSET;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::lerp;
#[allow(unused_imports)]
use blam_sim::objects::lights_halo1::light::*;
#[allow(unused_imports)]
use blam_sim::objects::lights_halo1::flare::*;
#[allow(unused_imports)]
use blam_sim::objects::lights_halo1::point::*;
#[allow(unused_imports)]
use blam_sim::objects::lights_halo1::effect::*;

use blam_sim::objects::object_functions::object_functions_halo1::mark_outputs_read;
use blam_sim::tag_files::tag_options_halo1::PeriodicFunction;
use blam_sim::tag_files::tag_options_halo1::TransitionFunction;
use std::sync::Arc;

/// With `BLAM_TEST_HCEEK`: the Warthog's chaingun has no model, so it stays
/// hidden. Its animations hold it by a `gun` marker the Warthog lacks, so
/// `object_attach_to_marker` hangs it at the Warthog's origin. It still
/// fires, `weapon_effect_new` plays its firing on the Warthog (object 0), and
/// its muzzle flash lights at its own origin, where it hangs: its own
/// `primary trigger` finds nothing, and `light_reconnect_to_map` reads the
/// first slot.
#[test]
fn a_hidden_gun_lights_where_it_is_held_and_fires_on_its_vehicle() {
    use crate::app::model_preview::harness::kit::{kit_preview, kit_root};
    use crate::core::game::GameId;
    let Some(root) = kit_root(GameId::HaloCe) else {
        return;
    };
    let data = kit_preview(
        &root,
        GameId::HaloCe,
        "vehicles\\warthog\\warthog",
        "vehicle",
        *b"vehi",
    );
    let ce = &data.model.ce;
    let gun = ce
        .firing
        .iter()
        .find(|weapon| weapon.object == 1)
        .expect("the hidden gun's triggers are read");
    let mut shots = blam_sim::items::weapons_halo1::CeShots::new();
    let shot = shots
        .entry((data.geometry_id, 1))
        .or_default()
        .fire(gun, 0, 1.0, 10.0)
        .expect("its firing effect is found");
    assert_eq!(ce.effects[shot].object, 0, "played on the Warthog");
    assert!(
        !data
            .model
            .markers
            .iter()
            .any(|marker| marker.name == "gun"),
        "the hand marker is missing, so the gun hangs at the origin"
    );
    let flash: Vec<&CeLight> = ce.lights.iter().filter(|light| light.object == 1).collect();
    assert_eq!(flash.len(), 1, "the muzzle flash, once");
    assert_eq!((flash[0].position, flash[0].node), ([0.0; 3], 0));
}
