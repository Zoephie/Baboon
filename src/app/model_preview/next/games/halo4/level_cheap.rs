//! Halo 4's cheap particles in a level (H4-FX-2): the hosts are the
//! engine's (`blam_sim::effects::cheap_attachments_halo4::h4_cheap_hosts`),
//! the draw Reach's (`blam_render::effects::cheap_particle_emitters_reach`,
//! with [`CheapExposure::Halo4`](blam_render::effects::cheap_particle_emitters_reach::CheapExposure)).
//! What stays here is the kit test, which reads through Baboon's kit harness.

#[cfg(test)]
mod tests {
    /// With the Halo 4 kit: z05_cliffside's spark burst (a `structure_meta`
    /// flag's effect) brings its `cpem` emitters into the level's cheap
    /// particles, one part for the flag and no object. The controls: the
    /// warhouse grav lift (cheap light and particles, no `cpem`) and no host
    /// make none.
    #[test]
    fn cliffside_spark_burst_flag_emits_cheap_particles() {
        use blam_render::effects::cheap_particle_emitters_reach::{CheapExposure, ReachLevelCheap};
        use blam_sim::effects::cheap_attachments_halo4::h4_flag_host;
        use blam_sim::effects::cheap_attachments_reach::CheapHost;
        use blam_render::render::render_objects::Halo3LevelObjects;
        use blam_sim::scenario::scenario_level_assembly_halo4::Halo4AttachedAtFlag;
        use blam_tags_definitions::runtime::TagReference;
        use std::sync::Arc;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::Halo4) else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let objects = Halo3LevelObjects::default();
        let flag = |path: &str| Halo4AttachedAtFlag { bsp: 0, position: [1.0, 2.0, 3.0], facing: [0.0; 3], tag: TagReference { group: Some(u32::from_be_bytes(*b"effe")), path: path.to_owned() } };
        let attach = |hosts: Vec<CheapHost>| {
            let mut scene = blam_render::render::render_scene::Scene::default();
            let exposure = CheapExposure::Halo4(Arc::new(blam_render::render::views::render_player_view_halo4::H4Exposure::preview()));
            ReachLevelCheap::attach_hosts(&crate::app::model_preview::load::render_host::render_host(), &objects, hosts, &source, &mut scene, 0.0, blam_sim::game::game_time::STILL_TIME, exposure)
        };
        let sparks = flag("levels\\multi\\z05_cliffside\\fx\\sparks\\spark_burst");
        let host = h4_flag_host(&reader, &sparks, 1.0, &definitions).expect("the flag's stand-in");
        assert!(host.object.is_none() && host.markers.iter().all(|m| m.position == sparks.position));
        let cheap = attach(vec![host]).expect("the spark burst's cheap particles");
        println!("spark burst: {:?}", cheap.notes);
        assert!(cheap.emitters >= 1, "its cpem part is read");
        assert_eq!(cheap.instances.len(), 1);
        assert!(cheap.objects.is_empty(), "a flag's effect has no object");
        let lift = flag("levels\\multi\\ca_warhouse\\fx\\ca_gravlift_warhouse_01a");
        let lift = h4_flag_host(&reader, &lift, 1.0, &definitions).expect("the grav lift's stand-in");
        assert!(attach(vec![lift]).is_none(), "the control: no cpem, no cheap particles");
        assert!(attach(Vec::new()).is_none(), "the control: no host");
    }
}
