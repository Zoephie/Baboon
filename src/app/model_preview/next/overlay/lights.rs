//! The level's lighting volumes and probes.

use std::sync::Arc;
use blam_render::objects::lights::{Part, part_out};
use blam_render::render::render_debug_commands::OverlayOut;
use blam_sim::physics::collision_bsp::CollisionTestFlags;
use blam_sim::scenario::scenario_lights::{ProbeKind, level_lighting, projection_targets};
use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId, SubjectRef};
use blam_sim::scenario::scenario::PlacementSource;
pub(super) use blam_sim::scenario::scenario_lights::LightingData;
use blam_tags::game::{GameId, GameSet};
use blam_tags::math::{RealPoint3d, RealVector3d, matrix_math::euler_basis, real_math::{minus, plus}};

use super::{CARD_LIGHTING, OverlayCx, OverlayDataCx, OverlayKey, OverlayKind, OverlayTab};

pub const LIGHT_VOLUMES: OverlayKey = OverlayKey("light_volumes");
pub const LIGHT_GELS: OverlayKey = OverlayKey("light_gels");
pub const LIGHT_SPHERES: OverlayKey = OverlayKey("light_spheres");
pub const LIGHT_PROJECTION: OverlayKey = OverlayKey("light_projection");
pub const CUBEMAPS: OverlayKey = OverlayKey("cubemaps");
pub const CUBEMAP_REFERENCE_POINTS: OverlayKey = OverlayKey("cubemap_reference_points");
pub const AIRPROBES: OverlayKey = OverlayKey("airprobes");
pub const SH_LIGHTING_POINTS: OverlayKey = OverlayKey("sh_lighting_points");

/// The games whose scenarios place light volumes (P1-E's row: Halo 2 to
/// Reach).
pub const LIGHT_GAMES: GameSet = GameSet::from_games(&[GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach]);
/// Cubemaps and airprobes: Halo 3 on.
pub const PROBE_GAMES: GameSet = GameSet::H3_ON;
/// Cubemap reference points: Reach, Halo 4 (and H2AMP).
pub const REFERENCE_GAMES: GameSet = GameSet::from_games(&[GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);
pub const SH_GAMES: GameSet = GameSet::from_games(&[GameId::Halo2]);

const fn kind(key: OverlayKey, label: &'static str, games: GameSet, build: super::BuildFn) -> OverlayKind {
    OverlayKind { key, label, card: CARD_LIGHTING, games, default_on: false, dynamic: false, build }
}

pub const KINDS: &[OverlayKind] = &[
    kind(LIGHT_VOLUMES, "Light volumes", LIGHT_GAMES, |tab, cx, out| build(Part::Markers, tab, cx, out)),
    kind(LIGHT_GELS, "Light gels", LIGHT_GAMES, |tab, cx, out| build(Part::Gels, tab, cx, out)),
    kind(LIGHT_SPHERES, "Light bounding spheres", LIGHT_GAMES, |tab, cx, out| build(Part::Spheres, tab, cx, out)),
    kind(LIGHT_PROJECTION, "Light projection on structure", LIGHT_GAMES, |tab, cx, out| build(Part::Projection, tab, cx, out)),
    kind(CUBEMAPS, "Cubemaps", PROBE_GAMES, |tab, cx, out| build(Part::Probes(ProbeKind::Cubemap), tab, cx, out)),
    kind(CUBEMAP_REFERENCE_POINTS, "Cubemap reference points", REFERENCE_GAMES, |tab, cx, out| build(Part::Probes(ProbeKind::ReferencePoint), tab, cx, out)),
    kind(AIRPROBES, "Airprobes", PROBE_GAMES, |tab, cx, out| build(Part::Probes(ProbeKind::Airprobe), tab, cx, out)),
    kind(SH_LIGHTING_POINTS, "SH lighting points", SH_GAMES, |tab, cx, out| build(Part::Probes(ProbeKind::ShLightingPoint), tab, cx, out)),
];

pub fn lighting(tab: &mut OverlayTab, cx: &OverlayDataCx<'_>) -> Option<Arc<LightingData>> {
    tab.reads.reset(cx.shown.generation);
    tab.reads.lighting.service(cx, |shown, tags| Ok(level_lighting(&shown.level, tags)));
    tab.reads.lighting.data.clone()
}

pub fn lighting_note(tab: &OverlayTab) -> Option<&str> {
    tab.reads.lighting.note.as_deref().or_else(|| tab.reads.lighting.data.as_ref()?.warnings.first().map(String::as_str))
}

fn build(part: Part, tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let Some(data) = &tab.reads.lighting.data else { return };
    if part == Part::Probes(ProbeKind::ReferencePoint)
        && cx.hides(&SubjectRef::element(PlacementSource::Scenario, SubjectBlockId::Cubemap, ElementIndex::new(&[0])))
    {
        return;
    }
    let mut placed = LightingData::default();
    match part {
        Part::Probes(kind) => {
            let mut parent_delta = [0.0; 3];
            for probe in &data.probes {
                let pose = probe.subject.and_then(|subject| cx.live.pose_of(&subject));
                if probe.kind == ProbeKind::Cubemap {
                    parent_delta = pose.map_or([0.0; 3], |pose| minus(pose.position, probe.position));
                }
                if probe.kind != kind {
                    continue;
                }
                let mut probe = probe.clone();
                if let Some(pose) = pose {
                    probe.position = pose.position;
                } else if let Some(parent) = probe.parent {
                    probe.position = plus(probe.position, parent_delta);
                    probe.parent = Some(plus(parent, parent_delta));
                }
                placed.probes.push(probe);
            }
        }
        Part::Markers | Part::Gels | Part::Spheres | Part::Projection => {
            for light in data.lights.iter().filter(|light| !cx.hides(&light.subject)) {
                let mut light = light.clone();
                if let Some(pose) = cx.live.pose_of(&light.subject) {
                    let [_, left, up] = euler_basis(pose.rotation);
                    light.position = pose.position;
                    light.forward = up;
                    light.up = left;
                    if part == Part::Projection {
                        let level = &cx.shown.level;
                        light.projection = projection_targets(&light).into_iter().map(|target| {
                            let [i, j, k] = minus(target, light.position);
                            let [x, y, z] = light.position;
                            level.collision.test_vector(level.active, RealPoint3d { x, y, z }, RealVector3d { i, j, k }, CollisionTestFlags::front_facing())
                                .map(|hit| hit.point.to_array())
                        }).collect();
                    }
                }
                placed.lights.push(light);
            }
        }
    }
    *out = part_out(&placed, part, &|subject| cx.hides(subject));
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::objects::lights::{MARKER_LINES, SPHERE_SEGMENTS, light_lines};
    use blam_render::render::render_debug::OverlayLines;
    use blam_tags::math::real_math::{length, minus as sub};
    use blam_sim::scenario::scenario_lights::{LightMarker, LightShape};

    fn lines_of(light: &LightMarker, parts: &[Part]) -> OverlayLines {
        let mut lines = OverlayLines::default();
        for &part in parts {
            light_lines(&mut lines, light, part);
        }
        lines
    }

    const ALL_LIGHT_PARTS: [Part; 4] = [Part::Markers, Part::Gels, Part::Spheres, Part::Projection];

    /// Kit levels: every light volume with a definition and no custom
    /// geometry reaches exactly what its definition says (read here by
    /// name, apart from the overlay's reader: Halo 3 `maximum distance`,
    /// Halo 2 `radius` / `cutoff distance`), and its drawn bounding sphere
    /// has the sphere's radius; a light whose palette entry is NONE
    /// (040_voi's first) has no shape and draws only its marker.
    #[test]
    fn kit_light_reach_equals_the_definition_and_a_light_without_one_has_no_sphere() {
        let levels = [(GameId::Halo3, "levels\\solo\\040_voi\\040_voi"), (GameId::Halo2, "scenarios\\solo\\07a_highcharity\\07a_highcharity")];
        for (game, scenario) in levels {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("kit"), &file);
                continue;
            }
            let provider = crate::core::source::store::loose_tags(&tags, game, &crate::core::bundled::locate_definitions_root());
            use blam_sim::scenario::scenario_zone_state::{LevelInputs, LoadedLevel};
            let loaded = LoadedLevel::load(&provider, &LevelInputs { scenario, selection: None, creation: Default::default(), previous: None, threads: 1 })
                .expect("the level loads");
            let data = level_lighting(&loaded, &provider);
            let with_definition = data.lights.iter().filter(|l| l.definition.is_some()).count();
            println!(
                "{game:?} {scenario}: {} lights ({with_definition} with a definition), {} cubemaps, {} reference points, {} airprobes, {} SH points, {} skies; warnings {:?}",
                data.lights.len(),
                data.count(ProbeKind::Cubemap),
                data.count(ProbeKind::ReferencePoint),
                data.count(ProbeKind::Airprobe),
                data.count(ProbeKind::ShLightingPoint),
                data.skies.len(),
                data.warnings
            );
            assert!(with_definition > 0, "{scenario}: the gate level has light volumes with definitions");
            let mut checked = 0;
            for l in data.lights.iter().filter(|l| !l.custom_geometry) {
                let Some(path) = &l.definition else {
                    assert!(l.shape.is_none(), "a light with no definition has no shape");
                    assert_eq!(lines_of(l, &ALL_LIGHT_PARTS).len(), MARKER_LINES, "its marker alone, no sphere");
                    continue;
                };
                let tag = provider.raw((b"ligh", path.as_str())).expect("the definition reads");
                let root = tag.root();
                let shape = l.shape.expect("a definition that reads gives a shape");
                let expected = match (game, shape) {
                    (GameId::Halo2, LightShape::Sphere { .. }) => root.read_real("radius"),
                    (GameId::Halo2, LightShape::Frustum { .. }) => root.read_real("cutoff distance"),
                    _ => root.read_real("maximum distance"),
                }
                .expect("the definition's distance field");
                assert_eq!(shape.reach(), expected, "{path}: the light reaches what its definition says");
                let (centre, radius) = shape.bounding_sphere(l.position, l.forward);
                if let LightShape::Sphere { .. } = shape {
                    assert_eq!(radius, expected, "{path}: sphere radius = the definition's");
                }
                let lines = lines_of(l, &[Part::Spheres]);
                if radius > 0.0 {
                    assert_eq!(lines.len(), 3 * SPHERE_SEGMENTS);
                    assert!(lines.vertices.iter().all(|v| (length(sub(v.position, centre)) - radius).abs() < 1e-3 * radius.max(1.0)));
                }
                checked += 1;
            }
            println!("  {checked} lights checked against their definitions");
            assert!(checked > 0);
            if game == GameId::Halo3 {
                assert!(data.lights.iter().any(|l| l.definition.is_none()), "040_voi's first light volume names no palette entry (the control)");
                assert!(data.count(ProbeKind::Cubemap) > 0 && data.count(ProbeKind::Airprobe) > 0, "040_voi has cubemaps and airprobes");
            }
        }
    }
}
