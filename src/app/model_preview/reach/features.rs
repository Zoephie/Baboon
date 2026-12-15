//! Which of the preview's features are Reach's own, by the path the load gate names, and how each
//! moves and what it reads.

use crate::app::model_preview::common::features::{attached_feature, features};

features!(super::ReachFeatures {
    lights => "reach.lights",
    cheap_lights => "reach.cheap_lights";
    skip light_passes, shield, camo, shadow_caster, screen_noise
});

attached_feature!(blam_sim::objects::object_lights_reach::ReachLight, moves: |at| at.animates(), inputs: |at| at.inputs().collect());

attached_feature!(blam_sim::objects::object_lights_reach::CheapLight, moves: |at| at.animates(), inputs: |at| at.inputs().collect());
