//! Halo 3 riverworld's respawn markers: created when their position stands in an active BSP, whatever
//! their bounding sphere (H3 MCC Sapien `scenario_object_in_active_bsp`, S `0x1409618B0`).

#[cfg(test)]
mod tests {
    use blam_sim::objects::object_placement::{CreationOptions, ObjectType};
    use blam_sim::scenario::scenario_zone_state::level_load;

    use crate::core::game::GameId;

    /// Riverworld's respawn markers by the cliff (`objects\multi\spawning\respawn_point`, scenery 38,
    /// 39 and 91, the three the owner's Sapien capture shows there) stand on the ground with their bounding sphere's centre under it (offset z −0.49, radius 0.45):
    /// Halo 3 Sapien tests the position's leaf before the sphere (`scenario_object_in_active_bsp`, S
    /// `0x1409618B0`) and draws them. Control: marker 38 moved far below the world is still not created.
    #[test]
    fn riverworld_respawn_markers_are_created() {
        use blam_sim::objects::object_placement::objects_create_from_scenario;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let options = CreationOptions::default();
        let level = level_load(&mut provider, "levels\\multi\\riverworld\\riverworld", None, &options).expect("riverworld loads");
        let marker = |block: u32| {
            level
                .scenario
                .placements
                .iter()
                .position(|p| p.kind == ObjectType::Scenery && p.block_index == block)
                .expect("the marker's placement")
        };
        for block in [38, 39, 91] {
            let i = marker(block);
            let p = &level.scenario.placements[i];
            assert!(p.definition.as_ref().is_some_and(|d| d.path.ends_with("respawn_point")), "scenery[{block}] is a marker");
            assert!(level.objects.iter().any(|o| o.placement == i as u32), "scenery[{block}] is created");
        }
        let i = marker(38);
        let mut moved = level.scenario.clone();
        moved.placements[i].position.z -= 1000.0;
        let created = objects_create_from_scenario(&moved, level.active, &options, &level.collision);
        assert!(!created.iter().any(|o| o.placement == i as u32), "a marker in no BSP is not created");
        assert!(created.iter().any(|o| o.placement == marker(39) as u32), "its neighbour still is");
    }
}
