//! Kit tests of `blam_render::decorators::decorators` that read through Baboon's preview (its harness, load and state); the code moved
//! to blam-render and these stay here.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::ShaderId;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetRef;
    #[allow(unused_imports)]
    use blam_sim::decorators::decorator_tag_definitions::DecoratorSet;
    #[allow(unused_imports)]
    use blam_sim::decorators::decorator_tag_definitions::shader::DecoratorShader;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use std::sync::Arc;
    use blam_render::decorators::decorators::*;
    use blam_sim::decorators::decorator_tag_definitions::DecoratorMesh;
    use blam_sim::decorators::decorator_tag_definitions::DecoratorType;
    use blam_sim::decorators::decorator_placement_reach::Layout;
    use blam_sim::decorators::decorator_bake::{decode_position, decode_scale};
    use blam_sim::decorators::decorator_placement::Placement;
    #[cfg(any(target_os = "macos", windows))]
    use blam_tags::game::GameId;

    /// A set of two types: a triangle and a quad (two triangles).
    fn two_types() -> DecoratorSet {
        let triangle = DecoratorMesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            normals: vec![[0.0, -1.0, 0.0]; 3],
            texcoords: vec![[0.0, 0.0]; 3],
            strip: vec![0, 1, 2],
            indices: vec![0, 1, 2],
        };
        let quad = DecoratorMesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0]],
            normals: vec![[0.0, -1.0, 0.0]; 4],
            texcoords: vec![[0.0, 0.0]; 4],
            strip: vec![0, 1, 2, 3],
            indices: vec![0, 1, 2, 2, 1, 3],
        };
        let placement = |type_index: usize, x: f32| Placement {
            type_index,
            position: [x, 2.0, 0.5],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: 1.5,
            motion: 0.25,
            tint: [1.0; 3],
            ground_tint: 0.0,
        };
        DecoratorSet {
            shader: Some(DecoratorShader::WavyDynamicLights),
            types: vec![DecoratorType { mesh_name: "a".into(), ..Default::default() }, DecoratorType { mesh_name: "b".into(), ..Default::default() }],
            meshes: vec![triangle, quad].into(),
            placements: vec![placement(0, 1.0), placement(1, 3.0), placement(1, 5.0)],
            layout: Layout { light: 1.0, ..Default::default() },
            ..Default::default()
        }
    }

    /// The set's placements reach the level layer as one cluster's group:
    /// each instance decodes (the level's `decode_position`, `decode_scale`)
    /// to its placement, its mesh byte the type, and the layer's expansion
    /// repeats each type's triangles per placement. The control: with type
    /// 1 hidden only the triangle's placement is packed.
    #[test]
    fn a_sets_placements_become_the_level_layers_group() {
        let set = two_types();
        let groups = set_groups(&set, &[true, true], false);
        let bsp = &groups.bsps[0];
        let group = &bsp.clusters[0][0];
        assert_eq!(group.count, 3);
        let buffer = &bsp.buffers[0];
        let instance = |k: usize| -> [u8; 16] { buffer[k * 16..k * 16 + 16].try_into().unwrap() };
        let xs: Vec<f32> = (0..3).map(|k| decode_position(&instance(k), group)[0]).collect();
        assert!(xs.iter().zip([1.0, 3.0, 5.0]).all(|(x, want)| (x - want).abs() < 0.01), "{xs:?}");
        assert!((decode_scale(&instance(0)) - 1.5).abs() < 0.03, "{}", decode_scale(&instance(0)));
        assert_eq!([instance(0)[7], instance(1)[7], instance(2)[7]], [0, 1, 1], "the mesh byte is the type");
        let geometry = set_geometry(&set);
        assert_eq!(geometry.subpart_indices, vec![vec![0, 1, 2], vec![3, 4, 5, 5, 4, 6]]);
        let bytes = blam_render::decorators::decorators::expand_group(group, buffer, &geometry).expect("every mesh is there");
        assert_eq!(bytes.len(), (3 + 6 + 6) * blam_render::decorators::decorators::DECORATOR_VERTEX_BYTES as usize);
        // The control: type 1 hidden.
        let only = set_groups(&set, &[true, false], false);
        assert_eq!(only.bsps[0].clusters[0][0].count, 1);
        assert_eq!(only.bsps[0].buffers[0].len(), 16);
        let none = set_groups(&set, &[false, false], false);
        assert!(none.bsps[0].clusters[0].is_empty(), "nothing shown, no group");
    }

    /// ODST's bytes read back through its `SNORM` reading as the rotation
    /// scaled by `√(s/2)`; the control: Halo 3's bytes read that way are not.
    #[test]
    fn odst_groups_carry_signed_quaternions() {
        let mut set = two_types();
        let (h, axis) = ((-100.0f32).to_radians() / 2.0, [-0.6f32, 0.0, 0.8]);
        let q = [axis[0] * h.sin(), axis[1] * h.sin(), axis[2] * h.sin(), h.cos()];
        set.placements[0].rotation = q;
        let want = q.map(|c| c * (1.5f32 / 2.0).sqrt());
        let snorm = |bytes: &[u8]| -> Vec<f32> { bytes.iter().map(|&b| (f32::from(b as i8) / 127.0).max(-1.0)).collect() };
        let odst = set_groups(&set, &[true, true], true);
        let got = snorm(&odst.bsps[0].buffers[0][8..12]);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.03), "{got:?} vs {want:?}");
        let halo3 = set_groups(&set, &[true, true], false);
        let control = snorm(&halo3.bsps[0].buffers[0][8..12]);
        assert!(control.iter().zip(want).any(|(g, w)| (g - w).abs() > 0.3), "the control: {control:?}");
    }

    /// The set's fade with the Distance card's fade on, whole with it off;
    /// the shader index is Halo 3's, and Reach's options have none.
    #[test]
    fn the_inputs_follow_the_set_and_the_card() {
        let mut set = two_types();
        set.fade_range = Some([12.0, 14.0]);
        set.layout.fade = true;
        let faded = set_inputs(&set, 4).sets[0].definition.clone().unwrap();
        assert_eq!((faded.start_fade, faded.end_fade, faded.render_shader), (12.0, 14.0, 4));
        set.layout.fade = false;
        let whole = set_inputs(&set, 4).sets[0].definition.clone().unwrap();
        assert_eq!((whole.start_fade, whole.end_fade), (WHOLE, WHOLE), "the control: the card's fade off");
        assert_eq!(render_shader_index(DecoratorShader::WavyDynamicLights), Some(4));
        assert_eq!(render_shader_index(DecoratorShader::SolidMesh), None);
    }

    /// The frame: clear, the decorators into the albedo and normal targets,
    /// the copy into the lit target, the composite into the LDR target. The
    /// control: without the copy stage nothing the decorators write reaches
    /// the lit target the composite reads.
    #[test]
    fn the_frame_copies_the_decorators_into_the_lit_target() {
        let decorator = blam_render::decorators::decorators::decorator_stage(&targets()).stage;
        let frame = decorator_set_frame(std::slice::from_ref(&decorator), ShaderId(1), ShaderId(2), [0.0; 3]);
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["halo3 decorator set clear", "halo3 decorators", blam_render::render::views::render_player_view::ALBEDO_COPY, "composite"]);
        assert_eq!(frame.stages[1].targets.color, vec![ALBEDO, NORMAL]);
        assert_eq!(frame.stages[1].stencil_reference, 32);
        let writes_hdr_after_decorators = frame.stages[2..].iter().any(|stage| stage.targets.color.contains(&TargetRef::Hdr) && stage.targets.inputs.contains(&ALBEDO));
        assert!(writes_hdr_after_decorators);
        let without: Vec<&StageDesc> = frame.stages.iter().filter(|stage| stage.name != blam_render::render::views::render_player_view::ALBEDO_COPY).collect();
        assert!(!without.iter().any(|stage| stage.targets.color.contains(&TargetRef::Hdr) && stage.targets.inputs.contains(&ALBEDO)), "the control");
    }

    /// The object view's GL-form depth folded into the level's form:
    /// `(z/w + 1)/2` of the GL form; the control, a view already direct, is
    /// left as it is.
    #[test]
    fn the_direct_view_folds_the_gl_depth() {
        use blam_sim::camera::orbiting_camera::OrbitProjection;
        use blam_sim::render::render_view::DepthConvention;
        let camera = OrbitProjection { center: [1.0, -2.0, 0.5], scale: 1.7, yaw: 0.6, pitch: -0.3, clip_scale: [0.4, 0.7], clip_offset: [0.1, -0.05], depth_scale: 0.02, depth_map: [0.9, -0.1], perspective: 0.08 };
        let gl = View::of_orbit(&camera, [64, 64]);
        assert_eq!(gl.depth, DepthConvention::GlFixup);
        let direct = direct_view(&gl);
        let point = camera.center;
        let [_, _, gz, gw] = gl.clip(point);
        let [_, _, dz, dw] = direct.clip(point);
        assert!((dz / dw - (gz / gw + 1.0) * 0.5).abs() < 1e-5, "the fix-up folded in");
        assert_eq!(direct_view(&direct).projection, direct.projection, "the control: a direct view stays");
    }

    /// The wind constants follow the frame's clock while the set sways and
    /// hold at the start when it does not; without a wind `wind_data2.w` is
    /// the time the wavy shader waves by.
    #[test]
    fn the_clock_writes_the_wind_at_the_frames_time() {
        let swaying = DecoratorClock::new(None, true);
        swaying.set_time(2.5);
        assert_eq!(swaying.constants()[1][3], 2.5);
        let still = DecoratorClock::new(None, false);
        still.set_time(2.5);
        assert_eq!(still.constants()[1][3], 0.0, "the control: Sway off holds it");
    }

    /// The kit's Isolation dead grass (`BLAM_TEST_H3EK`), loaded as the
    /// panel loads it, builds as its object draw: a group instance and
    /// material per cluster group, the decorator stage, no note. The object
    /// view routes the frame to it with Game Shaders on; the control, Game
    /// Shaders off, draws plainly. And a frame of no set is no decorator draw.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_kit_halo3_set_builds_its_object_draw() {
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::harness::kit::kit_preview;
        use blam_sim::tag_files::test_kits::kit_root;
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_render::render::views::render_object_view_draws::build_object_draws;
        use crate::app::model_preview::state::ModelPreviewState;
        let (Some(root), Some(source)) = (kit_root(GameId::Halo3), kit_source(GameId::Halo3)) else { return };
        let mut data = kit_preview(&root, GameId::Halo3, "levels\\shared\\decorators\\outskirts_tall_grass\\isolation_deadgrass", "decorator_set", *b"dctr");
        data.set_textures(Vec::new(), true);
        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(400.0, 300.0));
        let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let built = halo3_decorator_set_draw(&crate::app::model_preview::load::render_host::render_host(), &source, &frame).expect("a decorator set").expect("it builds");
        eprintln!("{} instances, notes {:?}", built.scene.instances.len(), built.notes);
        assert!(!built.scene.instances.is_empty(), "the groups are placed: {:?}", built.notes);
        assert!(built.notes.is_empty(), "{:?}", built.notes);
        assert_eq!(built.scene.materials.len(), built.scene.instances.len(), "a material per group");
        assert!(built.layer_stages().iter().any(|stage| stage.name == "halo3 decorators"));
        let (draws, notes) = build_object_draws(&crate::app::model_preview::load::render_host::render_host(), Some(&source), &frame, &[]).expect("the draws build");
        assert_eq!(draws[0].name(), "Halo 3 decorators", "{notes:?}");
        let off_state = {
            let mut off_state = ModelPreviewState { game_shaders: false, ..ModelPreviewState::default() };
            crate::app::model_preview::selection::reset_model_preview_selection(&mut off_state, &data, crate::app::model_preview::selection::default_variant_index(&data));
            off_state
        };
        let off = build_frame(&data, &off_state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let (plain, _) = build_object_draws(&crate::app::model_preview::load::render_host::render_host(), Some(&source), &off, &[]).expect("the draws build");
        assert_eq!(plain[0].name(), "plain", "the control: Game Shaders off");
        let mut bare = (*frame.preview).clone();
        bare.decorators = None;
        let bare_frame = blam_render::render::render::ModelGpuFrame { preview: Arc::new(bare), ..frame.clone() };
        assert!(halo3_decorator_set_draw(&crate::app::model_preview::load::render_host::render_host(), &source, &bare_frame).is_none(), "the control: no set, no decorator draw");
    }
}
