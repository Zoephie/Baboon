//! Host-side HUD-layout helpers: the preview's own drop-anchor list, and thin
//! adapters over the engine's `chud_layout` that hand back `[f32; 2]` /
//! `[f32; 4]` so the preview's picking, dragging and drawing can stay in
//! plain arrays.
//!
//! The layout itself lives in the engine
//! (`blam_sim::interface::chud::chud_layout`); this module forwards to it and
//! converts its `RealPoint2d` / `RealVector2d` / `RealRectangle2d` results.
//!
//! TODO(engine-move): `snap_anchors` and [`SNAP_ANCHORS`] are the preview's
//! own list of anchors a drag may be dropped on and have no engine
//! counterpart, so they stay here.

use blam_sim::interface::chud::chud_definitions::{Collection, Placement, ScreenMode};
use blam_sim::interface::chud::chud_globals_definitions::Curvature;

pub(crate) use blam_sim::interface::chud::chud_layout::{
    Affine, Extent, GameStates, Motion, Pose, Values, ELITE, SHOW_EVERY_WIDGET, boot_length, default_states, is_count,
    layer_states, missing, most_of, placement_for, shows, still_moving, tilt_of, widget_transform,
};

/// Where the screen's anchor `anchor` lands, in virtual pixels.
pub(crate) fn anchor_point(anchor: &str, curvature: &Curvature) -> [f32; 2] {
    blam_sim::interface::chud::chud_layout::anchor_point(anchor, curvature).to_array()
}

/// Where a widget group's point lands, when it places its widgets.
pub(crate) fn group_point(collection: &Collection, mode: ScreenMode, curvature: &Curvature) -> Option<[f32; 2]> {
    blam_sim::interface::chud::chud_layout::group_point(collection, mode, curvature).map(|point| point.to_array())
}

/// A placement's scale, an axis of 0 standing for 1.
pub(crate) fn scale_of(placement: &Placement) -> [f32; 2] {
    blam_sim::interface::chud::chud_layout::scale_of(placement).to_array()
}

/// The safe area the HUD fills in a `window` (width, height) picture: its
/// left, top, width and height, in the picture's pixels.
pub(crate) fn safe_area(window: [f32; 2], curvature: &Curvature) -> [f32; 4] {
    let area = blam_sim::interface::chud::chud_layout::safe_area(window.into(), curvature);
    [area.x0, area.y0, area.x1 - area.x0, area.y1 - area.y0]
}

/// The screen anchors, in the `chud_anchor_type_enum` order the preview
/// places them. Only Reach draws the motion sensor.
pub(crate) const SNAP_ANCHORS: [&str; 9] = [
    "top left",
    "top center",
    "top right",
    "center",
    "bottom left",
    "bottom center",
    "bottom right",
    "crosshair",
    "motion sensor",
];

/// The anchors a widget can be dropped on in `game`: its
/// `chud_anchor_type_enum`'s, of those the preview places. Only Reach's
/// has the motion sensor.
pub(crate) fn snap_anchors(game: Option<crate::core::game::GameId>) -> &'static [&'static str] {
    if game == Some(crate::core::game::GameId::HaloReach) { &SNAP_ANCHORS } else { &SNAP_ANCHORS[..8] }
}
