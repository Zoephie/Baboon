//! Kit tests of `blam_render::render::render_transparents_halo1`, read through the preview's harness and kits, so they stay with it.

#[cfg(test)]
mod tests {
    use blam_render::render_methods::render_method_submit::MaterialPasses as _;
    use blam_tags::math::real_math::Aabb;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CompareKey;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::CullKey;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::DrawableTags;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialId;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::StorageData;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::VertexKind;
    #[allow(unused_imports)]
    use blam_sim::bitmaps::bitmap_images::Image;
    #[allow(unused_imports)]
    use blam_sim::render::render_blend_halo1::FramebufferBlend;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::ViewFrame;
    #[allow(unused_imports)]
    use std::sync::Arc;
    use blam_render::render::render_transparents_halo1::*;
    use blam_sim::bitmaps::bitmap_texels::TextureImage;

    fn image() -> Arc<Image> {
        Arc::new(Image::Flat(TextureImage { rgba: Arc::new(vec![255; 4].into()), width: 1, height: 1, repeat_x: true, repeat_y: true, scale: [1.0; 2] }))
    }

    fn sprite(image: &Arc<Image>, x: f32, look: RunLook) -> CeObjectSprite {
        CeObjectSprite { image: image.clone(), look, secondary: None, colors: [[1.0; 4]; 4], corners: [[x, 0.0, 0.0, 0.0, 0.0]; 4] }
    }

    fn looking_along_x() -> ViewFrame {
        ViewFrame { eye: [0.0; 3], forward: [1.0, 0.0, 0.0], right: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0] }
    }

    const ADD: RunLook = RunLook::Effect { blend: FramebufferBlend::Add, nonlinear: false, mode: 0 };
    const OVER: RunLook = RunLook::Effect { blend: FramebufferBlend::AlphaBlend, nonlinear: false, mode: 0 };

    /// A fixed set of records for [`CeFedSprites`].
    struct FixedRecords(StorageData);

    impl blam_render::effects::particle_emitter_material::CornerFeed for FixedRecords {
        fn corners(&self, _part: usize, _view: &blam_sim::render::render_view::View) -> StorageData {
            self.0.clone()
        }
    }

    /// CE-FX-AUDIT: a level part drawn by [`CeFedSprites`] takes the
    /// zsprite's depth (`eff_*_z.psh`: the pixel stands `radius × green`
    /// nearer). A white sprite half a unit behind a wall (the depth cleared
    /// to the wall's) with radius 3 and a green second map draws in front
    /// of it. Controls: the same sprite without the zsprite (mode 0), and
    /// with a second map whose green is 0, draw nothing. A part with no
    /// sprites in the view draws nothing and raises no binding error (the
    /// build-22:07 failure: a 4-byte buffer where `array<Record>` needs 96).
    #[test]
    fn a_fed_zsprite_stands_nearer_by_its_radius() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::render::render_view::DepthConvention;
        use blam_render::effects::effects::PARTICLES;
        use blam_render::effects::effects::add_part;
        use blam_render::effects::effects::particle_stage;
        use blam_render::effects::effects::placeholder_mesh;
        use blam_render::effects::particle_emitter::PARTICLE_ENTRY;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot;
        use blam_render::render::render_stages::ClearValues;
        use blam_render::render::render_stages::FrameDesc;
        use blam_render::render::render_stages::StageDesc;
        use blam_render::render::render_stages::StageKind;
        use blam_render::render::render_stages::TargetRef;
        use blam_render::render::render_stages::TargetSet;
        use blam_tags::math::RealPoint3d;
        const SIZE: [u32; 2] = [160, 120];
        let Some(_gpu) = device::gpu_for("a_fed_zsprite_stands_nearer_by_its_radius") else { return };
        let view = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 }.view(SIZE);
        let wall: [f32; 3] = std::array::from_fn(|k| view.forward[k] * 10.0);
        let clip = view.clip(wall);
        let depth = clip[2] / clip[3];
        let depth = if view.depth == DepthConvention::GlFixup { depth * 0.5 + 0.5 } else { depth };
        let right = view_frame_of_view(&view).right;
        let up = view_frame_of_view(&view).up;
        let corner = |a: f32, b: f32| -> [f32; 3] { std::array::from_fn(|k| view.forward[k] * 10.5 + right[k] * a * 2.0 + up[k] * b * 2.0) };
        let flat = |byte: u8| Arc::new(Image::Flat(TextureImage { rgba: Arc::new(vec![byte, byte, byte, 255].into()), width: 1, height: 1, repeat_x: true, repeat_y: true, scale: [1.0; 2] }));
        let records = |radius: f32| {
            let strip = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(-1.0, 1.0), corner(1.0, 1.0)];
            let mut out = Vec::new();
            for k in STRIP_TRIANGLES {
                let [a, b] = ZSPRITE_UNITS[k];
                out.extend_from_slice(&[strip[k][0], strip[k][1], strip[k][2], 1.0, 0.5, 0.5, a, b]);
                out.extend_from_slice(&[1.0; 4]);
                out.extend_from_slice(&[0.0; 8]);
                out.extend_from_slice(&[radius, 0.0, 0.0, 0.0]);
            }
            StorageData::new(Arc::from(out.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()))
        };
        let drawn_from = |mode: i32, green: u8, fed: StorageData| -> usize {
            let mut scene = Scene::default();
            let look = RunLook::Effect { blend: FramebufferBlend::AlphaBlend, nonlinear: false, mode };
            let feed = Arc::new(FixedRecords(fed));
            let material = CeFedSprites::new(PARTICLE_ENTRY, look, flat(255), Some(flat(green)), feed, 0, 0.0);
            scene.materials.push(MaterialEntry { passes: Arc::new(material) });
            let bounds = Aabb { min: [-20.0; 3], max: [20.0; 3] };
            add_part(&mut scene, placeholder_mesh(6, MaterialId(0), wall, bounds), None);
            let clear = StageDesc {
                name: "clear",
                kind: StageKind::Clear,
                targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: Some(depth), stencil: Some(0) }),
                ..StageDesc::default()
            };
            let mut stage = particle_stage(TargetRef::Ldr, TargetRef::Depth);
            stage.select.tags = PARTICLES;
            let frame = FrameDesc { targets: Vec::new(), stages: vec![clear, stage], shaders: Vec::new() };
            let shot = shoot(&scene, &frame, &view, SIZE);
            assert!(shot.stats.errors.is_empty(), "{:?}", shot.stats.errors);
            shot.ldr.as_chunks::<4>().0.iter().filter(|px| px[0] > 128).count()
        };
        let drawn = |mode: i32, green: u8| drawn_from(mode, green, records(3.0));
        // A view where the part has no sprites binds one zero record (the
        // stage's storage binding needs one) and draws nothing, without error.
        assert_eq!(drawn_from(3, 255, StorageData::new(Arc::from(Vec::new()))), 0, "an empty part draws nothing");
        let zsprite = drawn(3, 255);
        let plain = drawn(0, 255);
        let flat_map = drawn(3, 0);
        println!("zsprite {zsprite} px, without the zsprite {plain} px, green 0 {flat_map} px");
        assert!(zsprite > 1000, "the zsprite stands in front of the wall ({zsprite} px)");
        assert_eq!(plain, 0, "control: without the zsprite the wall hides it");
        assert_eq!(flat_map, 0, "control: a green of 0 moves nothing");
    }

    /// A level part sorts from its sprites' corners (the group's centroid),
    /// not its set's origin: two sprites at x = 2 and x = 6 give x = 4, and
    /// `sort bias` (offset −0.25) puts the point a quarter unit nearer the
    /// eye. Control: a part with no sprites keeps its part's point (none).
    #[test]
    fn a_fed_part_sorts_from_its_sprites_centroid() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::effects::particle_emitter::PARTICLE_ENTRY;
        use blam_tags::math::RealPoint3d;
        let mut floats = Vec::new();
        for x in [2.0, 6.0] {
            let sprite = CeObjectSprite { image: image(), look: OVER, secondary: None, colors: [[1.0; 4]; 4], corners: [[x, -1.0, 0.0, 0.0, 0.0], [x, 1.0, 0.0, 1.0, 0.0], [x, -1.0, 2.0, 0.0, 1.0], [x, 1.0, 2.0, 1.0, 1.0]] };
            sprite_records(&sprite, &mut floats);
        }
        let bytes: Vec<u8> = floats.iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(records_centroid(&bytes), Some([4.0, 0.0, 1.0]));
        let view = FlyingCamera { position: RealPoint3d { x: -5.0, y: 0.0, z: 1.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 }.view([64, 64]);
        let fed = |data: Vec<u8>, offset: f32| CeFedSprites::new(PARTICLE_ENTRY, OVER, image(), None, Arc::new(FixedRecords(StorageData::new(Arc::from(data)))), 0, offset);
        let (plain, _) = fed(bytes.clone(), 0.0).view_sort(&view).expect("sprites sort from their centroid");
        let (biased, _) = fed(bytes, -0.25).view_sort(&view).expect("sprites sort from their centroid");
        assert!((plain[0] - 4.0).abs() < 1e-5);
        let toward: f32 = (0..3).map(|k| (plain[k] - biased[k]) * view.forward[k]).sum();
        assert!((toward - 0.25).abs() < 1e-5, "sort bias: a quarter unit nearer ({toward})");
        assert!(fed(Vec::new(), 0.0).view_sort(&view).is_none(), "control: no sprites, the part's own point");
    }

    fn view_frame_of_view(view: &blam_sim::render::render_view::View) -> ViewFrame {
        blam_sim::render::render_view::view_frame_of(view)
    }

    /// Sprites of one key make one group at the mean of their corners (a
    /// bolt's at the middle of its bounds), groups in first-seen order; the
    /// bias sorts a quarter unit nearer. Control: by the mean, the bolt
    /// would sort elsewhere.
    #[test]
    fn groups_gather_by_key_at_their_centroid() {
        let map = image();
        let mut groups = Groups::default();
        groups.push((SpriteSource::Particle, 7, 0), false, false, sprite(&map, 2.0, ADD));
        groups.push((SpriteSource::Lightning, 0, 0), true, true, sprite(&map, 1.0, ADD));
        groups.push((SpriteSource::Particle, 7, 0), false, false, sprite(&map, 6.0, ADD));
        groups.push((SpriteSource::Lightning, 0, 0), true, true, sprite(&map, 9.0, ADD));
        groups.push((SpriteSource::Lightning, 0, 0), true, true, sprite(&map, 9.0, ADD));
        let groups = groups.finish();
        let view = looking_along_x();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].z_sort(&view), -4.0, "the particles' mean");
        assert_eq!(groups[1].z_sort(&view), -5.0 + CE_SORT_BIAS, "the bolt's middle, biased nearer");
        assert_ne!(mean_corner(groups[1].sprites.iter().map(|s| &s.corners))[0], 5.0, "the mean differs: the control");
    }

    /// Consecutive sprites of one map and look share a run; a change of
    /// look starts another without reordering, as does a different map; a
    /// run is cut at the slot's size. Keys are the group's z_sort, or 0 when
    /// the transparents do not sort the groups in.
    #[test]
    fn runs_keep_the_order_and_split_at_a_change() {
        let (a, b) = (image(), image());
        let sprites = vec![sprite(&a, 1.0, ADD), sprite(&a, 1.0, ADD), sprite(&a, 1.0, OVER), sprite(&b, 1.0, OVER), sprite(&b, 1.0, OVER)];
        let group = CeSpriteGroup { centroid: [3.0, 0.0, 0.0], sort_bias: false, sprites };
        let runs = sprite_runs(std::slice::from_ref(&group), &looking_along_x(), true);
        assert_eq!(runs.iter().map(|run| run.sprites).collect::<Vec<_>>(), [2, 1, 2]);
        assert!(runs.iter().all(|run| run.z_sort == -3.0));
        assert_eq!(runs[0].records.bytes.len(), 2 * 6 * RECORD_FLOATS * 4);
        let unsorted = sprite_runs(std::slice::from_ref(&group), &looking_along_x(), false);
        assert!(unsorted.iter().all(|run| run.z_sort == 0.0));
        let many = CeSpriteGroup { centroid: [0.0; 3], sort_bias: false, sprites: vec![sprite(&a, 0.0, ADD); SPRITES_PER_SLOT + 3] };
        let cut = sprite_runs(std::slice::from_ref(&many), &looking_along_x(), true);
        assert_eq!(cut.iter().map(|run| run.sprites).collect::<Vec<_>>(), [SPRITES_PER_SLOT, 3]);
    }

    /// A sprite's records are its strip's two triangles (0 1 2, 2 1 3), each
    /// corner with its zsprite unit in `build_sprite`'s order.
    #[test]
    fn records_are_the_strip_triangles() {
        let map = image();
        let mut s = sprite(&map, 0.0, ADD);
        s.corners = std::array::from_fn(|k| [k as f32, 0.0, 0.0, 0.5, 0.25]);
        let mut out = Vec::new();
        sprite_records(&s, &mut out);
        assert_eq!(out.len(), 6 * RECORD_FLOATS);
        let xs: Vec<f32> = out.chunks(RECORD_FLOATS).map(|record| record[0]).collect();
        assert_eq!(xs, [0.0, 1.0, 2.0, 2.0, 1.0, 3.0]);
        let second = &out[RECORD_FLOATS..2 * RECORD_FLOATS];
        assert_eq!(&second[4..8], &[0.5, 0.25, 0.0, 1.0], "corner 1's map coordinates and unit");
    }

    /// The group state: tested at or nearer under reversed depth, no write,
    /// no culling, colour only; an add and a plain light volume add, a plain
    /// antenna blends over.
    #[test]
    fn the_sprite_state_is_the_group_state() {
        let state = sprite_state(ADD);
        assert_eq!(state.depth_compare, CompareKey::new(wgpu::CompareFunction::GreaterEqual));
        assert!(!state.depth_write);
        assert_eq!(state.cull, CullKey::NONE);
        assert_eq!(state.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_ne!(sprite_state(RunLook::Plain { additive: true }).blend, sprite_state(RunLook::Plain { additive: false }).blend);
        assert_eq!(kind_of(RunLook::Plain { additive: false })[3], 1.0);
        assert_eq!(kind_of(ADD)[0], 3.0, "add is the list's fourth");
    }

    /// The list of loads whose plays run keeps each load apart: noted
    /// running, one load answers and another does not (the control); noted
    /// stopped, it answers no more, and `ce_events_running` (the CE rule's
    /// `runs_on`) asks it under wgpu.
    #[test]
    fn a_load_noted_running_is_answered_until_it_stops() {
        let (load, other) = (0x517e_0001_u64, 0x517e_0002_u64);
        assert!(!events_running(load));
        note_events_running(load, true);
        assert!(events_running(load));
        assert!(blam_render::effects::effects_halo1::ce_events_running(load), "runs_on asks the object view");
        assert!(!events_running(other), "another load: the control");
        note_events_running(load, true);
        note_events_running(load, false);
        assert!(!events_running(load), "noted twice, stopped once");
        assert!(!blam_render::effects::effects_halo1::ce_events_running(load));
    }

    /// With `BLAM_TEST_HCEEK`: the cyborg's held rifle's `fire bullet`,
    /// played, keeps the view drawing under wgpu while its particles live
    /// (the feed's bake steps the simulations and notes them), and lets it
    /// rest once they are gone. The control: the same frames unplayed are
    /// never running.
    #[test]
    fn a_played_event_keeps_the_object_view_drawing() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::app::model_preview::harness::shot::Shot;
        use crate::app::model_preview::harness::shot::ShotOptions;
        use crate::app::model_preview::harness::shot::shot_frame;
        use blam_tags::game::GameId;
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("a_played_event_keeps_the_object_view_drawing: kit skipped (no Halo CE kit)");
            return;
        };
        let shot = Shot { model: "characters\\cyborg\\cyborg".to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("biped".to_owned()) };
        let options = ShotOptions { weapon: Some("weapons\\assault rifle\\assault rifle".to_owned()), time: 10.0, ..ShotOptions::new(GameId::HaloCe) };
        let loaded = shot_frame(&source, &shot, &options);
        let fire = loaded
            .data
            .model
            .ce
            .effects
            .iter()
            .position(|effect| effect.event.as_ref().is_some_and(|event| event.name == "firing effect: fire bullet"))
            .expect("the held rifle's firing effect is listed");
        // Frames a sixtieth apart from 10 s, the play from the second on;
        // the frames each ran. The play ejects a casing
        // (`casing h ar bullet.particle`) that lives 30 s, so the frames run
        // 40 s, past it.
        const STEPS: usize = 40 * 60;
        let run = |played: bool| {
            let feed = CeSpriteFeed::new(true);
            let mut frame = loaded.frame.clone();
            let mut running = Vec::new();
            for step in 0..STEPS {
                frame.time = 10.0 + step as f32 / 60.0;
                if played && step == 1 {
                    frame.ce.plays.counts[fire] = 1;
                }
                feed.bake(&frame, 256);
                if events_running(frame.geometry_id) {
                    running.push(step);
                }
            }
            note_events_running(frame.geometry_id, false);
            running
        };
        let unplayed = run(false);
        assert!(unplayed.is_empty(), "unplayed, nothing runs: {unplayed:?}");
        let played = run(true);
        eprintln!("played: running at {} of {STEPS} frames, from {:?} to {:?}", played.len(), played.first(), played.last());
        assert!(!played.is_empty(), "the play runs");
        assert!(played.last().is_some_and(|last| *last < STEPS - 1), "and stops once its particles are gone");
    }

    /// A slot with no run answers no pass; the slots are one transparent
    /// instance tagged OBJECT.
    #[test]
    fn slots_without_a_run_draw_nothing() {
        let mut scene = Scene::default();
        let slots = add_sprite_slots(&mut scene, blam_render::render_methods::render_method_submit_halo1::materials::TRANSPARENT, Arc::new(CeSpriteFeed::new(true)));
        assert_eq!(slots.materials.len(), SPRITE_SLOTS);
        assert_eq!(scene.instances[slots.instance as usize].tags, DrawableTags::OBJECT);
        assert!(slots.materials[0].pass(blam_render::render_methods::render_method_submit_halo1::materials::TRANSPARENT, VertexKind::World).is_none());
        assert_eq!(slots.feed.counts(), (0, 0, 0));
    }
}

