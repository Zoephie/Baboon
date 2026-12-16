//! Halo 4's instance imposters: the kit tests that read through Baboon's kits. The draw is blam-render's `structures::structure_instance_imposters_halo4`.
//!
//! Test host only.

#![cfg(test)]

mod tests {
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_halo4::*;
    #[allow(unused_imports)]
    use std::collections::HashMap;
    #[allow(unused_imports)]
    use std::sync::Arc;
    #[allow(unused_imports)]
    use blam_sim::structures::structure_instance_imposters_reach::{InstanceImposter, InstanceImposterKind, LevelInstanceImposters};
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::h4_stencil_mode;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::share_slot_samplers;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::translated_pass;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::ALBEDO_TARGET;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::H4Slot;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::NORMAL_TARGET;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    #[allow(unused_imports)]
    use blam_sim::render_methods::render_method_types::Gen3Value;
    #[allow(unused_imports)]
    use blam_render::render::lighting_interface_halo4::h4_frame_value;
    #[allow(unused_imports)]
    use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::h4_explicit_path;
    #[allow(unused_imports)]
    use crate::app::model_preview::load::reader::TagReader;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::BitmapSource;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::constant_texture;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MemberValue;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::write_member;
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_reach::IMPOSTER_SELECT;
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_reach::IMPOSTER_STENCIL_REFERENCE;
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_reach::ImposterSelection;
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_reach::ImpostersPlaced;
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_reach::imposter_layout;
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_reach::place_imposters;
    #[allow(unused_imports)]
    use blam_render::structures::structure_instance_imposters_reach::try_imposter_layout;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CullKey;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_sampler_state_cache::Filter;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::PassState;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_sampler_state_cache::SamplerState;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::ShaderId;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::DrawContext;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::EntryName;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialId;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialPasses;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::PassRef;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::VertexKind;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetRef;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::PassFilter;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::Select;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageKind;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageView;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetSet;
    #[allow(unused_imports)]
    use blam_shade::interface::{TextureKind as InterfaceTextureKind, WgpuInterface};
    #[allow(unused_imports)]
    use blam_tags::tag_file_backends::TagSource;

    use crate::app::model_preview::harness::kit::kit_source;
    use blam_tags::game::GameId;
    use blam_shade::hlsl::naga_check::naga_check;

    /// With `BLAM_TEST_H4EK`: `ca_warhouse`'s imposters place with their
    /// materials (none left out), a view from far outside shows them and a
    /// view at an imposter's own instance does not show it (the control).
    #[test]
    fn warhouse_imposters_place_and_show_from_afar() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_sim::structures::structure_instance_imposters_reach::instance_imposters_load;
        use blam_tags::math::RealPoint3d;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("warhouse_imposters_place_and_show_from_afar: kit skipped (no Halo 4 kit)");
            return;
        };
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
        let scenario = "levels\\multi\\ca_warhouse\\ca_warhouse";
        let provider = crate::core::source::store::loose_tags(&tags, blam_tags::game::GameId::Halo4, &crate::core::bundled::locate_definitions_root());
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        let found = instance_imposters_load(&provider, &level);
        let mut scene = Scene::default();
        let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let (imposters, built) = h4_imposters_layer(&mut scene, &found, &source, &mut shaders);
        println!("ca_warhouse imposters: {:?}; notes {:?}", built.placed, built.notes);
        assert!(built.placed.imposters > 100 && built.placed.notes.is_empty(), "{:?}", built.placed);
        assert_eq!(built.placed.rainbow_boxes, 0);
        let bounds = scene.meshes.iter().fold(blam_tags::math::real_math::Aabb::EMPTY, |b, m| b.union(m.desc.bounds));
        let (centre, radius) = (bounds.center(), bounds.radius());
        let camera = |at: [f32; 3]| {
            let d: [f32; 3] = std::array::from_fn(|k| centre[k] - at[k]);
            let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
            FlyingCamera { position: RealPoint3d { x: at[0], y: at[1], z: at[2] }, yaw: d[1].atan2(d[0]), pitch: (d[2] / length).asin(), fov_y: 1.2, speed: 1.0 }.view([640, 360])
        };
        // Past every transition distance from anywhere in the level.
        let farthest = imposters.selection.entries.iter().map(|e| e.imposter.transition_distance).fold(0.0f32, f32::max);
        let off = farthest + 2.0 * radius;
        let far = camera([centre[0] + off * 0.9, centre[1], centre[2] + off * 0.43]);
        let shown = imposters.selection.visible(&far);
        let total = imposters.selection.entries.len();
        println!("ca_warhouse from {off} wu: {} of {total} imposters shown (farthest transition {farthest})", shown.len());
        assert!(shown.len() * 10 >= total * 9, "{} of {total} shown from past every transition distance", shown.len());
        let entry = &imposters.selection.entries[0];
        let near = camera(entry.imposter.world_center);
        assert!(!imposters.selection.visible(&near).iter().any(|(i, _)| *i == entry.scene), "an imposter shows at its own instance");
    }

    /// With `BLAM_TEST_H4EK`: explicit 117 is the kit's
    /// `render_instance_imposter`, and both techniques translate, link and
    /// validate in naga on the imposter pass; a technique the file lacks is
    /// refused (the control).
    #[test]
    fn halo4_instance_imposter_passes_validate_in_naga() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_instance_imposter_passes_validate_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        for technique in ["_default", "albedo"] {
            let (pass, interface, stages, path) = h4_imposter_pass(&mut shaders, &source, technique).unwrap_or_else(|e| panic!("{technique}: {e}"));
            eprintln!("NOTE explicit {INSTANCE_IMPOSTER_EXPLICIT} {technique}: {path}, {} block bytes, {} textures", interface.block.as_ref().map_or(0, |b| b.size), interface.textures.len());
            assert!(path.contains("render_instance_imposter"), "explicit {INSTANCE_IMPOSTER_EXPLICIT} is {path}");
            assert_eq!(pass.layout, imposter_layout().id());
            for stage in &stages {
                let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Glsl { source, fragment } = &stage.source else { continue };
                let kind = if *fragment { blam_shade::hlsl::emit::Stage::Pixel } else { blam_shade::hlsl::emit::Stage::Vertex };
                if let Err(e) = naga_check(source, kind) {
                    panic!("{technique}: {e}");
                }
            }
        }
        assert!(h4_imposter_pass(&mut shaders, &source, "no_such_technique").is_err());
    }

    /// With the H2AMP kit, at the user's ca_sanctuary cameras (game field
    /// of view, every layer on). (1) From (−31, 22.04, 4.68) the instance
    /// imposters, read in memory order, draw the cliffs' rock and the
    /// foliage cards: few of the pixels they cover are blue. The control
    /// swaps each imposter vertex's colour to D3DCOLOR order (the old
    /// upload). Its imposters turn blue (the user's blue rocks), and its
    /// cards turn into striped slats. (2) From (−1.96, −7.40, 4.75) the
    /// plasma grenades' object imposters (and their bloom) draw no saturated red. The control
    /// sets each record's diffuse `.w` to 1, which is what the old `float3`
    /// upload fed H2AMP's `.abgr`, and the red dots come back.
    #[test]
    fn ca_sanctuary_imposters_draw_their_own_colours() {
        use blam_render::cache::{Budget, ResourceCaches};
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::render::render_objects_halo4::imposters::{ObjectImposterPacking, object_imposter_layout_for};
        use blam_render::rasterizer::{SceneTargets, read_back_rgba8};
        use blam_render::render::render_layer_filter::{LevelLayers, layered_frame, visible_level_layered};
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render::LevelMoment;
        use blam_render::render::render::advance_level;
        use blam_render::render::render::draw_until_ready;
        use blam_render::render::render::scene_at;
        use blam_render::main::main_game::{LevelRequest, LoadedLevel, load_level};
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_tags::math::RealPoint3d;
        // The user's picture size: the grenades are a few pixels across.
        const SIZE: [u32; 2] = [1476, 946];
        let game = GameId::Halo2Amp;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join("levels/sway/ca_sanctuary/ca_sanctuary.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("ca_sanctuary_imposters_draw_their_own_colours") else { return };
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_sanctuary\\ca_sanctuary".to_owned(),
            document: None,
            selection: None,
        };
        let mut loaded: LoadedLevel = Arc::into_inner(load_level(request).expect("ca_sanctuary loads")).expect("the test holds the only reference to the level");
        let camera = |p: [f32; 3], yaw: f32, pitch: f32| FlyingCamera {
            position: RealPoint3d { x: p[0], y: p[1], z: p[2] },
            yaw,
            pitch,
            fov_y: crate::app::model_preview::next::host::input::level_fov_y(Some(game), None, SIZE),
            speed: 1.0,
        };
        // The still from `camera`, without the stage `drop` when named.
        let shoot = |loaded: &LoadedLevel, camera: &FlyingCamera, drop: Option<&str>| -> Vec<[u8; 4]> {
            let mut walk = CameraClusterState::default();
            let visible = visible_level_layered(&loaded.level, &loaded.scene, camera, SIZE, false, &mut walk, LevelLayers::ALL_ON);
            advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(0.0));
            let scene = scene_at(&loaded.scene.scene, 0.0);
            let mut frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            if let Some(name) = drop {
                let before = frame.stages.len();
                frame.stages.retain(|s| s.name != name);
                assert!(frame.stages.len() < before, "the frame has a stage {name:?}");
            }
            let targets = SceneTargets::new(gpu, SIZE);
            let mut caches = ResourceCaches::new(gpu, Budget::default());
            let stats = draw_until_ready(gpu, &frame, &scene, &visible.visible, &mut caches, &camera.view(SIZE), &targets);
            assert_eq!(stats.draws_waiting, 0, "every draw ready");
            read_back_rgba8(gpu, &targets.ldr).as_chunks::<4>().0.to_vec()
        };
        // The pixels `stage` changes (its draws and their bloom: they differ
        // when it is dropped), and how many of those it makes `wrong`.
        let count = |loaded: &LoadedLevel, camera: &FlyingCamera, stage: &str, wrong: &dyn Fn([u8; 4]) -> bool| {
            let whole = shoot(loaded, camera, None);
            let without = shoot(loaded, camera, Some(stage));
            let drawn: Vec<([u8; 4], [u8; 4])> = whole.iter().zip(&without).filter(|(a, b)| a != b).map(|(a, b)| (*a, *b)).collect();
            // A pixel `wrong` picks only with the stage: a lamp already red
            // without it (the doorway's orange light, whose glow the stage
            // nudges) is not the stage's.
            (drawn.len(), drawn.iter().filter(|(a, b)| wrong(*a) && !wrong(*b)).count())
        };
        let blue = |p: [u8; 4]| i32::from(p[2]) > i32::from(p[0]) + 20 && p[2] > p[1];
        let red = |p: [u8; 4]| p[0] > 160 && i32::from(p[0]) > 2 * i32::from(p[1]).max(i32::from(p[2]));
        // Rewrites every mesh on `layout` with `edit` over each record.
        let rewrite = |loaded: &mut LoadedLevel, layout: &blam_render::rasterizer::rasterizer_vertex_definitions::VertexLayout, edit: &dyn Fn(&mut [u8])| {
            let (id, stride) = (layout.id(), layout.stride);
            let mut meshes = 0;
            let level_scene = Arc::get_mut(&mut loaded.scene).expect("the test holds the only reference to the level scene");
            for mesh in &mut level_scene.scene.meshes {
                if mesh.desc.layout.id() != id {
                    continue;
                }
                let mut bytes = mesh.desc.vertices.to_vec();
                bytes.chunks_exact_mut(stride as usize).for_each(edit);
                mesh.desc.vertices = Arc::from(bytes);
                meshes += 1;
            }
            meshes
        };

        let instance_layout = imposter_layout();
        let object_layout = object_imposter_layout_for(ObjectImposterPacking::Halo2Amp).expect("the H2AMP layout");

        // (1) The instance imposters.
        let slats = camera([-31.0, 22.04, 4.68], -0.58, 0.11);
        let (drawn, blue_px) = count(&loaded, &slats, "instance imposters", &blue);
        println!("instance imposters from (-31, 22.04, 4.68): {drawn} px, {blue_px} blue");
        assert!(drawn > 2000, "the imposters draw ({drawn} px)");
        let swapped = rewrite(&mut loaded, &instance_layout, &|record| record.swap(16, 18));
        assert!(swapped > 0, "the level has imposter meshes");
        let (control_drawn, control_blue) = count(&loaded, &slats, "instance imposters", &blue);
        println!("control, D3DCOLOR order: {control_drawn} px, {control_blue} blue");
        rewrite(&mut loaded, &instance_layout, &|record| record.swap(16, 18));
        assert!(blue_px * 10 < drawn, "{blue_px} of {drawn} imposter px are blue");
        assert!(control_blue > 2 * blue_px + 1000, "control: read as D3DCOLOR the imposters turn blue ({control_blue} of {control_drawn} px, against {blue_px})");

        // (2) The plasma grenades' object imposters.
        let grenades = camera([-1.96, -7.40, 4.75], 0.4, -0.05);
        let (drawn, red_px) = count(&loaded, &grenades, "object imposters", &red);
        println!("object imposters from (-1.96, -7.40, 4.75): {drawn} px, {red_px} saturated red");
        assert!(drawn > 0, "the grenades' imposters draw");
        let edited = rewrite(&mut loaded, &object_layout, &|record| record[40..44].copy_from_slice(&1.0f32.to_le_bytes()));
        assert!(edited > 0, "the level has H2AMP object imposter meshes");
        let (control_drawn, control_red) = count(&loaded, &grenades, "object imposters", &red);
        println!("control, the old float3 upload: {control_drawn} px, {control_red} saturated red");
        assert!(red_px <= 2, "the grenades' imposters draw {red_px} saturated red px");
        assert!(control_red >= 10 && control_red > 4 * red_px, "control: diffuse .w = 1 draws them red ({control_red} of {control_drawn} px, against {red_px})");
    }
}
