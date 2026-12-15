//! Halo 2 effects' decals in a level (H2-FX-AUDIT): the decals the started
//! effects' `decal` parts make on the level clock (`effect_generate_part`
//! MCC halo2_mcc_tool `0x7CEB90` → `decal_new` `0x7D54C0`; the part's
//! reading and rolls in `h2::effect_decals`, the placement in blam-sim's
//! `halo2_effect_decal_new`), drawn as the scenario's decals are
//! ([`super::decals`]), each from when it is made.
//!
//! - **Which.** The `decal` parts of the effects each created object's own
//!   attachments run at rest (`runs_at_rest`), while the effect's A scale
//!   (its attachment's function at rest) is on; each pass of the part's
//!   event makes one per marker, in time order across the level (the
//!   overlap rejection reads what was made before).
//! - **How long.** MCC does not fade or age a decal: `sub_7D8580` stores the
//!   `lifetime` and `decay time` rolls in the datum (`+40`, `+44`) and no
//!   reader of the decal array (`0x7D3F60` … `0x7DA800`, the
//!   `rasterizer_dx11_decals.cpp` draw `0xB2D1F0`) takes them; the draw
//!   reads the datum's colour (`+48`) and triangles alone. A decal stands
//!   until the array (`decals`, 0x400 datums, `0x7DA090`) or the vertex
//!   cache (`decal vertex cache`, an LRU, `0xB2D72E`) needs its room.
//!   `[deviation]` here a decal stands until [`MOST_DECALS`] newer ones have
//!   been made (the oldest gives way; the game's cache gives up the least
//!   recently drawn), and passes are made for the first
//!   [`EFFECT_DECAL_HORIZON`] seconds of the level clock, at most
//!   [`MOST_DECALS`] per part.
//! - **Drawing.** [`super::decals::H2DecalMaterial::with_window`]: the
//!   decal's vertex stage puts it out of the clip volume before it is made
//!   and after it gives way.

use std::collections::HashMap;

use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_runtime_decals_halo2::{
    DecalRandom, Halo2DecalDefinition, Halo2DecalMesh, Halo2DecalRecent, Halo2EffectDecalRequest, halo2_effect_decal_new,
};
use blam_sim::tag_files::TagRef;

use crate::app::model_preview::common::view::posed_on;
use crate::app::model_preview::h2::effect_decals::H2EffectDecal;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::transform_point;
use blam_sim::math::bounds::transform_vector;

/// The decal array's datums (`decals_initialize` `0x7DA090`: `0x400`).
pub const MOST_DECALS: usize = 0x400;

/// How far along the level clock passes are made (module doc).
pub const EFFECT_DECAL_HORIZON: f32 = 3600.0;

/// The seed of the decals' own stream (the game's global stream stand-in).
const DECAL_STREAM_SEED: u32 = 0x0DEC_A15E;

/// One effect decal: its mesh and when it stands.
#[derive(Debug, Clone)]
pub struct H2LevelEffectDecal {
    pub mesh: Halo2DecalMesh,
    /// Level clock seconds it is made at, and gives way at (infinite: never).
    pub born: f32,
    pub dies: f32,
}

/// One object's decal part as the level places it.
pub(in crate::app::model_preview) struct H2DecalPartAt<'a> {
    pub part: &'a H2EffectDecal,
    /// The object's placement and rest-pose rows.
    pub transform: [f32; 12],
    pub rows: Option<&'a [[f32; 4]]>,
    /// The effect's A and B scales at rest.
    pub scale: [f32; 2],
}

/// When each of `borns` (sorted) gives way: when the [`MOST_DECALS`]th
/// newer one is made.
pub fn effect_decal_windows(borns: &[f32]) -> Vec<f32> {
    (0..borns.len()).map(|i| borns.get(i + MOST_DECALS).copied().unwrap_or(f32::INFINITY)).collect()
}

/// Every decal `parts` make over the horizon (module doc), with the decal
/// tags `definitions` holds.
pub(in crate::app::model_preview) fn place_effect_decals(level: &Level, definitions: &HashMap<String, Halo2DecalDefinition>, parts: &[H2DecalPartAt<'_>]) -> Vec<H2LevelEffectDecal> {
    // Every pass, in time order.
    let mut passes: Vec<(f32, usize, u32)> = Vec::new();
    for (at, part) in parts.iter().enumerate() {
        for (pass, born) in part.part.onsets(EFFECT_DECAL_HORIZON, MOST_DECALS).into_iter().enumerate() {
            passes.push((born, at, pass as u32));
        }
    }
    passes.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut random = DecalRandom::from_seed(DECAL_STREAM_SEED);
    let mut recent = Halo2DecalRecent::default();
    let mut made: Vec<(f32, Halo2DecalMesh)> = Vec::new();
    for (born, at, pass) in passes {
        let H2DecalPartAt { part, transform, rows, scale } = &parts[at];
        let (position, forward) = posed_on(part.node, part.position, part.forward, *rows);
        let origin = transform_point(transform, position);
        let forward = normalize(transform_vector(transform, forward));
        let Some(roll) = part.roll(pass, *scale, forward) else { continue };
        let request = Halo2EffectDecalRequest {
            definition: TagRef { group: "decal".to_owned(), path: part.decal.clone() },
            origin,
            velocity: roll.velocity,
            radius_modifier: roll.radius_modifier,
            time: born,
        };
        made.extend(halo2_effect_decal_new(level, definitions, &request, &mut random, &mut recent).into_iter().map(|mesh| (born, mesh)));
    }
    let borns: Vec<f32> = made.iter().map(|(born, _)| *born).collect();
    made.into_iter().zip(effect_decal_windows(&borns)).map(|((born, mesh), dies)| H2LevelEffectDecal { mesh, born, dies }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A decal gives way when the 1,024th newer one is made; fewer than that
    /// leave every one standing (the control).
    #[test]
    fn halo2_effect_decals_give_way_to_the_newest_thousand() {
        let borns: Vec<f32> = (0..MOST_DECALS + 3).map(|i| i as f32).collect();
        let dies = effect_decal_windows(&borns);
        assert_eq!(dies[0], MOST_DECALS as f32);
        assert_eq!(dies[2], (MOST_DECALS + 2) as f32);
        assert!(dies[3].is_infinite());
        assert!(effect_decal_windows(&borns[..10]).iter().all(|d| d.is_infinite()));
    }

    /// `decal_new` for an effect's part on Halo 2 MCC's elongation (03a's
    /// kit scenario places no decal): a cast from a
    /// scenario decal's place along its direction, half a unit (a decal
    /// part's default reach), meets the surface and builds the decal; the
    /// same cast turned away meets nothing (the control).
    #[test]
    fn a_halo2_effect_decal_part_meets_the_level_along_its_velocity() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_sim::structures::structure_runtime_decals_halo2::{halo2_decal_definitions_load, structure_bsp_build_runtime_decals_halo2};
        use blam_tags::game::GameId;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        let scenario = "scenarios\\multi\\elongation\\elongation";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions_root);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("elongation loads");
        let mut warnings = Vec::new();
        let definitions = halo2_decal_definitions_load(&mut provider, &level, &mut warnings);
        let bsp = level.bsps.first().expect("a BSP").index;
        let decals = structure_bsp_build_runtime_decals_halo2(&level, bsp);
        // What the scenario places and where it resolves, for a failure to
        // say whether the decals are unread or in another BSP.
        let read = &level.scenario.decals;
        let defined = read.iter().filter(|d| d.definition.is_some() && d.yaw_pitch.is_some()).count();
        let per_bsp: Vec<_> = level.bsps.iter().map(|b| (b.index, structure_bsp_build_runtime_decals_halo2(&level, b.index).len())).collect();
        println!("elongation: {} scenario decals ({defined} with a definition and angles), {} definitions read; BSPs {:?}, first {bsp:?}; runtime decals per BSP {per_bsp:?}; warnings {:?}", read.len(), definitions.len(), level.bsps.iter().map(|b| b.index).collect::<Vec<_>>(), warnings.iter().take(5).collect::<Vec<_>>());
        // The first runtime decal the scenario places that the cast finds.
        let mut tried = 0;
        for rd in decals.iter().take(50) {
            tried += 1;
            let origin = [rd.position.x, rd.position.y, rd.position.z];
            let request = |velocity: [f32; 3]| Halo2EffectDecalRequest { definition: rd.definition.clone(), origin, velocity, radius_modifier: 1.0, time: 0.0 };
            let along = rd.direction.map(|c| c * 0.5);
            let mut recent = Halo2DecalRecent::default();
            let made = halo2_effect_decal_new(&level, &definitions, &request(along), &mut DecalRandom::from_seed(1), &mut recent);
            if made.is_empty() {
                continue;
            }
            println!("elongation: decal {} made {} meshes ({} surfaces) after {tried} tried", rd.definition.path, made.len(), made[0].surfaces);
            assert!(!made[0].triangles.is_empty());
            assert_eq!(made[0].scenario_decal, u32::MAX, "an effect's, not the scenario's");
            let away = halo2_effect_decal_new(&level, &definitions, &request(along.map(|c| -c)), &mut DecalRandom::from_seed(1), &mut Halo2DecalRecent::default());
            assert!(away.is_empty(), "turned away it meets nothing within half a unit");
            return;
        }
        panic!("none of elongation's first {tried} runtime decals took an effect decal");
    }
}
