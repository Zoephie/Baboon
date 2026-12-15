//! Tests of `crate::app::model_preview::ce::lights::light` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use crate::app::model_preview::common::color::{rgb_colors_interpolate, RgbInterpolation};
#[allow(unused_imports)]
use crate::app::model_preview::common::fields::{
    elements, function_slot_of, has_flag, has_flag_in_any,
};
#[allow(unused_imports)]
use crate::app::model_preview::common::flares::{FlareSprite, OcclusionOffset};
#[allow(unused_imports)]
use crate::app::model_preview::common::image::Image;
#[allow(unused_imports)]
use crate::app::model_preview::common::view::{ViewFrame, posed_on};
#[allow(unused_imports)]
use crate::app::model_preview::ce::shaders::periodic_evaluate;
#[allow(unused_imports)]
use crate::app::model_preview::ce::transition::transition_evaluate;
#[allow(unused_imports)]
use crate::app::model_preview::common::fields::argb;
#[allow(unused_imports)]
use crate::app::model_preview::common::math::{UNSET, cross, dot, lerp};
#[allow(unused_imports)]
use crate::app::model_preview::ce::lights::light::*;
#[allow(unused_imports)]
use crate::app::model_preview::ce::lights::flare::*;
#[allow(unused_imports)]
use crate::app::model_preview::ce::lights::point::*;
#[allow(unused_imports)]
use crate::app::model_preview::ce::lights::effect::*;
#[allow(unused_imports)]
use crate::app::model_preview::common::attached::attachments_of;
#[allow(unused_imports)]
use blam_tags::TagFile;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use crate::app::model_preview::ce::markers::{CeFound, CeMarker, CeObjectMarkers};
#[allow(unused_imports)]
use crate::app::model_preview::ce::lights::flare::{BrightnessScale, CeFlare, CoronaRotation};
#[allow(unused_imports)]
use crate::app::model_preview::ce::options::{CeOption, PeriodicFunction};
#[allow(unused_imports)]
use crate::app::model_preview::ce::lights::point::read_light_tag;
#[allow(unused_imports)]
use std::sync::Arc;

use crate::app::model_preview::{state::ModelRegionSelection, data::RenderModelPreviewMarker};
#[allow(unused_imports)]
use crate::app::model_preview::ce::lights::light::*;
use std::collections::HashMap;

fn markers(names: &[(&str, f32)]) -> CeObjectMarkers {
    let markers: Vec<_> = names
        .iter()
        .map(|(name, x)| RenderModelPreviewMarker {
            name: (*name).to_owned(),
            position: [*x, 0.0, 0.0],
            axes: CeMarker::ORIGIN.axes,
            ..Default::default()
        })
        .collect();
    let picks: HashMap<String, ModelRegionSelection> = HashMap::new();
    CeObjectMarkers::of_markers(&markers, &[], &picks, CeMarker::ORIGIN)
}

fn placed(found: &CeFound, dynamic: bool, flare: bool) -> Vec<(f32, bool, bool)> {
    light_placements(found, dynamic, flare)
        .into_iter()
        .map(|(at, dynamic, flare)| (at.position[0], dynamic, flare))
        .collect()
}

/// One light per attachment, at the first marker; a flare at each.
#[test]
fn a_light_on_a_repeated_marker_lights_once_and_flares_at_each() {
    let found = markers(&[("lamp", 1.0), ("lamp", 2.0)]).get("lamp", 8);
    assert_eq!(
        placed(&found, true, true),
        [(1.0, true, true), (2.0, false, true)]
    );
}

/// A marker not found: the light at the origin, no flare at all.
#[test]
fn a_light_whose_marker_is_missing_lights_the_origin_without_a_flare() {
    let found = markers(&[("lamp", 1.0)]).get("gone", 8);
    assert_eq!(placed(&found, true, true), [(0.0, true, false)]);
    assert!(
        placed(&found, false, true).is_empty(),
        "a flare alone draws nothing"
    );
    let unnamed = markers(&[]).get("", 8);
    assert_eq!(
        placed(&unnamed, false, true),
        [(0.0, false, true)],
        "no name is the origin, found"
    );
}
