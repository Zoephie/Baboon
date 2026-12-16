//! Halo 2's level light volumes and antennas are blam-render's (`effects::light_volumes_halo2`);
//! this keeps the kit tests, which read through the kit harness.

#[cfg(test)]
mod kit_tests {
    #![allow(unused_imports)]
    use blam_render::effects::light_volumes_halo2::*;
    use std::sync::{Arc, Mutex, PoisonError};
    use blam_sim::objects::antennas::Antenna;
    use blam_sim::bitmaps::bitmap_images::Image;
    use blam_sim::bitmaps::bitmap_images::ImageTexels;
    use blam_sim::render::render_quads::AntennaQuad;
    use blam_sim::objects::object_functions::FunctionValues;
    use blam_sim::render::render_blend::Gen3Blend;
    use blam_sim::effects::light_volumes_halo2::H2LightVolume;
    use blam_sim::objects::lights_halo2::AttachmentDraw;
    use blam_sim::effects::liquid_halo2::H2LiquidAt;
    use blam_sim::effects::liquid_halo2::LiquidScratch;
    use blam_sim::render::render_view::View;
    use blam_render::effects::effects::add_part;
    use blam_render::effects::effects::placeholder_mesh;
    use blam_render::effects::particle_emitter_material::CornerFeed;
    use blam_render::effects::particle_emitter_material::MaterialFeed;
    use blam_render::effects::particle_emitter_material::ParticleMaterial;
    use blam_render::effects::effect_scenery_halo1::ce_world_corners;
    use blam_render::effects::effect_scenery_halo1::local_frame;
    use blam_render::effects::particle_emitter::pack_corners;
    use blam_sim::render::render_view::view_frame_of;
    use blam_tags::math::real_math::Aabb;
    use blam_tags::math::matrix_math::transform_point;
    use blam_render::render_methods::render_method_submit::StorageData;
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    use blam_render::render_methods::render_method_submit::MaterialId;
    use blam_render::render::render_scene::Scene;
    use blam_sim::effects::particles::ParticleCorner;
    use blam_sim::effects::particles::SpriteShader;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_render::render::views::render_player_view_halo2::build_halo2_level_scene;

    /// H2-FX-AUDIT (kit): the warthog's antenna, placed 100 units east,
    /// is a part of the level drawn where the object view draws it, carried
    /// to the placement (its corners 100 units east of the object view's,
    /// from the same view taken along). Control: an object with no antenna
    /// brings no part.
    #[test]
    fn halo2_level_antennas_draw_at_their_placement() {
        use std::sync::Arc;
        use blam_tags::game::GameId;
        use crate::app::model_preview::harness::kit::kit_preview;
        use crate::app::model_preview::harness::kit::kit_root;
        use blam_render::render::render_scene::Scene;
        let Some(root) = kit_root(GameId::Halo2) else { return };
        let warthog = kit_preview(&root, GameId::Halo2, "objects\\vehicles\\warthog\\warthog", "vehicle", *b"vehi");
        let antennas = warthog.model.antennas.clone();
        assert!(!antennas.is_empty(), "the warthog has an antenna");
        let mut to_world = blam_tags::math::matrix_math::IDENTITY_TRANSFORM;
        to_world[9] = 100.0;
        let source = |to_world: [f32; 12]| Arc::new(LevelSpriteSource { to_world, values: None, change_colors: [[1.0; 3]; 4], rows: None, time: 0.0, cluster: None });
        let mut scene = Scene::default();
        let placed = Halo2LevelSprites::attach(vec![(source(to_world), Vec::new(), Vec::new(), antennas.clone())], &mut scene).expect("the antenna draws");
        assert_eq!(placed.antennas, antennas.len());
        let camera = |x: f32| FlyingCamera { position: blam_tags::math::RealPoint3d { x, y: -6.0, z: 1.5 }, yaw: std::f32::consts::FRAC_PI_2, pitch: 0.0, fov_y: 1.2, speed: 1.0 };
        let moved = placed.feed.corners_from(&camera(100.0).view([640, 360]));
        let mut own_scene = Scene::default();
        let own = Halo2LevelSprites::attach(vec![(source(blam_tags::math::matrix_math::IDENTITY_TRANSFORM), Vec::new(), Vec::new(), antennas)], &mut own_scene).expect("the antenna draws");
        let at_origin = own.feed.corners_from(&camera(0.0).view([640, 360]));
        assert!(!moved[0].is_empty() && moved[0].len() == at_origin[0].len());
        for (a, b) in moved[0].iter().zip(&at_origin[0]) {
            assert!((a.place[0] - b.place[0] - 100.0).abs() < 1e-3 && (a.place[1] - b.place[1]).abs() < 1e-3, "carried to the placement");
        }
        let mut empty = Scene::default();
        assert!(Halo2LevelSprites::attach(vec![(source(to_world), Vec::new(), Vec::new(), Vec::new())], &mut empty).is_none(), "control: nothing to draw");
    }

    /// H2-FX-AUDIT (kit): ascension's `distortion_ripple` system carries
    /// `expensive visibility`, so its parts stand in no cluster and every
    /// view draws them (`sub_815E80` tests them against the whole view, not
    /// their cluster). Control: the level's other effect parts keep their
    /// object's cluster.
    #[test]
    fn halo2_expensive_systems_leave_the_cluster_cull() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        use blam_render::render::views::render_player_view::LevelSource;
        let scenario = "scenarios\\multi\\ascension\\ascension";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("ascension loads");
        let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let part = scene.halo2.as_ref().expect("a Halo 2 part");
        println!("ascension: {} effect instances, expensive {:?}", part.effects.len(), part.expensive_effects);
        assert!(!part.expensive_effects.is_empty(), "the distortion ripple is expensive");
        assert!(part.expensive_effects.iter().all(|&i| scene.scene.instances[i as usize].cluster.is_none()));
        let others: Vec<u32> = part.effects.clone().filter(|i| !part.expensive_effects.contains(i)).collect();
        assert!(!others.is_empty() && others.iter().any(|&i| scene.scene.instances[i as usize].cluster.is_some()), "control: the rest keep their clusters");
    }

    /// 06a (kit): the sentinel conduits' and constructor emitters' light
    /// volumes, attachments of scenery placed at load, are parts of the
    /// level, and a conduit's draws from a view beside it. Control: the two
    /// phantoms (placed `not automatically`, made by the script) bring no
    /// part though their `antigrav` volumes read the same way.
    #[test]
    fn halo2_level_objects_draw_their_light_volumes() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        use blam_render::render::views::render_player_view::LevelSource;
        let scenario = "scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
        // Sapien's `not automatically` option, so the script's phantoms are
        // among the level's objects (and the control can tell).
        let options = CreationOptions { not_automatically: true, ..CreationOptions::default() };
        let level = level_load(&provider, scenario, None, &options).expect("06a loads");
        let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let part = scene.halo2.as_ref().expect("a Halo 2 part");
        let sprites = part.sprites.as_ref().expect("06a's objects bring light volumes");
        println!("06a: {} volumes, {} liquid arcs", sprites.volumes, sprites.liquids);
        let origins = sprites.feed.origins();
        let near = |at: [f32; 3], p: [f32; 3]| (0..3).all(|k| (at[k] - p[k]).abs() < 0.01);
        // A conduit (scenery 344, `conduit_long`) and its view from 12 units
        // along -x, level with it.
        let conduit = [-422.3052, 95.10681, 15.25];
        let at = origins.iter().position(|&o| near(o, conduit)).expect("the conduit's volume is a part");
        let camera = FlyingCamera { position: blam_tags::math::RealPoint3d { x: conduit[0] - 12.0, y: conduit[1], z: conduit[2] }, yaw: 0.0, pitch: 0.0, fov_y: 1.2, speed: 1.0 };
        let view = camera.view([640, 360]);
        let corners = sprites.feed.corners_from(&view);
        println!("conduit: {} corners", corners[at].len());
        assert!(!corners[at].is_empty(), "the conduit's volume draws from beside it");
        // In the one transparent list: its material answers the transparent
        // stage's entry, and no longer the particle stage's (the control: it
        // would draw twice).
        {
            use blam_render::render_methods::render_method_submit::VertexKind;
            let instance = &scene.scene.instances[sprites.instances[at] as usize];
            let mesh = &scene.scene.meshes[instance.mesh.0 as usize];
            let material = &scene.scene.materials[mesh.desc.parts[0].material.0 as usize].passes;
            let transparent = blam_render::render::views::render_player_view_halo2::transparent_entry();
            assert!(material.pass(transparent, VertexKind::World).is_some(), "sorted with the transparents");
            assert!(material.pass(blam_render::effects::particle_emitter::PARTICLE_ENTRY, VertexKind::World).is_none(), "control: not drawn again in a stage of its own");
        }
        // The control: the script's phantoms.
        let phantoms = [[-480.69003, 26.055235, 54.243134], [-480.84216, 21.950102, 54.243423]];
        let waiting = level.scenario.placements.iter().filter(|p| phantoms.iter().any(|&q| near(q, [p.position.x, p.position.y, p.position.z]))).collect::<Vec<_>>();
        assert!(!waiting.is_empty() && waiting.iter().all(|p| p.flags.not_automatically), "06a places its phantoms for the script");
        let made = level.objects.iter().filter(|o| phantoms.iter().any(|&q| { let p = &level.scenario.placements[o.placement as usize]; near(q, [p.position.x, p.position.y, p.position.z]) })).count();
        assert!(made > 0, "the option makes the phantoms objects");
        assert!(origins.iter().all(|&o| phantoms.iter().all(|&q| !near(o, q))), "a script's phantom brings no volume at rest");
    }
}
