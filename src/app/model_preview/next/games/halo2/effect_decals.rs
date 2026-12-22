//! Halo 2 effects' decals in a level (H2-FX-AUDIT) are the engine's
//! (`structures::structure_runtime_decals_halo2::{place_effect_decals,
//! H2LevelEffectDecal, MOST_DECALS, EFFECT_DECAL_HORIZON}`), drawn as the
//! scenario's decals are (`blam_render::effects::decals_halo2`); this keeps the kit test.

#[cfg(test)]
mod tests {
    use blam_sim::structures::structure_runtime_decals_halo1::DecalRandom;
    use blam_sim::structures::structure_runtime_decals_halo2::{Halo2DecalRecent, Halo2EffectDecalRequest, halo2_effect_decal_new};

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
        let scenario = "scenarios\\multi\\elongation\\elongation";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions_root);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("elongation loads");
        let mut warnings = Vec::new();
        let definitions = halo2_decal_definitions_load(&provider, &level, &mut warnings);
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
            let made = halo2_effect_decal_new(&level, &definitions, &request(along), &mut DecalRandom(1), &mut recent);
            if made.is_empty() {
                continue;
            }
            println!("elongation: decal {} made {} meshes ({} triangles in the first) after {tried} tried", rd.definition.path, made.len(), made[0].triangles.len());
            assert!(!made[0].triangles.is_empty());
            assert_eq!(made[0].scenario_decal, u32::MAX, "an effect's, not the scenario's");
            let away = halo2_effect_decal_new(&level, &definitions, &request(along.map(|c| -c)), &mut DecalRandom(1),&mut Halo2DecalRecent::default());
            assert!(away.is_empty(), "turned away it meets nothing within half a unit");
            return;
        }
        panic!("none of elongation's first {tried} runtime decals took an effect decal");
    }
}
