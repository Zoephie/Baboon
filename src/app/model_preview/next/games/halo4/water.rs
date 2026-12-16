//! Halo 4's water draw is blam-render's (`render::render_water_halo4`); the
//! kit test that loads levels through Baboon's tag store stays here.

#[cfg(test)]
mod tests {
    use blam_render::render::render_instance::DrawableTags;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_water_halo4::h4_water_layer;
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;

    /// With `BLAM_TEST_H4EK`: `z11_valhalla` and `ca_gore_valley` place their
    /// water (parts and triangles counted, every material built, each part
    /// an instance tagged `WATER` with its cluster); `ca_warhouse`, which has
    /// none, places nothing (the control).
    #[test]
    fn kit_water_places_its_parts() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_sim::geometry::water_halo4::halo4_water_load;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let Some(source) = kit_source(blam_tags::game::GameId::Halo4) else {
            eprintln!("kit_water_places_its_parts: kit skipped (no Halo 4 kit)");
            return;
        };
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut placed = Vec::new();
        for scenario in ["levels\\multi\\z11_valhalla\\z11_valhalla", "levels\\multi\\ca_gore_valley\\ca_gore_valley", "levels\\multi\\ca_warhouse\\ca_warhouse"] {
            let provider = crate::core::source::store::loose_tags(&tags, blam_tags::game::GameId::Halo4, &definitions);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
            let mut warnings = Vec::new();
            let water = halo4_water_load(&provider, &level, &mut warnings);
            let path = |bsp: u8, material: u16| level.bsps.iter().find(|b| b.index == bsp).and_then(|b| b.structure.materials.get(usize::from(material))).map(|m| m.path.clone());
            let mut scene = Scene::default();
            let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
            let (made, built) = h4_water_layer(&mut scene, &water, &path, &source, &mut shaders, None);
            let skipped: usize = water.iter().map(|b| b.skipped).sum();
            println!("{scenario}: {} BSPs with water, {built:?}, {skipped} skipped; warnings {:?}", water.len(), warnings.iter().take(6).collect::<Vec<_>>());
            assert_eq!(made.instances.len(), built.parts);
            for &i in &made.instances {
                let instance = &scene.instances[i as usize];
                assert!(instance.tags.intersects(DrawableTags::WATER) && instance.cluster.is_some());
            }
            placed.push(built);
        }
        assert!(placed[0].parts > 0 && placed[0].triangles > 0 && placed[0].left_out == 0, "z11_valhalla's river: {:?}", placed[0]);
        assert!(placed[1].parts > 0, "ca_gore_valley's water: {:?}", placed[1]);
        assert_eq!(placed[2].parts, 0, "the control: ca_warhouse has no water");
    }
}
