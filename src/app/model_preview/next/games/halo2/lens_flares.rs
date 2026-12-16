//! Halo 2's sky lens flares are blam-render's (`render::render_lens_flares_halo2`);
//! this keeps the kit tests, which read through the kit harness.

#[cfg(test)]
mod kit_tests {
    #![allow(unused_imports)]
    use blam_render::render::render_lens_flares_halo2::*;
    use std::fmt::Write as _;
    use std::sync::Arc;
    use blam_sim::render::render_lens_flares_halo2::{
        FlareCamera, LensFlareDefinition, LensFlareSprite, LensFlareSubmit, SPRITE_TRIANGLES, SkyLensFlare, lens_flare_occlusion_patches, lens_flare_sprite_corners,
        reflection_flags, sky_lens_flares, submit_view_sprites,
    };
    use blam_render::render::render_structure_halo2::bitmap_texture;
    use blam_render::render::screen_postprocess_halo2::H2ScreenStage;
    use blam_render::render::screen_postprocess_halo2::LINEAR_CLAMP;
    use blam_render::render::screen_postprocess_halo2::screen_stage;
    use blam_render::render::render_weather_halo2::CORNER_FLOATS;
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
    use blam_sim::render::render_view::View;
    use blam_render::render::render_lens_flares::OcclusionPatch;
    use blam_render::render::render_lens_flares::TAPS;
    use blam_render::render::render_lens_flares::camera_facing_patch;
    use blam_render::render::render_lens_flares::flare_taps_wgsl;
    use blam_render::rasterizer::rasterizer_states::BlendKey;
    use blam_render::rasterizer::rasterizer_states::CompareKey;
    use blam_render::rasterizer::rasterizer_states::CullKey;
    use blam_render::rasterizer::rasterizer_states::PassState;
    use blam_render::rasterizer::rasterizer_sampler_state_cache::SamplerState;
    use blam_render::rasterizer::rasterizer_states::ShaderId;
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    use blam_render::render_methods::render_method_submit::StorageData;
    use blam_render::render_methods::render_method_submit::DrawContext;
    use blam_render::render_methods::render_method_submit::EntryName;
    use blam_render::render_methods::render_method_submit::MaterialPasses;
    use blam_render::render_methods::render_method_submit::PassRef;
    use blam_render::render_methods::render_method_submit::VertexKind;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render_stages::DrawOrder;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render_stages::PassFilter;
    use blam_render::render::render_stages::Select;
    use blam_render::render::render_stages::StageDesc;
    use blam_render::render::render_stages::StageKind;
    use blam_render::render::render_stages::StageView;
    use blam_render::render::render_stages::TargetRef;
    use blam_render::render::render_stages::TargetSet;
    use blam_shade::dxbc::{Library, Role};
    use blam_shade::interface::{
        Attribute, SamplerBinding, StorageBinding, TextureBinding, TextureKind as InterfaceTextureKind, UniformBlock, ValueType, sampler_binding, texture_binding,
    };
    use blam_tags::tag_file_backends::TagSource;

    /// The kit's `lens_flare.flare` translates and re-binds: one texture,
    /// 18 rows, `color0` written at byte 256 and the tint at 284 (the
    /// control: a sprite of alpha 0 writes 0 there).
    #[test]
    fn kit_flare_role_binds() {
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("kit_flare_role_binds: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let library = blam_shade::dxbc::scan::cached(&root);
        let stage = screen_stage(&library, Role::LensFlare).expect("lens_flare.flare");
        eprintln!("NOTE lens_flare.flare slots {:?} rows {}", stage.texture_slots, stage.rows);
        assert_eq!(stage.texture_slots.len(), 1);
        assert_eq!(stage.rows, 18);
        let definition = Arc::new(LensFlareDefinition {
            bitmap: Some(blam_tags_definitions::runtime::TagReference { group: Some(u32::from_be_bytes(*b"bitm")), path: "effects\\bitmaps\\lens_flares\\flares_generic".to_owned() }),
            bitmap_images: 1,
            reflections: vec![blam_sim::render::render_lens_flares_halo2::LensFlareReflection { radius: (1.0, 1.0), brightness: (1.0, 1.0), ..Default::default() }],
            ..LensFlareDefinition::default()
        });
        let flare = SkyLensFlare { light: 0, flare: definition.tag.clone(), direction: [1.0, 0.0, 0.0] };
        let source = TagSource::LooseFolder { root: crate::core::test_kits::h2ek_tags(), game: Some(blam_tags::game::GameId::Halo2), definitions_root: crate::core::bundled::locate_definitions_root() };
        let material = H2LensFlareMaterial::new(&library, &source, flare.clone(), 0.0, Arc::clone(&definition), 0).expect("a material");
        let sprite = LensFlareSprite { reflection: 0, bitmap_index: 0, position: [0.0; 3], width: 1.0, height: 1.0, rotation: 0.0, color: [1.0, 0.5, 0.25], alpha: 0.5, tint: 0.75, depth_tested: false };
        let bytes = material.pixel_constants(Some(&sprite)).expect("constants");
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(bytes.len(), 18 * 16);
        assert_eq!([float(256), float(260), float(264), float(268), float(284)], [1.0, 0.5, 0.25, 0.5, 0.75]);
        let dark = material.pixel_constants(Some(&LensFlareSprite { alpha: 0.0, ..sprite })).expect("constants");
        assert_eq!(f32::from_le_bytes(dark[268..272].try_into().unwrap()), 0.0);
        // The occluded pixel shader and the occlusion vertex stage validate
        // over the kit's translation; the material binds the depth after the
        // bitmap.
        let StageSource::Wgsl(translated) = &stage.fragment.source else { panic!("WGSL") };
        validate(&occluded_fragment_source(translated).expect("the translation wraps"));
        validate_stage(material.vertex());
        assert_eq!(material.textures(LENS_FLARE_ENTRY).len(), 2);
        assert_eq!(material.block_for(&blam_sim::camera::flying_camera::FlyingCamera::default().view([64, 64])).len(), 18 * 16 + 64 + OCCLUSION_BYTES);
        // A reflection naming an image the bitmap lacks builds no material.
        let past = Arc::new(LensFlareDefinition { bitmap_images: 0, ..(*definition).clone() });
        assert!(H2LensFlareMaterial::new(&library, &source, flare, 0.0, past, 0).is_err());
    }

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
    }

    fn validate_stage(stage: &ShaderStage) {
        let StageSource::Wgsl(source) = &stage.source else { panic!("WGSL") };
        validate(source);
    }

    fn definition(flags: u16, inner_scale: i16) -> LensFlareDefinition {
        let mut d = LensFlareDefinition {
            occlusion_radius: 0.5,
            occlusion_inner_radius_scale: inner_scale,
            flags,
            reflections: vec![
                blam_sim::render::render_lens_flares_halo2::LensFlareReflection { radius: (1.0, 1.0), brightness: (1.0, 1.0), color: [1.0; 3], ..Default::default() },
                blam_sim::render::render_lens_flares_halo2::LensFlareReflection {
                    radius: (1.0, 1.0),
                    brightness: (1.0, 1.0),
                    color: [1.0; 3],
                    flags: reflection_flags::NOT_AFFECTED_BY_INNER_OCCLUSION | reflection_flags::RADIUS_SCALED_BY_OCCLUSION,
                    ..Default::default()
                },
            ],
            ..LensFlareDefinition::default()
        };
        blam_sim::render::render_lens_flares_halo2::lens_flare_postprocess(&mut d);
        d
    }

    fn light_ahead() -> LensFlareSubmit {
        blam_sim::render::render_lens_flares_halo2::light_lens_flare_submit(
            &blam_tags_definitions::runtime::TagReference { group: Some(u32::from_be_bytes(*b"lens")), path: "test".to_owned() },
            [10.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [1.0; 3],
            0.0,
            1.0,
        )
    }

    /// GPU gate (kit library): a light's flare 10 units ahead. With a wall
    /// between the eye and the flare the flare stage changes no pixel (its
    /// occlusion square is hidden); with the wall moved aside the same flare
    /// draws (the control that must disagree).
    #[test]
    fn a_wall_hides_a_flare_and_the_open_view_shows_it() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_tags::math::real_math::Aabb;
        use blam_render::render::render_instance::DrawableTags;
        use blam_sim::visibility::visibility_collection::FadeRange;
        use blam_render::render::render_instance::Instance;
        use blam_render::render::render_instance::InstanceLighting;
        use blam_render::render_methods::render_method_submit::MaterialEntry;
        use blam_render::render_methods::render_method_submit::MaterialId;
        use blam_render::render::render_mesh::MeshDesc;
        use blam_render::render::render_mesh::MeshEntry;
        use blam_render::render::render_mesh::MeshId;
        use blam_render::render::render_mesh::MeshPart;
        use blam_render::render::render_mesh::PartKind;
        use blam_render::render::render_instance::PickId;
        use blam_render::render::render_scene::Scene;
        use blam_render::rasterizer::rasterizer_vertex_definitions::VertexLayout;
        use blam_render::render::render_plain::PlainColour;
        use blam_render::render::render_plain::PlainMaterial;
        use blam_render::render::render_plain::plain_frame;
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("a_wall_hides_a_flare_and_the_open_view_shows_it: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let Some(_gpu) = blam_render::harness::device::gpu_for("a_wall_hides_a_flare_and_the_open_view_shows_it") else { return };
        let library = blam_shade::dxbc::scan::cached(&root);
        let source = TagSource::LooseFolder { root: crate::core::test_kits::h2ek_tags(), game: Some(blam_tags::game::GameId::Halo2), definitions_root: crate::core::bundled::locate_definitions_root() };
        let mut d = definition(0, 0);
        d.bitmap = Some(blam_tags_definitions::runtime::TagReference { group: Some(u32::from_be_bytes(*b"bitm")), path: "effects\\bitmaps\\lens_flares\\flares_generic".to_owned() });
        d.bitmap_images = 7;
        d.reflections.truncate(1);
        let d = Arc::new(d);
        let material = H2LensFlareMaterial::new_light(&library, &source, light_ahead(), Arc::clone(&d), 0).expect("a material");
        // A wall at x = 5, 6 × 6, facing the eye, a plain white material.
        let wall = {
            let corners = [[5.0f32, -3.0, -3.0], [5.0, 3.0, -3.0], [5.0, 3.0, 3.0], [5.0, -3.0, 3.0]];
            let mut vertices = Vec::new();
            for c in &corners {
                for v in c.iter().chain([-1.0f32, 0.0, 0.0].iter()).chain([0.0f32, 0.0].iter()) {
                    vertices.extend_from_slice(&v.to_le_bytes());
                }
            }
            MeshDesc {
                layout: VertexLayout::plain(),
                vertices: Arc::from(vertices),
                indices: Arc::from(vec![0u32, 1, 2, 0, 2, 3]),
                parts: vec![MeshPart { index_start: 0, index_count: 6, material: MaterialId(0), kind: PartKind::Opaque, sort: None }],
                streams: Vec::new(),
                bounds: Aabb::from_points(corners),
            }
        };
        let mut flare = blam_render::effects::effects::placeholder_mesh(SPRITE_CORNERS as u32, MaterialId(1), [0.0; 3], Aabb { min: [-1.0e6; 3], max: [1.0e6; 3] });
        for part in &mut flare.parts {
            part.kind = PartKind::Opaque;
            part.sort = None;
        }
        let place = |mesh: u32, y: f32, tags: DrawableTags| Instance {
            mesh: MeshId(mesh),
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, y, 0.0],
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags,
            pick: PickId::NONE,
        };
        let material: Arc<dyn MaterialPasses> = Arc::new(material);
        let scene = |wall_y: f32| Scene {
            bounds: Aabb { min: [-10.0; 3], max: [20.0; 3] },
            meshes: vec![MeshEntry { desc: wall.clone() }, MeshEntry { desc: flare.clone() }],
            materials: vec![MaterialEntry { passes: Arc::new(PlainMaterial::new([0.2, 0.2, 0.2, 1.0])) }, MaterialEntry { passes: Arc::clone(&material) }],
            // STRUCTURE, not ALL: `scene::cull` skips every instance with a
            // rig bit (ALL holds them all), so a wall tagged ALL was never
            // drawn and the depth stayed clear (stretch 5 run 7: 353 px both
            // ways).
            instances: vec![place(0, wall_y, DrawableTags::STRUCTURE), place(1, 0.0, blam_render::render::screen_postprocess_halo2::H2_SCREEN)],
            ..Scene::default()
        };
        // `harness::shot::shoot` takes a frame as settled when no pipeline
        // is pending after its read-back, which the workers finish during:
        // the first frame (drawn with every pipeline waiting) came back.
        // Redraw until a frame draws with none waiting.
        fn settled_shot(scene: &Scene, frame: &FrameDesc, view: &View) -> blam_render::harness::shot::Shot {
            use blam_render::cache::cache_budget::Budget;
            use blam_render::cache::ResourceCaches;
            let gpu = blam_render::harness::device::gpu().expect("a windowless adapter");
            let targets = blam_render::rasterizer::rasterizer_render_targets::SceneTargets::new(gpu, view.size);
            let mut caches = ResourceCaches::new(gpu, Budget::UNLIMITED);
            let visible = blam_render::render::render_visibility::cull(scene, view, None);
            let mut last = None;
            for _ in 0..16 {
                let shot = blam_render::harness::shot::shoot_into(gpu, &targets, |encoder| {
                    blam_render::render::render::run_frame(gpu, frame, scene, &visible, &mut caches, view, encoder, &targets)
                });
                if shot.stats.draws_waiting == 0 {
                    return shot;
                }
                last = Some(shot);
                caches.pipelines.wait_idle();
            }
            last.expect("a frame was drawn")
        }
        let size = [128u32, 128];
        let view = FlyingCamera { fov_y: 1.0, ..FlyingCamera::default() }.view(size);
        // What the CPU expects: the sprite's corners on screen (pixels; the
        // rows taken both ways up, so the box holds the sprite whichever way
        // the shot's rows run) and the occlusion rows.
        let camera = flare_camera(&view);
        let sprite = submit_view_sprites(&d, &light_ahead(), &camera, (1.0, 1.0)).into_iter().next().expect("the flare's sprite");
        let quad = lens_flare_sprite_corners(&sprite, &camera).expect("the sprite's corners");
        let mut sprite_box = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for corner in &quad {
            let (pixel, _) = blam_render::render::render_lens_flares::project(&view, corner.position).expect("the corner is ahead");
            let flipped = size[1] as f32 - pixel[1];
            sprite_box = [sprite_box[0].min(pixel[0]), sprite_box[1].min(pixel[1]).min(flipped), sprite_box[2].max(pixel[0]), sprite_box[3].max(pixel[1]).max(flipped)];
        }
        let rows = occlusion_rows(&d, Some(&light_ahead()), 0, Some(&sprite), &view);
        println!("h2 flare occlusion gate: sprite {sprite:?}; on screen x {:.1}..{:.1}, rows {:.1}..{:.1}; occlusion rows {rows:?}", sprite_box[0], sprite_box[2], sprite_box[1], sprite_box[3]);
        let frame = |with: bool| {
            let mut f = plain_frame(PlainColour::Material, false);
            if with {
                f.stages.push(lens_flare_stage(view, vec![1]));
            }
            f
        };
        // The pixels the flare changes, and those outside its sprite (by 2
        // pixels' margin), each run's stats and sample pixels printed.
        let changed = |wall_y: f32| {
            let s = scene(wall_y);
            let on = settled_shot(&s, &frame(true), &view);
            let off = settled_shot(&s, &frame(false), &view);
            for (name, shot) in [("with the flare", &on), ("without", &off)] {
                let st = &shot.stats;
                println!(
                    "  wall at y {wall_y}, {name}: draws {}, waiting {}, failed {}, frame textures {}, missing textures {}, errors {:?}; centre pixel {:?}, corner pixel {:?}",
                    st.draws,
                    st.draws_waiting,
                    st.pipelines_failed,
                    st.frame_textures,
                    st.missing_textures,
                    st.errors.iter().take(4).collect::<Vec<_>>(),
                    &shot.ldr[((64 * 128 + 64) * 4)..((64 * 128 + 64) * 4 + 4)],
                    &shot.ldr[0..4],
                );
            }
            assert_eq!(on.stats.pipelines_failed, 0, "{:?}", on.stats.errors);
            assert_eq!((on.stats.draws_waiting, off.stats.draws_waiting), (0, 0), "every pipeline settled");
            let (mut count, mut outside) = (0usize, 0usize);
            for (i, (a, b)) in on.ldr.chunks(4).zip(off.ldr.chunks(4)).enumerate() {
                if a != b {
                    count += 1;
                    let (x, y) = ((i % size[0] as usize) as f32 + 0.5, (i / size[0] as usize) as f32 + 0.5);
                    if x < sprite_box[0] - 2.0 || x > sprite_box[2] + 2.0 || y < sprite_box[1] - 2.0 || y > sprite_box[3] + 2.0 {
                        outside += 1;
                    }
                }
            }
            (count, outside, off.stats.draws, off.ldr[((64 * 128 + 64) * 4)..((64 * 128 + 64) * 4 + 4)].to_vec())
        };
        let ((hidden, hidden_outside, wall_draws, wall_centre), (open, open_outside, aside_draws, aside_centre)) = (changed(0.0), changed(50.0));
        // The wall must be drawn where it stands in view, filling the centre
        // (else the hidden case proves nothing), and culled when moved aside.
        assert!(wall_draws > 0 && wall_centre != aside_centre, "the wall in view is drawn ({wall_draws} draws, centre {wall_centre:?} against {aside_centre:?})");
        assert_eq!(aside_draws, 0, "the wall moved aside is out of view");
        println!("h2 flare occlusion gate: {hidden} pixels change behind the wall ({hidden_outside} outside the sprite), {open} with it moved aside ({open_outside} outside)");
        assert_eq!(open_outside, 0, "the flare changes only pixels of its sprite");
        assert!(open > 20, "in view the flare draws");
        assert!(hidden <= 2, "behind the wall the flare draws nothing");
    }
}
