//! Kit tests of `blam_render::effects::decals` that read through Baboon's preview (its harness, load and state); the code moved
//! to blam-render and these stay here.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Vertex;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::BlendKey;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CullKey;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::PassState;
    #[allow(unused_imports)]
    use blam_render::render::render::FrameSlot;
    #[allow(unused_imports)]
    use blam_render::render::render::LayerMaterial;
    #[allow(unused_imports)]
    use blam_render::render::render::LayerTargets;
    #[allow(unused_imports)]
    use blam_render::render::render::MethodRef;
    #[allow(unused_imports)]
    use blam_render::render::render::pick_kind;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::DrawableTags;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::PickId;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_vertex_definitions::VertexLayout;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetRef;
    #[allow(unused_imports)]
    use blam_render::render::render_transparents::DECAL_BUMP;
    #[allow(unused_imports)]
    use blam_render::render::render_transparents::DECAL_LIT;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::EntryName;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialId;
    #[allow(unused_imports)]
    use blam_tags::render_method::AlphaBlendMode;
    #[allow(unused_imports)]
    use blam_sim::structures::structure_runtime_decals::DecalMesh;
    #[allow(unused_imports)]
    use blam_sim::structures::structure_runtime_decals::DecalPass;
    #[allow(unused_imports)]
    use blam_sim::structures::structure_runtime_decals::DecalSystemDefinition;
    #[allow(unused_imports)]
    use blam_sim::structures::structure_runtime_decals::RuntimeDecalInputs;
    #[allow(unused_imports)]
    use std::sync::Arc;
    use blam_render::render::render::LayerMaterials;
    use blam_render::effects::decals::*;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_tags::math::real_math::BoundingSphere;
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    use blam_render::render_methods::render_method_submit::MaterialPasses;
    use blam_render::render_methods::render_method_submit::PassRef;
    use blam_render::render_methods::render_method_submit::VertexKind;
    use blam_sim::structures::structure_runtime_decals::{DecalDefinition, DecalSystemFlags, DecalVertex};
    use blam_tags_definitions::runtime::TagReference;
    use blam_tags::math::RealPoint3d;

    #[test]
    fn a_strip_with_joins_becomes_its_triangles() {
        // Two quads joined by degenerates: 0 1 2 3, 3 4 (join), 4 5 6 7.
        let strip = [0u16, 1, 2, 3, 3, 4, 4, 5, 6, 7];
        let list = strip_triangles(&strip);
        assert_eq!(list, vec![0, 1, 2, 2, 1, 3, 4, 5, 6, 6, 5, 7]);
        // Every triangle keeps one winding: with the points on a plane, all
        // signed areas agree.
        let p = |i: u32| [(i / 2) as f32, (i % 2) as f32];
        let area = |t: &[u32]| {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])
        };
        let signs: Vec<bool> = list.chunks(3).map(|t| area(t) > 0.0).collect();
        assert!(signs.iter().all(|&s| s == signs[0]), "{signs:?}");
        // Without turning odd triangles back the windings would alternate.
        let naive: Vec<bool> = strip.windows(3).filter(|w| w[0] != w[1] && w[1] != w[2] && w[0] != w[2]).map(|w| area(&[u32::from(w[0]), u32::from(w[1]), u32::from(w[2])]) > 0.0).collect();
        assert!(naive.iter().any(|&s| s != naive[0]));
    }

    #[test]
    fn decal_blend_and_state_follow_the_options() {
        let options = |mode: &str| vec![("albedo".to_owned(), "diffuse_only".to_owned()), ("blend_mode".to_owned(), mode.to_owned())];
        assert_eq!(decal_blend(&options("alpha_blend")), AlphaBlendMode::AlphaBlend);
        assert_eq!(decal_blend(&options("pre_multiplied_alpha")), AlphaBlendMode::PreMultipliedAlpha);
        assert_eq!(decal_blend(&options("add_src_times_srcalpha")), AlphaBlendMode::AddSrcTimesSrcAlpha);
        assert_eq!(decal_blend(&[]), AlphaBlendMode::Opaque);
        let albedo = decal_state(AlphaBlendMode::Multiply, DecalPass::PostAlbedo, false);
        assert!(!albedo.depth_write && albedo.cull == CullKey::NONE);
        assert_eq!(albedo.write_mask[1], 0, "the normal target is not written");
        assert_eq!(albedo.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_eq!(decal_state(AlphaBlendMode::Multiply, DecalPass::PostAlbedo, true).write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        assert_ne!(albedo.blend[0], decal_state(AlphaBlendMode::Additive, DecalPass::PostAlbedo, false).blend[0]);
        let stencil = albedo.stencil.state();
        assert_eq!((stencil.read_mask, stencil.write_mask, stencil.front.compare), (32, 0, wgpu::CompareFunction::Equal));
        assert!(albedo.bias.state().slope_scale > 0.0, "toward the camera under reversed depth");
        // Specular: the alpha goes to the blend factor, the colour keeps the
        // method's blend (replace for opaque); a lit decal has no such draw.
        let specular = decal_state(AlphaBlendMode::Multiply, DecalPass::PostAlbedo, true).blend[0].state().expect("blended");
        assert_eq!(specular.alpha, TO_CONSTANT);
        assert_eq!(Some(specular.color), albedo.blend[0].state().map(|b| b.color));
        let opaque = decal_state(AlphaBlendMode::Opaque, DecalPass::PostAlbedo, true).blend[0].state().expect("blended");
        assert_eq!((opaque.color, opaque.alpha), (wgpu::BlendComponent::REPLACE, TO_CONSTANT));
        assert_eq!(decal_state(AlphaBlendMode::Opaque, DecalPass::PostAlbedo, false).blend[0], BlendKey::NONE);
        assert_eq!(decal_state(AlphaBlendMode::Opaque, DecalPass::PostStaticLighting, true).blend[0], BlendKey::NONE);
        assert_eq!(specular_blend_constant(0.5), [128.0 / 255.0; 4]);
        // Bump: the normal target only, alpha blended.
        let bump = decal_bump_state();
        assert_eq!(bump.write_mask, [0, wgpu::ColorWrites::ALL.bits() as u8, 0, 0]);
        assert_eq!(bump.blend[1].state().map(|b| b.color.src_factor), Some(wgpu::BlendFactor::SrcAlpha));
        assert_eq!(bump.stencil, albedo.stencil);
    }

    #[test]
    fn the_distance_fade_is_the_engines() {
        let system = DecalSystemDefinition { distance_fade_range: (10.0, 15.0), ..Default::default() };
        let view = FlyingCamera { fov_y: 1.2, speed: 1.0, ..FlyingCamera::default() }.view([100, 100]);
        // Measured from the system's collision point, wherever the drawn
        // mesh's sphere is (`c_decal_system::get_distance_fade`): the old
        // rule took the sphere's centre, 1 here, and drew every case whole.
        let sphere = BoundingSphere { center: [1.0, 0.0, 0.0], radius: 0.1 };
        let at = |d: f32| decal_fade(&system, [d, 0.0, 0.0]).alpha(&view, &sphere);
        assert_eq!(at(5.0), 1.0);
        assert!((at(12.5) - 0.5).abs() < 1e-5);
        assert_eq!(at(15.0), 0.0);
        // A degenerate range still fades, over 0.0001.
        let step = |d: f32| decal_fade(&DecalSystemDefinition { distance_fade_range: (20.0, 20.0), ..Default::default() }, [d, 0.0, 0.0]);
        assert_eq!(step(19.0).alpha(&view, &sphere), 1.0);
        assert_eq!(step(20.001).alpha(&view, &sphere), 0.0);
    }

    /// A material that answers one entry, for the layer's tests.
    struct Inner;
    impl MaterialPasses for Inner {
        fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
            (entry == EntryName("inner")).then(|| PassRef {
                vertex: blam_render::rasterizer::rasterizer_states::ShaderId(1),
                fragment: None,
                layout: blam_render::rasterizer::rasterizer_states::VertexLayoutId(0),
                interface: None,
                state: PassState::opaque(),
            })
        }
        fn textures(&self, _entry: EntryName) -> Vec<MaterialTexture> {
            Vec::new()
        }
    }

    struct Materials {
        asked: Vec<(String, Halo3Vertex)>,
    }
    impl LayerMaterials for Materials {
        fn method(&mut self, method: &MethodRef<'_>, vertex: Halo3Vertex, entry: &str) -> Option<(Arc<dyn MaterialPasses>, EntryName)> {
            assert_eq!(entry, DECAL_METHOD_ENTRY);
            let MethodRef::Decal { system, decal } = method else { return None };
            self.asked.push((format!("{system}#{decal}"), vertex));
            (*system != "missing").then(|| (Arc::new(Inner) as Arc<dyn MaterialPasses>, EntryName("inner")))
        }
        fn bitmap(&mut self, _path: &str, _sampler: blam_render::rasterizer::rasterizer_sampler_state_cache::SamplerState) -> Option<MaterialTexture> {
            None
        }
        fn frame_texture(&mut self, _name: &str) -> Option<MaterialTexture> {
            None
        }
    }

    fn decal(path: &str, index: u16, cluster: u16, hit: Option<u16>) -> DecalMesh {
        let v = |x: f32, y: f32| DecalVertex { position: RealPoint3d { x, y, z: 0.0 }, texcoord: [x, y], normal: [0.0, 0.0, 1.0], ..Default::default() };
        DecalMesh {
            scenario_decal: u32::from(index) * 10,
            definition: TagReference { group: Some(u32::from_be_bytes(*b"decs")), path: path.into() },
            decal_index: index,
            bsp: 1,
            cluster,
            hit_cluster: hit,
            vertices: vec![v(0.0, 0.0), v(0.0, 1.0), v(1.0, 0.0), v(1.0, 1.0)],
            indices: vec![0, 1, 2, 3],
            ..Default::default()
        }
    }

    /// Decals become one mesh and instance each, in the stage of their pass,
    /// on `flat world` unless they bump-modulate, in the cluster they hit;
    /// one material per (system, decal); a decal whose material cannot be
    /// made, or whose system is missing, is counted and left out.
    #[test]
    fn decals_land_in_their_pass_and_cluster() {
        let definition = |pass, bump| DecalDefinition { pass, bump_modulate: bump, options: vec![("blend_mode".into(), "multiply".into())], ..Default::default() };
        let system = DecalSystemDefinition {
            flags: DecalSystemFlags::default(),
            distance_fade_range: (10.0, 15.0),
            decals: vec![definition(DecalPass::PostAlbedo, false), definition(DecalPass::PostStaticLighting, true)],
            ..Default::default()
        };
        let mut systems = RuntimeDecalInputs::default();
        systems.systems.insert("fx\\decals\\a".into(), system.clone());
        systems.systems.insert("missing".into(), system);
        let decals = [decal("fx\\decals\\A", 0, 3, Some(4)), decal("fx\\decals\\a", 1, 5, None), decal("fx\\decals\\a", 0, 6, None), decal("missing", 0, 1, None), decal("none", 0, 1, None)];
        let mut scene = Scene::default();
        let mut materials = Materials { asked: Vec::new() };
        let targets = LayerTargets { albedo: vec![TargetRef::Frame(0), TargetRef::Frame(1)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(2) };
        let out = halo3_decals(&mut scene, &decals, &systems, &mut materials, &targets);
        assert_eq!((out.meshes, out.instances), (3, 3));
        assert_eq!(scene.materials.len(), 2, "one material per (system, decal)");
        assert_eq!(materials.asked, vec![("fx\\decals\\A#0".to_owned(), Halo3Vertex::FlatWorld), ("fx\\decals\\a#1".to_owned(), Halo3Vertex::World), ("missing#0".to_owned(), Halo3Vertex::FlatWorld)]);
        assert_eq!(scene.instances[0].cluster, Some((1, 4)), "the hit's cluster");
        assert_eq!(scene.instances[1].cluster, Some((1, 5)));
        assert_eq!(scene.instances[0].tags, DrawableTags::DECAL);
        assert_eq!(scene.instances[1].tags, DECAL_LIT);
        assert_eq!(scene.meshes[0].desc.indices.len(), 6, "the quad strip's two triangles");
        assert_eq!(out.notes.len(), 2, "{:?}", out.notes);
        // The layer's material answers its stage's entry only, with the
        // decal layout and the decal state.
        let passes = &scene.materials[0].passes;
        let pass = passes.pass(DECAL_ALBEDO_ENTRY, VertexKind::World).expect("its entry");
        assert_eq!(pass.layout, decal_layout().id());
        assert!(!pass.state.depth_write);
        assert!(passes.pass(DECAL_LIT_ENTRY, VertexKind::World).is_none());
        let stages = decal_stages(&targets);
        assert_eq!(stages[0].stage.targets.color, targets.albedo);
        assert_eq!(stages[1].stage.select.tags, DECAL_BUMP);
        assert_eq!(stages[2].stage.select.tags, DECAL_LIT);
        // The bump decal (index 1 of the system, post lighting here) is not
        // a post-albedo bump: no second draw.
        assert!(scene.materials[1].passes.pass(DECAL_BUMP_ENTRY, VertexKind::World).is_none());
    }

    // ------------------------------------------------------------ GPU gates

    /// Decal materials over B-8's two-target plain material (`gpu_test`).
    struct GateMaterials {
        color: [f32; 4],
    }

    impl LayerMaterials for GateMaterials {
        fn method(&mut self, _method: &MethodRef<'_>, _vertex: Halo3Vertex, _entry: &str) -> Option<(Arc<dyn MaterialPasses>, EntryName)> {
            let inner = blam_render::render::render::gpu_test::TwoTargets { color: self.color, answers: EntryName("inner") };
            Some((Arc::new(inner) as Arc<dyn MaterialPasses>, EntryName("inner")))
        }
        fn bitmap(&mut self, _path: &str, _sampler: blam_render::rasterizer::rasterizer_sampler_state_cache::SamplerState) -> Option<MaterialTexture> {
            None
        }
        fn frame_texture(&mut self, _name: &str) -> Option<MaterialTexture> {
            None
        }
    }

    /// A decal quad facing the camera (which looks down +x) at `x`, half
    /// side `h`, as E-G's strip.
    fn facing(x: f32, h: f32, bump: bool) -> (DecalMesh, RuntimeDecalInputs) {
        let v = |y: f32, z: f32| DecalVertex { position: RealPoint3d { x, y, z }, texcoord: [0.5, 0.5], normal: [-1.0, 0.0, 0.0], ..Default::default() };
        let mesh = DecalMesh {
            definition: TagReference { group: Some(u32::from_be_bytes(*b"decs")), path: "gate".into() },
            vertices: vec![v(-h, -h), v(-h, h), v(h, -h), v(h, h)],
            indices: vec![0, 1, 2, 3],
            ..Default::default()
        };
        let definition = DecalDefinition { pass: DecalPass::PostAlbedo, bump_modulate: bump, options: vec![("blend_mode".into(), "opaque".into())], ..Default::default() };
        let mut systems = RuntimeDecalInputs::default();
        systems.systems.insert("gate".into(), DecalSystemDefinition { distance_fade_range: (10.0, 15.0), decals: vec![definition], ..Default::default() });
        (mesh, systems)
    }

    fn gate_frame(stages: Vec<StageDesc>) -> blam_render::render::render_stages::FrameDesc {
        use blam_render::render::render_stages::FrameDesc;
        use blam_render::render::render_stages::TargetDesc;
        let target = |name| TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: None };
        FrameDesc { targets: vec![target("b8 gate 0"), target("b8 gate 1")], stages, ..FrameDesc::default() }
    }

    /// A decorator (B-8's decorator state and stage, reference 32) and a
    /// larger decal in front of it (B-8's decal state and stage): the decal
    /// covers everything but the decorator, whose stencil bit 32 rejects it,
    /// so the decorator's blue survives inside the decal's red. The control,
    /// the decorator stage at reference 0 (the executor before B-9), writes
    /// 0 and the decal covers the decorator: no blue.
    #[test]
    fn decorators_mask_decals_through_the_stage_stencil_reference() {
        use blam_render::decorators::decorators::DECORATOR_ENTRY;
        use blam_render::decorators::decorators::decorator_stage;
        use blam_render::decorators::decorators::decorator_state;
        use blam_render::render::render::gpu_test::boxed;
        use blam_render::render::render::gpu_test::clear_stage;
        use blam_render::render::render::gpu_test::dominant;
        use blam_render::render::render::gpu_test::draw;
        use blam_render::render::render::gpu_test::encode_stage;
        use blam_render::render::render::gpu_test::gpu;
        use blam_render::render::render::gpu_test::placed;
        use blam_render::render::render::gpu_test::setup;
        use blam_render::render::render_plain as plain;
        use blam_render::render::render_plain::PlainMaterial;
        let Some(gpu) = gpu() else { return };
        let (out, mut caches) = setup(&gpu);
        if !out.depth.format.has_stencil_aspect() {
            println!("SKIPPED: the depth target has no stencil ({:?})", out.depth.format);
            return;
        }
        let targets = LayerTargets { albedo: vec![TargetRef::Hdr, TargetRef::Frame(0)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(1) };
        let all = wgpu::ColorWrites::ALL.bits() as u8;
        // The plain material writes one target: the decorator keeps to it.
        let decorator = LayerMaterial::new(
            Arc::new(PlainMaterial::new([0.0, 0.0, 1.0, 1.0])),
            VertexLayout::plain().id(),
            DECORATOR_ENTRY,
            PassState { write_mask: [all, 0, 0, 0], ..decorator_state(true) },
            plain::MATERIAL,
        );
        let mut scene = Scene { materials: vec![MaterialEntry { passes: Arc::new(decorator) }], meshes: vec![boxed(MaterialId(0), 1.0)], ..Scene::default() };
        scene.instances.push(placed(0, [6.0, 0.0, 0.0], DrawableTags::DECORATOR));
        let (mesh, systems) = facing(4.0, 3.0, false);
        let added = halo3_decals(&mut scene, &[mesh], &systems, &mut GateMaterials { color: [1.0, 0.0, 0.0, 1.0] }, &targets);
        assert_eq!(added.instances, 1);
        let albedo_decals = added.stages.iter().find(|s| s.slot == FrameSlot::AlbedoDecals).expect("the albedo decals").stage.clone();
        let run = |caches: &mut blam_render::cache::ResourceCaches, reference: u32| {
            let mut decorators = decorator_stage(&targets).stage;
            assert_eq!(decorators.stencil_reference, 32, "the layer's stage");
            decorators.stencil_reference = reference;
            let frame = gate_frame(vec![clear_stage(vec![TargetRef::Hdr, TargetRef::Frame(0)]), decorators, albedo_decals.clone(), encode_stage()]);
            let (picture, stats) = draw(&gpu, caches, &scene, &frame, &out);
            (dominant(&picture, 2), dominant(&picture, 0), stats)
        };
        let (blue, red, stats) = run(&mut caches, 32);
        let (blue_control, red_control, _) = run(&mut caches, 0);
        println!("reference 32: blue {blue}, red {red}; reference 0: blue {blue_control}, red {red_control}; draws {}", stats.draws);
        assert!(blue > 200, "the decorator shows through the decal ({blue})");
        assert!(red > blue, "the decal covers the rest ({red})");
        assert_eq!(blue_control, 0, "without the reference the decal covers the decorator");
        assert!(red_control > red, "and so more red ({red_control} <= {red})");
    }

    /// Guardian's ferns under the walkway: a decorator (blue) hidden behind
    /// a floor (green), with a decal (red) in front of the floor. The
    /// floor draws in the structure's albedo state, whose stencil clears
    /// the decorator's bit 32 where the floor covers it
    /// (`structure_albedo_state`, MCC mode 16 with the value `0x1F`). So the
    /// decal covers the floor whole: no green. The control is the floor
    /// in the state from before the fix (opaque, no stencil). It keeps
    /// bit 32, and the decal leaves a green hole in the decorator's shape.
    #[test]
    fn a_floor_over_a_hidden_decorator_keeps_the_decal_whole() {
        use blam_render::decorators::decorators::DECORATOR_ENTRY;
        use blam_render::decorators::decorators::decorator_stage;
        use blam_render::decorators::decorators::decorator_state;
        use blam_render::render::views::render_player_view::structure_albedo_state;
        use blam_render::render::render::gpu_test::boxed;
        use blam_render::render::render::gpu_test::clear_stage;
        use blam_render::render::render::gpu_test::dominant;
        use blam_render::render::render::gpu_test::draw;
        use blam_render::render::render::gpu_test::encode_stage;
        use blam_render::render::render::gpu_test::gpu;
        use blam_render::render::render::gpu_test::placed;
        use blam_render::render::render::gpu_test::setup;
        use blam_render::render::render_plain as plain;
        use blam_render::render::render_plain::PlainMaterial;
        let Some(gpu) = gpu() else { return };
        let (out, mut caches) = setup(&gpu);
        if !out.depth.format.has_stencil_aspect() {
            println!("SKIPPED: the depth target has no stencil ({:?})", out.depth.format);
            return;
        }
        let targets = LayerTargets { albedo: vec![TargetRef::Hdr, TargetRef::Frame(0)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(1) };
        let all = wgpu::ColorWrites::ALL.bits() as u8;
        let decorator_stage = decorator_stage(&targets).stage;
        // The floor's stage: the albedo stage's reference (0) and the
        // structure's tag, after the decorators as in `render_albedo`.
        let floor_stage = StageDesc {
            name: "floor",
            select: blam_render::render::render_stages::Select { tags: DrawableTags::INSTANCE, pass: blam_render::render::render_stages::PassFilter::All },
            stencil_reference: 0,
            ..decorator_stage.clone()
        };
        let (mesh, systems) = facing(2.9, 3.0, false);
        let run = |caches: &mut blam_render::cache::ResourceCaches, floor_state: PassState| {
            let decorator = LayerMaterial::new(
                Arc::new(PlainMaterial::new([0.0, 0.0, 1.0, 1.0])),
                VertexLayout::plain().id(),
                DECORATOR_ENTRY,
                PassState { write_mask: [all, 0, 0, 0], ..decorator_state(true) },
                plain::MATERIAL,
            );
            let floor = LayerMaterial::new(
                Arc::new(PlainMaterial::new([0.0, 1.0, 0.0, 1.0])),
                VertexLayout::plain().id(),
                DECORATOR_ENTRY,
                PassState { write_mask: [all, 0, 0, 0], ..floor_state },
                plain::MATERIAL,
            );
            let mut scene = Scene {
                materials: vec![MaterialEntry { passes: Arc::new(decorator) }, MaterialEntry { passes: Arc::new(floor) }],
                meshes: vec![boxed(MaterialId(0), 1.0), boxed(MaterialId(1), 2.0)],
                ..Scene::default()
            };
            // The decorator spans x 7..9, wholly behind the floor's front
            // face at x 3 (half side 2).
            scene.instances.push(placed(0, [8.0, 0.0, 0.0], DrawableTags::DECORATOR));
            scene.instances.push(placed(1, [5.0, 0.0, 0.0], DrawableTags::INSTANCE));
            let added = halo3_decals(&mut scene, std::slice::from_ref(&mesh), &systems, &mut GateMaterials { color: [1.0, 0.0, 0.0, 1.0] }, &targets);
            assert_eq!(added.instances, 1);
            let albedo_decals = added.stages.iter().find(|s| s.slot == FrameSlot::AlbedoDecals).expect("the albedo decals").stage.clone();
            let frame = gate_frame(vec![clear_stage(vec![TargetRef::Hdr, TargetRef::Frame(0)]), decorator_stage.clone(), floor_stage.clone(), albedo_decals, encode_stage()]);
            let (picture, _) = draw(&gpu, caches, &scene, &frame, &out);
            (dominant(&picture, 1), dominant(&picture, 2), dominant(&picture, 0))
        };
        let (green, blue, red) = run(&mut caches, structure_albedo_state());
        let (green_control, blue_control, red_control) = run(&mut caches, PassState { cull: blam_render::rasterizer::rasterizer_states::CullKey::BACK, ..PassState::opaque() });
        println!("structure state: green {green}, blue {blue}, red {red}; control: green {green_control}, blue {blue_control}, red {red_control}");
        assert_eq!(blue + blue_control, 0, "the floor hides the decorator");
        assert!(green_control > 200, "the control leaves the decorator's hole in the decal ({green_control})");
        assert_eq!(green, 0, "the structure's stencil clears bit 32: the decal covers the floor whole");
        assert!(red > red_control, "and so more red ({red} <= {red_control})");
    }

    /// A material answering `reference` as its stencil reference, as
    /// `Halo3Material` answers its albedo's; every other answer `inner`'s.
    struct WithReference {
        inner: LayerMaterial,
        reference: u32,
    }

    impl MaterialPasses for WithReference {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<blam_render::render_methods::render_method_submit::PassRef> {
            self.inner.pass(entry, vertex)
        }
        fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
            self.inner.textures(entry)
        }
        fn uniforms(&self, entry: EntryName) -> Vec<u8> {
            self.inner.uniforms(entry)
        }
        fn merges_instances(&self, entry: EntryName) -> bool {
            self.inner.merges_instances(entry)
        }
        fn draw_block(&self, entry: EntryName, draw: &blam_render::render_methods::render_method_submit::DrawContext<'_>) -> Option<Vec<u8>> {
            self.inner.draw_block(entry, draw)
        }
        fn stage(&self, id: blam_render::rasterizer::rasterizer_states::ShaderId) -> Option<blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage> {
            self.inner.stage(id)
        }
        fn draw_textures(&self, entry: EntryName, draw: &blam_render::render_methods::render_method_submit::DrawContext<'_>) -> Vec<MaterialTexture> {
            self.inner.draw_textures(entry, draw)
        }
        fn draw_uniforms(&self, entry: EntryName, draw: &blam_render::render_methods::render_method_submit::DrawContext<'_>) -> Vec<u8> {
            self.inner.draw_uniforms(entry, draw)
        }
        fn stencil_reference(&self, _entry: EntryName) -> Option<u32> {
            Some(self.reference)
        }
    }

    /// An object (green) behind a decal (red) that covers it. The object
    /// draws in the objects' albedo stencil with their value
    /// (`materials::object_albedo_stencil`, `OBJECT_ALBEDO_STENCIL_VALUE`:
    /// MCC mode 16 with `0x20 + 31`), answered through the level's
    /// `ObjectEntries`. It sets bit 32, so the decal's `NOT_EQUAL 32` leaves
    /// the object green, as the game keeps decals off objects. The control
    /// is the same object answering the structure's value 0x1F: bit 32 is
    /// clear, and the decal covers it.
    #[test]
    fn decals_skip_objects() {
        use blam_render::decorators::decorators::DECORATOR_ENTRY;
        use blam_render::decorators::decorators::decorator_stage;
        use blam_render::render_methods::render_method_submit::OBJECT_ALBEDO_STENCIL_VALUE;
        use blam_render::render_methods::render_method_submit::object_albedo_stencil;
        use blam_render::render::render::gpu_test::boxed;
        use blam_render::render::render::gpu_test::clear_stage;
        use blam_render::render::render::gpu_test::dominant;
        use blam_render::render::render::gpu_test::draw;
        use blam_render::render::render::gpu_test::encode_stage;
        use blam_render::render::render::gpu_test::gpu;
        use blam_render::render::render::gpu_test::placed;
        use blam_render::render::render::gpu_test::setup;
        use blam_render::render::views::render_player_view::ObjectEntries;
        use blam_render::render::render_plain as plain;
        use blam_render::render::render_plain::PlainMaterial;
        let Some(gpu) = gpu() else { return };
        let (out, mut caches) = setup(&gpu);
        if !out.depth.format.has_stencil_aspect() {
            println!("SKIPPED: the depth target has no stencil ({:?})", out.depth.format);
            return;
        }
        let targets = LayerTargets { albedo: vec![TargetRef::Hdr, TargetRef::Frame(0)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(1) };
        let all = wgpu::ColorWrites::ALL.bits() as u8;
        // The objects' stage: the albedo stage's reference (0), so only the
        // material's own reference sets the bit.
        let object_stage = StageDesc {
            name: "objects",
            select: blam_render::render::render_stages::Select { tags: DrawableTags::OBJECT, pass: blam_render::render::render_stages::PassFilter::All },
            stencil_reference: 0,
            ..decorator_stage(&targets).stage
        };
        let (mesh, systems) = facing(2.9, 3.0, false);
        let run = |caches: &mut blam_render::cache::ResourceCaches, reference: u32| {
            let object = LayerMaterial::new(
                Arc::new(PlainMaterial::new([0.0, 1.0, 0.0, 1.0])),
                VertexLayout::plain().id(),
                DECORATOR_ENTRY,
                PassState { write_mask: [all, 0, 0, 0], stencil: object_albedo_stencil(), ..PassState::opaque() },
                plain::MATERIAL,
            );
            let object = ObjectEntries { inner: Arc::new(WithReference { inner: object, reference }), sort_bias: 0.0, sky: false };
            let mut scene = Scene { materials: vec![MaterialEntry { passes: Arc::new(object) }], meshes: vec![boxed(MaterialId(0), 1.0)], ..Scene::default() };
            // Its front face at x 4, behind the decal at 2.9.
            scene.instances.push(placed(0, [5.0, 0.0, 0.0], DrawableTags::OBJECT));
            let added = halo3_decals(&mut scene, std::slice::from_ref(&mesh), &systems, &mut GateMaterials { color: [1.0, 0.0, 0.0, 1.0] }, &targets);
            assert_eq!(added.instances, 1);
            let albedo_decals = added.stages.iter().find(|s| s.slot == FrameSlot::AlbedoDecals).expect("the albedo decals").stage.clone();
            let frame = gate_frame(vec![clear_stage(vec![TargetRef::Hdr, TargetRef::Frame(0)]), object_stage.clone(), albedo_decals, encode_stage()]);
            let (picture, _) = draw(&gpu, caches, &scene, &frame, &out);
            (dominant(&picture, 1), dominant(&picture, 0))
        };
        assert_eq!(OBJECT_ALBEDO_STENCIL_VALUE, 0x3F);
        let (green, red) = run(&mut caches, OBJECT_ALBEDO_STENCIL_VALUE);
        let (green_control, red_control) = run(&mut caches, 0x1F);
        println!("object value: green {green}, red {red}; structure value: green {green_control}, red {red_control}");
        assert!(green > 200, "the decal skips the object ({green})");
        assert!(red > 200, "and covers the rest ({red})");
        assert_eq!(green_control, 0, "with bit 32 clear the decal covers the object");
        assert!(red_control > red, "and so more red ({red_control} <= {red})");
    }

    /// A bump-modulating decal draws its second pass into the normal target
    /// (here the HDR target, which the frame reads back): red there. The
    /// same decal without bump modulation leaves the normal target black:
    /// its one draw writes the albedo target only. Dropping the bump stage
    /// loses the red too.
    #[test]
    fn a_bump_decal_draws_its_normal_pass_second() {
        use blam_render::render::render::gpu_test::clear_stage;
        use blam_render::render::render::gpu_test::dominant;
        use blam_render::render::render::gpu_test::draw;
        use blam_render::render::render::gpu_test::encode_stage;
        use blam_render::render::render::gpu_test::gpu;
        use blam_render::render::render::gpu_test::setup;
        let Some(gpu) = gpu() else { return };
        let (out, mut caches) = setup(&gpu);
        let targets = LayerTargets { albedo: vec![TargetRef::Frame(0), TargetRef::Hdr], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(1) };
        let mut run = |bump: bool, keep_bump_stage: bool| {
            let mut scene = Scene::default();
            let (mesh, systems) = facing(4.0, 1.0, bump);
            let added = halo3_decals(&mut scene, &[mesh], &systems, &mut GateMaterials { color: [1.0, 0.0, 0.0, 1.0] }, &targets);
            let mut stages = vec![clear_stage(vec![TargetRef::Frame(0), TargetRef::Hdr])];
            stages.extend(added.stages.iter().filter(|s| s.slot == FrameSlot::AlbedoDecals && (keep_bump_stage || s.stage.entry != DECAL_BUMP_ENTRY)).map(|s| s.stage.clone()));
            stages.push(encode_stage());
            let (picture, _) = draw(&gpu, &mut caches, &scene, &gate_frame(stages), &out);
            dominant(&picture, 0)
        };
        let (bump, flat, no_stage) = (run(true, true), run(false, true), run(true, false));
        println!("normal target red: bump {bump}, not bump {flat}, bump without its stage {no_stage}");
        assert!(bump > 200, "the second draw writes the normal target ({bump})");
        assert_eq!(flat, 0, "a decal that does not bump-modulate leaves it");
        assert_eq!(no_stage, 0, "the bump stage is what draws it");
    }

    /// F16 issue 2, the user's s3d_avalanche view (camera 43.19, 28.06, 2.59
    /// in cluster 6, turned to yaw −0.16): scenario decal 251
    /// (`avalanche_granite_large_decal`) lies over cluster 6's rock, but the
    /// point of its hit is in cluster 9, which the walk does not reach from
    /// here. Listed in cluster 9 alone (the old rule, the control) it was
    /// culled and the stained rock under it showed; the game draws a system
    /// when any cluster its collision sphere reaches is visible.
    #[test]
    fn a_decal_draws_through_any_cluster_its_system_reaches() {
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/s3d_avalanche/s3d_avalanche.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: r"levels\multi\s3d_avalanche\s3d_avalanche".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("s3d_avalanche loads");
        let scene = &loaded.scene.scene;
        let pick = PickId::new(pick_kind::DECAL, 251);
        let decal = scene.instances.iter().position(|i| i.pick == pick).expect("decal 251 is drawn") as u32;
        let whole = &loaded.scene.halo3.as_ref().expect("a Halo 3 level").whole_instances;
        let clusters: Vec<(u8, u16)> = whole.iter().filter(|(_, list)| list.contains(&decal)).map(|(&key, _)| key).collect();
        println!("decal 251 in clusters {clusters:?}");
        assert!(clusters.contains(&(0, 6)) && clusters.contains(&(0, 9)), "its sphere reaches clusters 6 and 9: {clusters:?}");
        let size = [1230, 784];
        let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::Halo3), None, size);
        let camera = FlyingCamera { position: engine_point([43.19, 28.06, 2.59]), yaw: -0.16, pitch: 0.05, fov_y, speed: 1.0 };
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, size, false, &mut CameraClusterState::default());
        let reached = |c: u16| visible.clusters.iter().any(|r| r.bsp == 0 && r.cluster == c);
        assert!(reached(6) && !reached(9), "the control: the walk reaches cluster 6, not 9");
        assert!(visible.visible.instances.iter().any(|&(i, _)| i == decal), "decal 251 is drawn through cluster 6");
    }
}
