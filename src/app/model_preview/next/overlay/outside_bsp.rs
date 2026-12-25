//! Sapien's automatic outline when the camera leaves the active BSPs.

use blam_render::render::render_debug_structure::outside_bsp::{compose, geometry_out};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structures::camera_lost;
use blam_tags::game::GameSet;
use blam_tags::math::real_math::Aabb;

use super::{CARD_CLUSTERS, OverlayCx, OverlayDataCx, OverlayKey, OverlayKind, OverlayOut, OverlayTab};

pub(super) const OUTLINE: OverlayKey = OverlayKey("outside_bsp");
pub(super) const KIND: OverlayKind = OverlayKind {
    key: OUTLINE,
    label: "Outside BSP",
    card: CARD_CLUSTERS,
    games: GameSet::ALL,
    default_on: true,
    dynamic: false,
    build,
};

pub fn level_world_bounds(level: &Level) -> Option<Aabb> {
    level.bsps.iter().filter(|bsp| level.active.contains(bsp.index)).map(|bsp| {
        let [min, max] = bsp.structure.world_bounds;
        Aabb { min, max }
    }).reduce(Aabb::union)
}

/// In every game: each Sapien ships with `debug_structure_automatic` on
/// (Halo 3 `0x141610AB5`, ODST `0x1416F730D`, Reach `0x1423C5D9E`, Halo 4
/// `0x1427752D1`), and no menu turns it off.
pub(super) fn wanted(cx: &OverlayCx<'_>) -> bool {
    camera_lost(&cx.shown.level, cx.view.position)
}

pub(super) fn service(tab: &mut OverlayTab, data: &OverlayDataCx<'_>) {
    tab.reads.outline.service(data, |shown, _| {
        let geometry = geometry_out(&shown.level);
        Ok(compose(&geometry, level_world_bounds(&shown.level).as_ref()))
    });
}

fn build(tab: &OverlayTab, _: &OverlayCx<'_>, out: &mut OverlayOut) {
    if let Some(geometry) = &tab.reads.outline.data {
        *out = (**geometry).clone();
    }
}
