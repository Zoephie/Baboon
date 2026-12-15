//! Which of the preview's features are Halo 3's and ODST's own, by the path the load gate names,
//! and how each moves and what it reads.

use crate::app::model_preview::common::features::{Feature, attached_feature, features};

features!(super::H3Features {
    lights => "h3.lights",
    leaves => "h3.leaves";
    skip shield, object_shields, vision, motion_blur, vision_class, vertex_colors, vertex_color_batches
});

attached_feature!(blam_sim::objects::object_lights_halo3::H3Light, moves: |at| at.animates(), inputs: |at| at.inputs().collect());

impl Feature for blam_sim::effects::leaves_halo3::H3LeavesAt {
    const SPRITE: bool = true;

    fn moves(&self) -> bool {
        true
    }
}
