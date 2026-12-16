//! Kit tests of `blam_render::decorators::decorators` that read through Baboon's preview (its harness, load and state); the code moved
//! to blam-render and these stay here.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_render::decorators::decorators::decorator_layout;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Decorator;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Shaders;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CullKey;
    #[allow(unused_imports)]
    use blam_render::render::camera_fx_settings::read_exposure;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_vertex_definitions::VertexFormat;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_vertex_definitions::VertexLayout;
    #[allow(unused_imports)]
    use blam_sim::decorators::decorator_bake::DecoratorGroup;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_sim::visibility::visibility_collection::DistanceFade;
    #[allow(unused_imports)]
    use blam_sim::visibility::visibility_collection::FadeRange;
    use blam_render::decorators::decorators::*;
    use blam_sim::decorators::decorator_bake::{decode_position, decode_scale, encode_instance};
    use blam_tags::math::{RealPoint2d, RealPoint3d, RealQuaternion, RealVector3d};
    use blam_tags::render_model::DecoratorSubpartGeometry;
    use blam_tags::render_model::RenderVertex;

    fn geometry() -> DecoratorSubpartGeometry {
        let v = |x: f32, z: f32| RenderVertex {
            position: RealPoint3d { x, y: 0.0, z },
            texcoord: RealPoint2d { x, y: z },
            normal: RealVector3d { i: 0.0, j: -1.0, k: 0.0 },
            tangent: RealVector3d::default(),
            binormal: RealVector3d::default(),
            node_indices: [0; 4],
            node_weights: [0.0; 4],
            lightmap_texcoord: RealPoint2d::default(),
            vert_color: RealVector3d::default(),
            texcoord1: blam_tags::math::RealPoint2d::ZERO,
        };
        // Mesh 0: one triangle; mesh 1: two.
        DecoratorSubpartGeometry { vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(0.0, 1.0), v(1.0, 1.0)], subpart_indices: vec![vec![0, 1, 2], vec![0, 1, 2, 2, 1, 3]] }
    }

    /// Each instance repeats its own mesh's triangles, and every vertex
    /// carries the instance's 16 bytes; the shader's decode of them (E-G's
    /// `decode_position`, `decode_scale`, the mesh byte as `w / 256`) gives
    /// back the instance; an instance naming a mesh the model lacks spoils
    /// the group.
    #[test]
    fn a_group_expands_to_its_instances_meshes() {
        let group = DecoratorGroup { count: 2, byte_offset: 16, bounds_min: [10.0, 20.0, 30.0], bounds_scale: [0.01; 3], ..Default::default() };
        let q = RealQuaternion { i: 0.0, j: 0.0, k: 0.0, w: 1.0 };
        let a = encode_instance([11.0, 21.0, 31.0], group.bounds_min, group.bounds_scale, 40, 1, q, 1.5, [0.5; 3], 7);
        let b = encode_instance([12.0, 22.0, 32.0], group.bounds_min, group.bounds_scale, 0, 0, q, 0.5, [0.25; 3], 0);
        let mut buffer = vec![0xEE; 16];
        buffer.extend_from_slice(&a);
        buffer.extend_from_slice(&b);
        let bytes = expand_group(&group, &buffer, &geometry()).unwrap();
        let stride = DECORATOR_VERTEX_BYTES as usize;
        assert_eq!(bytes.len(), (6 + 3) * stride, "mesh 1's six corners, then mesh 0's three");
        // The instance back from a vertex: the four floats as `uint16`
        // words (each a whole number below 65536), then the eight bytes.
        let instance_of = |vertex: usize| -> [u8; 16] {
            let at = vertex * stride;
            let mut out = [0u8; 16];
            for k in 0..4 {
                let f = f32::from_le_bytes(bytes[at + 32 + 4 * k..at + 36 + 4 * k].try_into().unwrap());
                assert!(f.fract() == 0.0 && (0.0..65536.0).contains(&f), "{f}");
                out[2 * k..2 * k + 2].copy_from_slice(&(f as u16).to_le_bytes());
            }
            out[8..].copy_from_slice(&bytes[at + 48..at + 56]);
            out
        };
        assert_eq!(instance_of(0), a);
        assert_eq!(instance_of(5), a);
        assert_eq!(instance_of(6), b);
        let p = decode_position(&instance_of(0), &group);
        assert!((p[0] - 11.0).abs() < 0.011 && (p[2] - 31.0).abs() < 0.011, "{p:?}");
        assert!((decode_scale(&instance_of(0)) - 1.5).abs() < 0.03);
        let w = u16::from_le_bytes([instance_of(0)[6], instance_of(0)[7]]);
        assert_eq!((f32::from(w) / 256.0).floor(), 1.0, "the mesh byte is w's integer part");
        // The fourth corner of mesh 1 is vertex 3: (1, 0, 1).
        let x = f32::from_le_bytes(bytes[5 * stride..5 * stride + 4].try_into().unwrap());
        let z = f32::from_le_bytes(bytes[5 * stride + 8..5 * stride + 12].try_into().unwrap());
        assert_eq!((x, z), (1.0, 1.0));
        let mut broken = buffer.clone();
        broken[16 + 7] = 9;
        assert!(expand_group(&group, &broken, &geometry()).is_none(), "mesh 9 is not in the model");
        let short = DecoratorGroup { count: 3, ..group };
        assert!(expand_group(&short, &buffer, &geometry()).is_none(), "an instance past the buffer");
    }

    /// ODST's quaternion bytes are signed (`odst_encode_instance`, the
    /// game's `0x140502CA0`) and its declaration reads them `SNORM`: read
    /// so, an instance at scale 1.5 turned by a quaternion with negative
    /// components gives back `|q|² = s/2` and its rotation's signs. The
    /// control: the same bytes through Halo 3's `UNORM` reading (what ODST
    /// drew with before) turn the negative component positive.
    #[test]
    fn odst_reads_its_signed_quaternion_bytes() {
        use blam_sim::decorators::decorator_build_odst::odst_encode_instance;
        use blam_tags::math::RealQuaternion;
        let odst = decorator_layout_for(true);
        let halo3 = decorator_layout_for(false);
        let format = |l: &VertexLayout| l.attributes.iter().find(|a| a.offset == 48).unwrap().format;
        assert_eq!(format(&odst), VertexFormat::Snorm8x4);
        assert_eq!(format(&halo3), VertexFormat::Unorm8x4, "Halo 3 keeps its reading");
        assert_eq!(odst.stride, halo3.stride);
        // A turn of −100° about (−0.6, 0.0, 0.8), w > 0.
        let (h, axis) = ((-100.0f32).to_radians() / 2.0, [-0.6f32, 0.0, 0.8]);
        let q = RealQuaternion { i: axis[0] * h.sin(), j: axis[1] * h.sin(), k: axis[2] * h.sin(), w: h.cos() };
        let scale = 1.5;
        let bytes = odst_encode_instance([0.0; 3], [0.0; 3], [1.0; 3], 0, 0, q, scale, [1.0; 3], 0);
        // wgpu's Snorm8: max(b / 127, −1); Unorm8: b / 255.
        let snorm: Vec<f32> = bytes[8..12].iter().map(|&b| (f32::from(b as i8) / 127.0).max(-1.0)).collect();
        let unorm: Vec<f32> = bytes[8..12].iter().map(|&b| f32::from(b) / 255.0).collect();
        let norm2 = |v: &[f32]| v.iter().map(|c| c * c).sum::<f32>();
        let want = [q.i, q.j, q.k, q.w].map(|c| c * (scale / 2.0f32).sqrt());
        assert!((norm2(&snorm) - scale / 2.0).abs() < 0.03, "|q|² = s/2: {snorm:?}");
        for (got, want) in snorm.iter().zip(want) {
            assert!((got - want).abs() < 0.03, "{snorm:?} vs {want:?}");
        }
        // The control: the unsigned reading loses the negative component
        // (k ≈ −0.61 reads ≈ +0.74), so the rotation is another one.
        assert!(want.iter().any(|&c| c < -0.3), "the case has a negative component: {want:?}");
        let worst = unorm.iter().zip(want).map(|(u, w)| (u - w).abs()).fold(0.0f32, f32::max);
        assert!(worst > 0.5, "the control: the unsigned reading is not the rotation: {unorm:?} vs {want:?}");
    }

    #[test]
    fn the_layout_reads_the_instance_as_the_pc_shader_does() {
        let layout = decorator_layout();
        let end = layout.attributes.iter().map(|a| a.offset + a.format.size()).max().unwrap();
        assert_eq!(end, DECORATOR_VERTEX_BYTES);
        let position = layout.attributes.iter().find(|a| a.offset == 32).unwrap();
        assert_eq!(position.format, VertexFormat::Float32x4, "instance_position_int, fed as floats");
        // The words keep their values (not normalised, not signed).
        let mut instance = [0u8; 16];
        instance[..8].copy_from_slice(&[0xFF, 0xFF, 0x00, 0x80, 0x01, 0x00, 0x28, 0x01]);
        let words = instance_words(&instance);
        let float = |k: usize| f32::from_le_bytes(words[4 * k..4 * k + 4].try_into().unwrap());
        assert_eq!([float(0), float(1), float(2), float(3)], [65535.0, 32768.0, 1.0, 296.0]);
    }

    /// Riverworld's decorators near the first player spawn (F8-FOLIAGE,
    /// where they drew black): the colour each instance carries
    /// (`TEXCOORD3`, the bake's RGBE, read back as the shader reads it) is
    /// light, not black, for nearly every instance; the black came from the
    /// frame, which did not copy the albedo target (where the decorators
    /// write their lit colour) into the lit target
    /// (`level_frame::albedo_copy_shader`). The control: the RGBE decode
    /// of a zero colour is black, so the check can fail.
    #[test]
    fn riverworld_decorators_carry_light_at_the_spawn() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        use blam_tags::math::floating_point_tools::decode_rgbe;
        const SPAWN: [f32; 3] = [78.09, -56.76, 2.18];
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let scenario = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !scenario.is_file() {
            crate::core::test_kits::skip_missing_kit_file("halo3_mcc", &scenario);
            return;
        }
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\riverworld\\riverworld".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("riverworld loads");
        let decorators = &loaded.assembly.as_ref().expect("a Halo 3 assembly").decorators;
        let (mut all, mut all_lit, mut near, mut near_lit) = (0usize, 0usize, 0usize, 0usize);
        for bsp in &decorators.bsps {
            for group in bsp.clusters.iter().flatten() {
                let Some(buffer) = bsp.buffers.get(usize::from(group.buffer)) else { continue };
                let Ok(base) = usize::try_from(group.byte_offset) else { continue };
                let d = (0..3).map(|k| (group.center[k] - SPAWN[k]).powi(2)).sum::<f32>().sqrt();
                for i in 0..usize::from(group.count) {
                    let at = base + 16 * i;
                    let Some(colour) = buffer.get(at + 12..at + 16) else { continue };
                    let light = decode_rgbe([colour[0], colour[1], colour[2], colour[3]]);
                    let lit = light.iter().copied().fold(0.0f32, f32::max) > 1e-3;
                    all += 1;
                    all_lit += usize::from(lit);
                    if d < 60.0 + group.radius {
                        near += 1;
                        near_lit += usize::from(lit);
                    }
                }
            }
        }
        println!("riverworld decorators: {all_lit} of {all} lit; within 60 wu of the spawn {near_lit} of {near}");
        assert_eq!(decode_rgbe([0; 4]), [0.0; 3], "the control: a zero colour decodes black");
        assert!(near > 0, "riverworld has decorators near its first spawn");
        assert!(near_lit * 10 >= near * 9, "decorators near the spawn decode black: {near_lit} of {near} lit");
        assert!(all_lit * 10 >= all * 9, "decorators decode black: {all_lit} of {all} lit");
    }

    /// Every decorator shader's block names the vertex decompression by
    /// the macros' targets (`Position_Compression_Scale`, ...), and the
    /// group's constants hold them there: the × 2 the quaternion's
    /// `√(scale/2)` needs reaches the shader, so a decorator draws at its
    /// placement's scale (cyberdyne's rope coils had drawn at half size,
    /// sunk into the floor). The control: the macro names the constants
    /// were held under before are members of no decorator block, so values
    /// held there bind nothing.
    #[test]
    fn decorator_constants_bind_the_blocks_members() {
        use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Explicit;
        use blam_sim::tag_files::test_kits::kit_root;
        use crate::app::model_preview::harness::kit::kit_source_at;
        use blam_tags::game::GameId;
        let Some(root) = kit_root(GameId::Halo3) else {
            return;
        };
        let source = kit_source_at(&root, GameId::Halo3);
        let mut shaders = Halo3Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let model = DecoratorSetModel {
            geometry: DecoratorSubpartGeometry { vertices: Vec::new(), subpart_indices: Vec::new() },
            texture: None,
            wave: [0.0; 4],
            contrast: [0.0; 2],
            translucency: [0.0; 4],
        };
        let values = group_constants(&DecoratorGroup::default(), 3.0, &model, ([0.0, 0.0, 1.0], [1.0; 3]));
        let value = |name: &str| values.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone());
        let variants = [Halo3Decorator::Default, Halo3Decorator::NoWind, Halo3Decorator::Static, Halo3Decorator::Sun, Halo3Decorator::Wavy, Halo3Decorator::Shaded];
        let mut bound: Vec<&str> = Vec::new();
        for variant in variants {
            let pass = shaders.explicit(Halo3Explicit::Decorator(variant), &[]).unwrap_or_else(|error| panic!("{variant:?}: {error}"));
            let interface = pass.interface.as_deref().expect("an interface");
            let members: Vec<&str> = interface.block.iter().flat_map(|b| b.members.iter().map(|m| m.name.as_str())).collect();
            eprintln!("NOTE {variant:?}: members {members:?}");
            for name in ["Position_Compression_Scale", "Position_Compression_Offset"] {
                assert!(members.contains(&name), "{variant:?}: {name} not in {members:?}");
            }
            for macro_name in ["vertex_compression_scale", "vertex_compression_offset", "texture_compression"] {
                assert!(!members.contains(&macro_name), "the control: {variant:?}'s block has the macro name {macro_name}");
            }
            bound.extend(values.iter().map(|(n, _)| *n).filter(|n| members.contains(n)));
        }
        let unbound: Vec<&str> = values.iter().map(|(n, _)| *n).filter(|n| !bound.contains(n)).collect();
        // `instance_data` feeds only the Xenon vertex fetch (`#ifndef pc`).
        eprintln!("NOTE group constants in no decorator block: {unbound:?}");
        for name in ["Position_Compression_Scale", "Position_Compression_Offset", "instance_compression_offset", "instance_compression_scale"] {
            assert!(bound.contains(&name), "{name} binds in no decorator block");
        }
        assert_eq!(value("Position_Compression_Scale"), Some(vec![2.0, 2.0, 2.0, 0.0]), "the × 2 of the quaternion's √(scale/2)");
        assert!(value("vertex_compression_scale").is_none(), "held under the macro's name, it binds nothing");
    }

    /// A view whose observer (the game's camera before the 0.785) has a
    /// 70° horizontal field of view, at `size`.
    /// The level view's camera at Halo 3's 70° on a `size` view, as the app
    /// builds it (`host::input::level_fov_y`).
    fn observer_70(size: [u32; 2]) -> View {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(blam_tags::game::GameId::Halo3), None, size);
        let camera = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y, speed: 1.0 };
        camera.view(size)
    }

    /// MCC draws a set's fades scaled by its video setting's throttle (8 at
    /// the default), over the camera's fov scale and times the resolution
    /// scale, and culls a block by the same scaled end. Valhalla's wild
    /// grass (start 7, end 12, no early cull) in a block of radius 5 at
    /// 100 wu draws; it had been culled at 17 wu, the tag's end plus the
    /// radius, unscaled (the control).
    #[test]
    fn decorator_distances_follow_mccs_scale() {
        use blam_tags::math::real_math::BoundingSphere;
        assert_eq!(mcc_decorator_throttle(1.0, 2), 8.0, "3 · 3 clamped to 8");
        // ODST draws at the tag's 1: its fades taken in by 1/8, so a set
        // ending at 12 culls where Halo 3's ending at 1.5 would.
        assert_eq!(odst_fade_ratio(), 0.125);
        assert_ne!(odst_fade_ratio(), 1.0, "control: not Halo 3's");
        assert_eq!(mcc_decorator_throttle(1.0, 1), 1.0, "the control: setting 1 keeps the tag's");
        assert_eq!(mcc_decorator_throttle(1.0, 0), 0.25);
        assert_eq!(mcc_decorator_throttle(0.5, 2), 4.5);
        let view = observer_70([1280, 720]);
        assert!((camera_fov_scale(&view) - 0.785).abs() < 1e-4, "{}", camera_fov_scale(&view));
        let wide = observer_70([1920, 1080]);
        assert!((camera_fov_scale(&wide) - 0.785).abs() < 1e-4, "the fov scale is the observer's, not the size's");
        // The app's 2460 × 1568 view and the owner's Sapien 2556 × 1182 one
        // keep 0.785. The control: the horizontal taken at the view's
        // aspect (the rule this replaced) gives ≈ 0.886 on the app's view,
        // its decorators fading 11% nearer than the game's.
        for size in [[2460, 1568], [2556, 1182]] {
            assert!((camera_fov_scale(&observer_70(size)) - 0.785).abs() < 1e-4, "{size:?}");
        }
        let app = observer_70([2460, 1568]);
        let (px, py) = (app.projection[0][0].abs(), app.projection[1][1].abs());
        let observer_vfov = 2.0 * (1.0 / py).atan() / SINGLE_WIDE_FOV_SCALE;
        let window_hfov = 2.0 * ((observer_vfov * 0.5).tan() * (py / px)).atan();
        let control = SINGLE_WIDE_FOV_SCALE * window_hfov / (70f32).to_radians();
        assert!((control - 0.886).abs() < 0.005, "control: at the view's aspect {control}");
        let s = decorator_distance_scale(&view);
        assert!((s - 8.0 / 0.785).abs() < 1e-3, "{s}");
        assert!((decorator_distance_scale(&wide) - 1.5 * s).abs() < 1e-3, "× 1.5 at 1080p");
        // The alpha reaches the clip's 0.3 at the scaled end.
        let lod = lod_constants(7.0, 12.0, s);
        let alpha = |d: f32| (d * lod[0] + lod[1]).clamp(0.0, 1.0);
        assert!((alpha(7.0 * s) - 1.0).abs() < 1e-5);
        assert!((alpha(12.0 * s) - 0.3).abs() < 1e-5);
        // The block's cull.
        let block = |d: f32| BoundingSphere { center: [d, 0.0, 0.0], radius: 5.0 };
        let fade = FadeRange { distance: Some(DistanceFade::Halo3Decorator { end: 12.0, radius: 5.0, early_cull: 0.0 }), ..FadeRange::default() };
        let cull = 12.0 * s + 5.0;
        assert_eq!(fade.alpha(&view, &block(100.0)), 1.0, "drawn at 100 wu");
        assert_eq!(fade.alpha(&view, &block(cull - 0.1)), 1.0);
        assert_eq!(fade.alpha(&view, &block(cull + 0.1)), 0.0, "culled past (S·end + r)");
        let early = FadeRange { distance: Some(DistanceFade::Halo3Decorator { end: 12.0, radius: 5.0, early_cull: 0.5 }), ..FadeRange::default() };
        assert_eq!(early.alpha(&view, &block(0.5 * cull + 0.1)), 0.0, "early cull halves it");
        let unscaled = FadeRange { distance: Some(DistanceFade::Linear { begin: 17.0 - 1e-3, disappear: 17.0 }), ..FadeRange::default() };
        assert_eq!(unscaled.alpha(&view, &block(100.0)), 0.0, "the control: the old cull dropped it");
    }

    #[test]
    fn lod_constants_fade_from_start_to_end() {
        let lod = lod_constants(12.0, 14.0, 1.0);
        let alpha = |d: f32| (d * lod[0] + lod[1]).clamp(0.0, 1.0);
        assert!((alpha(12.0) - 1.0).abs() < 1e-5);
        assert!((alpha(14.0) - 0.3).abs() < 1e-5, "the alpha test threshold at the end fade");
        let hd = lod_constants(12.0, 14.0, 1.5);
        assert!(((18.0 * hd[0] + hd[1]) - 1.0).abs() < 1e-5);
        assert!(((21.0 * hd[0] + hd[1]) - 0.3).abs() < 1e-5);
        assert_eq!(decorator_shader(3), Halo3Decorator::Sun);
        assert_eq!(decorator_shader(9), Halo3Decorator::Default);
        let state = decorator_state(true);
        assert!(state.depth_write && state.cull == CullKey::NONE);
        assert_eq!(state.stencil.state().write_mask, 32);
        assert_eq!(decorator_state(false).cull, CullKey::BACK);
    }

    /// Riverworld's decorators sway in its wind on the scene clock (Halo 3's
    /// rule, module doc "Wind"); controls in
    /// [`wind_moves_decorators`](blam_render::decorators::decorators_halo4::wind_moves_decorators).
    /// Every decorator shader's block carries `wind_data` and `wind_data2`
    /// and the wind shaders sample `wind_texture`, so what the material
    /// writes reaches them.
    #[test]
    fn halo3_decorators_sway_in_the_levels_wind() {
        use blam_sim::scenario::wind_halo4::WindRule;
        use crate::app::model_preview::next::games::halo4::decorators::wind_moves_decorators;
        use blam_tags::game::GameId;
        if wind_moves_decorators(GameId::Halo3, "levels\\multi\\riverworld\\riverworld", WindRule::Halo3).is_none() {
            return;
        }
        use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Explicit;
        use blam_sim::tag_files::test_kits::kit_root;
        use crate::app::model_preview::harness::kit::kit_source_at;
        let Some(root) = kit_root(GameId::Halo3) else { return };
        let mut shaders = Halo3Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &kit_source_at(&root, GameId::Halo3));
        for variant in [Halo3Decorator::Default, Halo3Decorator::Wavy] {
            let pass = shaders.explicit(Halo3Explicit::Decorator(variant), &[]).unwrap_or_else(|error| panic!("{variant:?}: {error}"));
            let interface = pass.interface.as_deref().expect("an interface");
            let members: Vec<&str> = interface.block.iter().flat_map(|b| b.members.iter().map(|m| m.name.as_str())).collect();
            assert!(members.contains(&"wind_data2"), "{variant:?}: {members:?}");
            if variant == Halo3Decorator::Default {
                assert!(members.contains(&"wind_data"), "{variant:?}: {members:?}");
                assert!(interface.textures.iter().any(|t| t.name.contains("wind_texture")), "{variant:?} samples the gust noise");
            }
        }
    }

    /// ODST's hub decorators sway in its wind, by Halo 3's rule.
    #[test]
    fn odst_decorators_sway_in_the_levels_wind() {
        use blam_sim::scenario::wind_halo4::WindRule;
        use crate::app::model_preview::next::games::halo4::decorators::wind_moves_decorators;
        let _ = wind_moves_decorators(blam_tags::game::GameId::Halo3Odst, "levels\\atlas\\h100\\h100", WindRule::Halo3);
    }

    /// sc110 at the user's camera (zone set Initial, BSP sc110_000 cluster
    /// 6, eye (-26.75, -693.50, 7.73)): violet pixels (hue 248°–310°,
    /// saturation above 0.25), as a fraction of the picture.
    #[cfg(target_os = "macos")]
    fn sc110_violet_fraction(gpu: &blam_render::rasterizer::rasterizer::Gpu, sun_as_stored: bool) -> f32 {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
        use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
        use blam_render::render::render_layer_filter::LevelLayers;
        use blam_render::render::render_layer_filter::layered_frame;
        use blam_render::render::render_layer_filter::visible_level_layered;
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render::LevelMoment;
        use blam_render::render::render::advance_level;
        use blam_render::render::render::draw_until_ready;
        use blam_render::render::render::scene_at;
        use blam_render::render::views::render_player_view::DECORATOR_SUN_AS_STORED;
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        const SIZE: [u32; 2] = [1480, 940];
        DECORATOR_SUN_AS_STORED.set(sun_as_stored);
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: crate::core::test_kits::kit_tags(GameId::Halo3Odst),
            kit_root: None,
            game: GameId::Halo3Odst,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\atlas\\sc110\\sc110".to_owned(),
            document: None,
            selection: None,
        });
        DECORATOR_SUN_AS_STORED.set(false);
        let loaded = loaded.expect("sc110 loads");
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = (-26.75, -693.50, 7.73, -2.66, -0.5);
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk, LevelLayers::ALL_ON);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
        let timed = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        // The auto exposure settled, as the app's unchanging view converges.
        if let Some(halo3) = &loaded.scene.halo3 {
            let _ = halo3.state.settle_exposure(|_| {
                draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
                blam_render::render::camera_fx_settings::read_exposure(gpu, &mut caches, &frame, SIZE)
            });
        }
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        let stats = draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
        assert_eq!(stats.draws_waiting, 0, "sc110: every draw ready");
        let pixels = read_back_rgba8(gpu, &targets.ldr);
        let violet = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| {
                let [r, g, b] = [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0);
                let (max, min) = (r.max(g).max(b), r.min(g).min(b));
                if max <= 0.0 || (max - min) / max <= 0.25 || max != b {
                    return false;
                }
                // Hue with blue the largest: 240° + 60°·(r − g)/(max − min).
                let hue = 240.0 + 60.0 * (r - g) / (max - min);
                (248.0..=310.0).contains(&hue)
            })
            .count();
        violet as f32 / (SIZE[0] * SIZE[1]) as f32
    }

    /// ODST-PURPLE: the user's sc110 view, where the decorators lit by the
    /// sun (`still + sun light only`: the tire, the kelp, the shrine rocks)
    /// drew deep violet. The level compose gave the decorators the sky's sun
    /// as `(intensity, direction)` where they take `(direction, colour)`
    /// (`render_decorators`, atlas_tag_test `0x140655450`), so the sun's
    /// direction, (−0.39, −0.59, 0.71) on sc110, became its colour. Fixed,
    /// almost nothing in the view is violet (the sand, rocks, water and
    /// decorators are warm). The control is the same view with the sun given
    /// as stored: the violet decorators come back.
    /// A cluster whose visible sky has no `sky lights` gets the game's
    /// white sun straight down (`get_sun_constants_from_sky`'s defaults),
    /// as does a sky index past the scenario's skies; a cluster with no
    /// visible sky binds none (the frame's starting sun is drawn). The
    /// control: a sky with a light gives that light, so the check tells a
    /// lit sky from an unlit one; and the old fallback (direction (0, 0, 1),
    /// colour 0) is not the game's.
    #[test]
    fn a_sky_without_lights_gives_the_games_white_sun_straight_down() {
        use blam_sim::sky_atm::atmosphere::SkyLight;
        let lit = SkyLight { probe: None, sun: Some(([0.5, 0.4, 0.3], [0.3, 0.4, 0.866])) };
        let skies = [SkyLight::default(), lit];
        assert_eq!(decorator_sun(Some(0), &skies), Some(([0.0, 0.0, -1.0], [1.0; 3])), "an unlit sky: white, straight down");
        assert_eq!(decorator_sun(Some(7), &skies), Some(NO_SKY_LIGHT_SUN), "a sky index past the scenario's skies");
        assert_eq!(decorator_sun(None, &skies), None, "no visible sky binds nothing");
        assert_eq!(decorator_sun(Some(-1), &skies), None, "a visible sky index of -1 binds nothing");
        assert_eq!(FRAME_START_SUN, ([0.0, 0.0, 1.0], [1.0; 3]));
        // Controls.
        assert_eq!(decorator_sun(Some(1), &skies), Some(([0.3, 0.4, 0.866], [0.5, 0.4, 0.3])), "control: a lit sky gives its own light, (direction, colour)");
        assert_ne!(NO_SKY_LIGHT_SUN, ([0.0, 0.0, 1.0], [0.0; 3]), "control: the old fallback is not the game's");
    }

    /// The sun follows the cluster's zone-set visible sky, not its BSP's
    /// `default sky`: on a level whose clusters see different skies, each
    /// cluster's sun is its own sky's. The control: the BSP default's sun,
    /// what was bound before, differs for those clusters.
    #[test]
    fn the_decorator_sun_follows_the_clusters_visible_sky() {
        use blam_sim::sky_atm::atmosphere::SkyLight;
        let a = SkyLight { probe: None, sun: Some(([1.0, 0.9, 0.8], [0.0, 0.6, 0.8])) };
        let b = SkyLight { probe: None, sun: Some(([0.2, 0.3, 0.9], [0.6, 0.0, 0.8])) };
        let skies = [a, b];
        // A BSP whose default sky is 0 with a cluster that sees sky 1.
        let (default_sky, visible_sky) = (0i16, 1i16);
        let picked = decorator_sun(Some(visible_sky), &skies).expect("a lit sky");
        assert_eq!(picked, ([0.6, 0.0, 0.8], [0.2, 0.3, 0.9]), "the cluster's own sky");
        let by_default = decorator_sun(Some(default_sky), &skies).expect("a lit sky");
        assert_ne!(picked, by_default, "control: the BSP default's sun differs");
    }

    /// The level compose takes each cluster's visible sky from the zone
    /// set (`PortalGraph::visible_sky`): on sc110, the clusters' visible
    /// skies are the zone set's, and where one differs from its BSP's
    /// default sky the sun follows the cluster's. Prints the clusters that
    /// differ; the control is a cluster whose visible sky is its BSP's
    /// default, where both agree.
    #[test]
    fn sc110_clusters_take_their_visible_skys_sun() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        use blam_sim::structures::structure_bsp_constants::ClusterReference;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3Odst);
        let scenario = tags.join("levels/atlas/sc110/sc110.scenario");
        if !scenario.is_file() {
            crate::core::test_kits::skip_missing_kit_file("halo3odst_mcc", &scenario);
            return;
        }
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3Odst,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\atlas\\sc110\\sc110".to_owned(),
            document: None,
            selection: None,
        })
        .expect("sc110 loads");
        let skies = &loaded.scene.halo3.as_ref().expect("a Halo 3 family level").state.skies;
        let (mut same, mut differ) = (0usize, 0usize);
        for bsp in &loaded.level.bsps {
            let default_sky = loaded.level.scenario.bsps.get(usize::from(bsp.index)).and_then(|b| b.default_sky).map(|s| s as i16);
            for cluster in 0..bsp.structure.clusters.len() as u16 {
                let visible = loaded.level.portals.visible_sky(ClusterReference { bsp: bsp.index, cluster });
                let sun = decorator_sun(visible, skies);
                if visible.is_some_and(|v| v >= 0) {
                    assert!(sun.is_some(), "bsp {} cluster {cluster}: a visible sky binds a sun", bsp.index);
                }
                if visible == default_sky {
                    same += 1;
                    assert_eq!(sun, decorator_sun(default_sky, skies), "control: where the visible sky is the default, both agree");
                } else {
                    differ += 1;
                    println!("bsp {} cluster {cluster}: visible sky {visible:?}, BSP default {default_sky:?}", bsp.index);
                }
            }
        }
        println!("sc110: {same} clusters see their BSP's default sky, {differ} another");
        assert!(same > 0, "sc110 has clusters to check");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn odst_sc110_sun_decorators_are_not_violet() {
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo3Odst);
        let scenario = tags.join("levels/atlas/sc110/sc110.scenario");
        if !scenario.is_file() {
            crate::core::test_kits::skip_missing_kit_file("halo3odst_mcc", &scenario);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("odst_sc110_sun_decorators_are_not_violet") else { return };
        let fixed = sc110_violet_fraction(gpu, false);
        let control = sc110_violet_fraction(gpu, true);
        println!("sc110 violet pixels: fixed {:.4}%, control (the sun as stored) {:.4}%", fixed * 100.0, control * 100.0);
        assert!(control > 0.02, "control: with the sun's direction as its colour the decorators draw violet ({:.4}% of the view)", control * 100.0);
        assert!(fixed < 0.002, "violet decorators at the user's sc110 view: {:.4}% of the view", fixed * 100.0);
    }
}
