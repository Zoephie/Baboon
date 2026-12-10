//! Halo 3's sky for a view: which sky the frame draws, and the two things
//! the rest of the frame takes from it: the default lighting of parts
//! without a lightmap, and the sun. Owned by B-6.
//!
//! Sources (1-h3-level.md §3.6, §3.7, §4):
//! - A sky is a scenery object; during the visibility pass sky objects found
//!   in visible clusters go to the frame's sky list, and only `skies[0]` is
//!   drawn (`c_visibility_collection::expand_sky_object`, Ares
//!   `visibility_collection_objects.cpp:156-169, 240`). The cluster's sky is
//!   the zone set's visible sky index, or its own `scenario sky index` where
//!   no PVS is stored (E-D's `PortalGraph::visible_sky`).
//! - Default lighting (`c_lighting_interface::setup_default_lighting`, MCC
//!   `0x1802992EC`): the visible sky's render model `default lightprobe
//!   r/g/b` with the dominant light derived from it
//!   (`calculate_dominant_light_from_lightprobe`); with no sky, the engine's
//!   default probe with a white light straight down.
//! - Sun (`get_sun_constants_from_sky`, Ares `atmosphere.cpp:353`): the
//!   render model's last `sky lights` element, `intensity × solid angle ×
//!   0.2` (`g_render_light_intensity` = 1), else white straight down.
//!
//! The sky object itself (an ordinary object with `shader` materials, drawn
//! in albedo, static lighting and transparents with its transparents sorted
//! +100000 behind everything) is B-7's to place; this file answers which
//! one, and what it lights.

use blam_sim::geometry::geometry_sampling::{DEFAULT_LIGHTPROBE, Sh9Light, render_model_default_lightprobe, render_model_of};
use blam_sim::geometry::lightprobe_definitions::Sh9Rgb;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::tag_files::TagProvider;

use super::lightmaps::ProbeLighting;

/// The sky of the first visible cluster that has one: the frame's
/// `skies[0]`, as a `ScenarioModel::skies` index.
pub fn visible_sky(level: &Level, clusters: &[ClusterReference]) -> Option<u16> {
    clusters
        .iter()
        .find_map(|c| level.portals.visible_sky(*c).and_then(|s| u16::try_from(s).ok()))
        .filter(|s| usize::from(*s) < level.scenario.skies.len())
}

/// What a scenario sky lights the level with.
#[derive(Debug, Clone, Default)]
pub struct SkyLight {
    /// The render model's default lightprobe.
    pub probe: Option<Sh9Rgb>,
    /// `(intensity, direction toward the sun)` from the last `sky lights`
    /// element.
    pub sun: Option<([f32; 3], [f32; 3])>,
}

impl SkyLight {
    /// The parts' default lighting under this sky
    /// (`setup_default_lighting`).
    pub fn default_lighting(&self) -> ProbeLighting {
        match self.probe {
            Some(probe) => ProbeLighting::from_light(&Sh9Light::from_sh(probe)),
            None => ProbeLighting::engine_default(),
        }
    }
}

/// Every scenario sky's light, read through `provider` (the sky scenery,
/// its model, its render model); a sky that will not read lights nothing
/// and leaves a warning.
pub fn sky_lights(level: &Level, provider: &mut dyn TagProvider, warnings: &mut Vec<String>) -> Vec<SkyLight> {
    level
        .scenario
        .skies
        .iter()
        .map(|sky| {
            let Some(render_model) = sky.sky.as_ref().and_then(|s| render_model_of(provider, s, warnings)) else {
                return SkyLight::default();
            };
            let root = render_model.root();
            let sun = root.field("sky lights").and_then(|f| f.as_block()).and_then(|b| b.element(b.len().checked_sub(1)?)).map(|l| {
                let d = l.read_vec3("direction");
                let i = l.read_vec3("intensity");
                let k = l.read_real("solid angle").unwrap_or(0.0) * 0.2;
                ([i.i * k, i.j * k, i.k * k], [d.i, d.j, d.k])
            });
            SkyLight { probe: render_model_default_lightprobe(&root), sun }
        })
        .collect()
}

/// The sun the atmosphere uses with the camera in `camera_bsp`: the BSP's
/// `default sky`'s (D.3.2), `None` where it has none (the caller's white
/// straight down).
pub fn camera_bsp_sun(level: &Level, skies: &[SkyLight], camera_bsp: Option<u8>) -> Option<([f32; 3], [f32; 3])> {
    let bsp = level.scenario.bsps.get(usize::from(camera_bsp?))?;
    skies.get(usize::from(bsp.default_sky?))?.sun
}

/// The engine's default probe (`m_default_lightprobe_sample`), for tests
/// and for a level with no sky.
pub fn engine_default_probe() -> Sh9Rgb {
    Sh9Rgb(DEFAULT_LIGHTPROBE)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sky's probe gives the default lighting its own light; with none,
    /// the engine default lights from straight down, white.
    #[test]
    fn default_lighting_takes_the_sky_probe_or_the_engine_default() {
        let none = SkyLight::default().default_lighting();
        assert_eq!(none.dominant_direction, [0.0, 0.0, -1.0, 1.0]);
        assert_eq!(none.dominant_intensity, [1.0, 1.0, 1.0, 1.0]);
        // A probe lit from +x only: the derived light points along +x.
        let mut sh = [[0.0f32; 9]; 3];
        for channel in &mut sh {
            channel[0] = 1.0;
            // Term 3 is −0.4886·x: a negative value lights from +x.
            channel[3] = -0.5;
        }
        let lit = SkyLight { probe: Some(Sh9Rgb(sh)), sun: None }.default_lighting();
        assert!(lit.dominant_direction[0] > 0.9, "{:?}", lit.dominant_direction);
        assert_ne!(lit.constants, none.constants, "the sky's probe must change the constants");
    }
}
