//! Halo 4's placed objects: the kit tests that read through Baboon's kits. The draw is blam-render's `render::render_objects_halo4`.
//!
//! Test host only.

#![cfg(test)]

mod tests {
    #[allow(unused_imports)]
    use blam_render::render::render_objects_halo4::*;
    #[allow(unused_imports)]
    use std::collections::HashMap;
    #[allow(unused_imports)]
    use std::rc::Rc;
    #[allow(unused_imports)]
    use std::sync::Arc;
    #[allow(unused_imports)]
    use blam_sim::render::render_objects_static_lighting_halo4::{Halo4ObjectLight, halo4_pack_sh_constants};
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_lightmap_halo4::{DEFAULT_LIGHTING, Halo4Vmf, MINIMUM_DIRECT_UNDER_SHADOW};
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::ALBEDO;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::SHADOW_MASK_TARGET;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::STATIC_LIGHTING;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::TRANSPARENT;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::H4_DYNAMIC_CUBEMAP;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::H4LevelGlobals;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::H4Material;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::h4_skinned_layout;
    #[allow(unused_imports)]
    use blam_render::cubemaps::cubemap::CubemapSource;
    #[allow(unused_imports)]
    use blam_render::cubemaps::cubemap::cubemap_sampler;
    #[allow(unused_imports)]
    use blam_sim::cubemaps::cubemap::{CubemapChoice, Halo3Cubemaps};
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::LevelSource;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_zone_state::Level;
    #[allow(unused_imports)]
    use blam_sim::tag_files::BackendTags;
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_halo4::H4VertexExtra;
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_halo4::h4_skinned_vertices_with;
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_halo4::h4_vertex_extra;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Vertex;
    #[allow(unused_imports)]
    use blam_sim::models::models::LoadedRenderModel;
    #[allow(unused_imports)]
    use blam_sim::models::models::{RenderModelLayer, RenderModelMaterial};
    #[allow(unused_imports)]
    use blam_tags::render_method::AlphaBlendMode;
    #[allow(unused_imports)]
    use blam_sim::render_methods::render_method_types::Gen3Value;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_lightmap_halo4::DEFAULT_LIGHTING as H4_DEFAULT_VMF;
    #[allow(unused_imports)]
    use blam_render::render::lighting_interface_halo4::h4_frame_value;
    #[allow(unused_imports)]
    use crate::app::model_preview::load::reader::TagReader;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::DepthConvention;
    #[allow(unused_imports)]
    use blam_render::render::render_objects::Halo3LevelObjects;
    #[allow(unused_imports)]
    use blam_sim::objects::object_definitions::Halo3ObjectModel;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_reach::NodeMaps;
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_reach::split_by_node_maps;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_sampler_state_cache::SamplerState;
    #[allow(unused_imports)]
    use blam_tags::math::real_math::Aabb;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::EntryName;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::Instance;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::InstanceLighting;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialId;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshEntry;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshId;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshPart;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::PartKind;
    #[allow(unused_imports)]
    use blam_render::render::render_objects::RegionMask;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::SortPoint;
    #[allow(unused_imports)]
    use blam_tags::tag_file_backends::TagSource;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::{DrawableTags, PickId};

    /// Diagnostic for the over-lit H2AMP vehicles: ca_relic's scorpion and
    /// warthog, the rule that lit each (`Halo4LightingSource`), its sample,
    /// and the lobes and SH it binds. It prints only.
    #[test]
    fn h2amp_relic_vehicle_lighting_sources() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo4::Halo4ObjectLightingSampler;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        if !tags.join("levels/sway/ca_relic/ca_relic.scenario").exists() {
            eprintln!("BLAM_TEST_H2AEK unset, skipped");
            return;
        }
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2Amp, &crate::core::bundled::locate_definitions_root());
        let level = level_load(&provider, "levels\\sway\\ca_relic\\ca_relic", None, &CreationOptions::default()).expect("ca_relic loads");
        let sampler = Halo4ObjectLightingSampler::load(&level, &provider);
        for (created, object) in level.objects.iter().enumerate() {
            let Some(p) = level.scenario.placements.get(object.placement as usize) else { continue };
            let Some(definition) = &p.definition else { continue };
            if !(definition.path.contains("scorpion") || definition.path.contains("warthog")) {
                continue;
            }
            let Some(light) = sampler.sample(&level, created as u32) else { continue };
            let s = light.sample.as_ref();
            println!(
                "vehicle {} at ({:.2}, {:.2}, {:.2}): source {:?}; sample at {:?} normal {:?} pure probe {:?} bsp {:?}; vmf {:?}; sh dc {:?}",
                definition.path,
                p.position.x,
                p.position.y,
                p.position.z,
                light.source,
                s.map(|s| (s.position.x, s.position.y, s.position.z)),
                s.map(|s| s.normal),
                s.map(|s| s.pure_air_probe),
                s.and_then(|s| s.bsp),
                light.vmf,
                light.sh.map(|c| c[0]),
            );
        }
    }

    /// H2AMP's `initial_spawn_point` (the user's ca_relic shore, which
    /// Sapien draws blue): one change colour, whose only weighted initial
    /// permutation is blue. It reaches `ps_material_object_parameters[0]`
    /// as blue with w 1. The control is the second slot, which the object
    /// lacks: white with w 0.
    #[test]
    fn h2amp_spawn_points_take_their_blue_change_color() {
        use blam_sim::render_methods::material_submit_halo4::object_parameters;
        use blam_sim::objects::object_change_colors::definition_change_colors;
        use blam_sim::objects::object_definitions::halo3_object_definition;
        use blam_tags::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2Amp) else { return };
        let provider = crate::core::source::store::source_tags(source, GameId::Halo2Amp, &crate::core::bundled::locate_definitions_root());
        let reference = blam_tags_definitions::runtime::TagReference { group: Some(u32::from_be_bytes(*b"scen")), path: "objects\\multi\\spawning\\initial_spawn_point".into() };
        let (definition, _) = halo3_object_definition(&provider, &reference, &mut Vec::new()).expect("the spawn point reads");
        assert_eq!(definition.change_colors.len(), 1);
        let colors = definition_change_colors(Some(&definition), "", None);
        let blue = [0.095_307_47, 0.215_860_5, 0.527_115_1];
        assert!(colors[0].iter().zip(blue).all(|(a, b)| (a - b).abs() < 1e-4), "primary {:?}", colors[0]);
        let parameters = object_parameters(colors, definition.change_colors.len() as u8);
        assert!(parameters[0][2] > parameters[0][0] * 4.0 && parameters[0][3] == 1.0, "blue, counted: {:?}", parameters[0]);
        assert_eq!(parameters[1], [1.0, 1.0, 1.0, 0.0], "control: an absent slot stays white, uncounted");
        assert_eq!(object_parameters(colors, 0)[0], [1.0, 1.0, 1.0, 0.0], "control: uncounted, as the level drew it before");
    }

    /// F15 H2A-VEH: ca_relic's scorpion from the user's Sapien camera (shot
    /// 428, camera (36.21, −0.70, −0.46)). There its hull reads 45–51 in
    /// luma beside ground at 48–59: a ratio of 0.8–1.0. Its `srf_pbr`
    /// reflection now takes the BSP's cube, so the ratio must stay under 1.5.
    /// The control is the same pixels with the material's own
    /// `sk_test_cubemap` bound (near white, alpha 1, so ×11): it must sit
    /// clearly above Sapien's band, over the same 1.5.
    #[cfg(target_os = "macos")]
    #[test]
    fn h2amp_relic_scorpion_is_lit_like_sapien() {
        use blam_render::cache::{Budget, ResourceCaches};
        use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
        use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
        use blam_render::render::render_layer_filter::{LevelLayers, layered_frame};
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render::LevelMoment;
        use blam_render::render::render::advance_level;
        use blam_render::render::render::draw_until_ready;
        use blam_render::render::render::scene_at;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::main::main_game::{LevelRequest, load_level};
        use blam_tags::game::GameId;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        const SIZE: [u32; 2] = [1476, 946];
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        if !tags.join("levels/sway/ca_relic/ca_relic.scenario").exists() {
            eprintln!("BLAM_TEST_H2AEK unset, skipped");
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("h2amp_relic_scorpion_is_lit_like_sapien") else { return };
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_relic\\ca_relic".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("ca_relic loads");
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z) = (36.21, -0.70, -0.46);
        (camera.yaw, camera.pitch) = (-0.12, -0.30);
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::Halo2Amp), None, SIZE);
        let shoot = |own: bool| -> Vec<u8> {
            blam_render::render_methods::render_method_submit_halo4::OWN_REFLECTION.with(|c| c.set(own));
            // Fresh caches: no bind group of the other binding is kept.
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let mut state = CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut state);
            advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
            let timed = scene_at(&loaded.scene.scene, 0.0);
            let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            let targets = SceneTargets::new(gpu, SIZE);
            let stats = draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &camera.view(SIZE), &targets);
            blam_render::render_methods::render_method_submit_halo4::OWN_REFLECTION.with(|c| c.set(false));
            assert_eq!(stats.draws_waiting, 0, "the frame drew whole");
            read_back_rgba8(gpu, &targets.ldr)
        };
        // Mean of the RGB over 17×17 patches: the hull's deck and treads,
        // and the ground right of the tank.
        let luma = |picture: &[u8], patches: &[(u32, u32)]| -> f32 {
            let mut sum = 0.0;
            let mut n = 0.0;
            for &(cx, cy) in patches {
                for y in cy - 8..=cy + 8 {
                    for x in cx - 8..=cx + 8 {
                        let at = ((y * SIZE[0] + x) * 4) as usize;
                        sum += picture[at..at + 3].iter().map(|&c| f32::from(c)).sum::<f32>() / 3.0;
                        n += 1.0;
                    }
                }
            }
            sum / n
        };
        let hull = [(550, 630), (650, 680), (560, 560)];
        let ground = [(1200, 700), (1300, 820), (1150, 880)];
        let fixed = shoot(false);
        let own = shoot(true);
        let ratio = |picture: &[u8]| luma(picture, &hull) / luma(picture, &ground);
        println!("hull/ground: BSP cube {:.2} (hull {:.1}), own cube {:.2} (hull {:.1})", ratio(&fixed), luma(&fixed, &hull), ratio(&own), luma(&own, &hull));
        assert!(ratio(&fixed) < 1.5, "the scorpion is lit as Sapien lights it: {:.2}", ratio(&fixed));
        assert!(ratio(&own) > 1.5, "control: the test cube floods it white: {:.2}", ratio(&own));
    }
}
