//! Moved to `blam_sim::sky_atm::atmosphere`; its kit tests stay here.

mod tests {
    #[allow(unused_imports)]
    use std::collections::HashMap;
    #[allow(unused_imports)]
    use blam_sim::objects::object_placement::ObjectType;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_constants::BspMask;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_zone_state::Level;
    #[allow(unused_imports)]
    use blam_tags_definitions::runtime::TagReference;
    #[allow(unused_imports)]
    use blam_sim::tag_files::BackendTags;
    #[allow(unused_imports)]
    use blam_tags::TagStruct;
    #[allow(unused_imports)]
    use blam_tags::math::RealEulerAngles3d;

    use blam_sim::sky_atm::atmosphere::*;

    /// Guardian's effect scenery (2-h3 §9: 769 placements in 36 kit
    /// scenarios) and its flocks (6) read: every effect attachment names an
    /// effect, and the counts print.
    #[test]
    fn guardian_effect_scenery_and_flocks_read() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let scenario = "levels\\multi\\guardian\\guardian".to_owned();
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags.clone(), kit_root: None, game: GameId::Halo3, definitions_root: definitions.clone(), scenario: scenario.clone(), document: None, selection: None };
        let loaded = load_level(request).expect("guardian loads");
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &definitions);
        let scenery = effect_scenery(&loaded.level, &provider);
        let tag = provider.read_tag("scenario", &scenario).expect("the scenario reads");
        let flocks = flocks_read(&tag.root());
        let boids = flock_boids(&flocks, loaded.level.active, 1);
        println!(
            "guardian: {} effect scenery attachments ({} effects, {} lights, {} lens flares, {} sounds), {} flocks, {} boids, {} warnings",
            scenery.attachments.len(),
            scenery.count(AttachmentKind::Effect),
            scenery.count(AttachmentKind::Light),
            scenery.count(AttachmentKind::LensFlare),
            scenery.count(AttachmentKind::LoopingSound),
            flocks.len(),
            boids.len(),
            scenery.warnings.len()
        );
        assert!(scenery.warnings.is_empty(), "{:?}", scenery.warnings);
        // Each attachment names a created effect scenery object; a placement
        // of another type would mean the object index was taken as the
        // placement index.
        let kind_of = |object: u32| {
            let placement = loaded.level.objects[object as usize].placement as usize;
            loaded.level.scenario.placements[placement].kind
        };
        assert!(scenery.attachments.iter().all(|a| kind_of(a.object) == ObjectType::EffectScenery));
        assert!(boids.iter().all(|b| b.creature.group == Some(u32::from_be_bytes(*b"crea"))), "boid creatures come from the creature palette");
    }
}
