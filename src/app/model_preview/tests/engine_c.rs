//! Kit tests that moved back from blam-render: they load objects through the
//! object view's own load (`next::harness::object_shot`, `object_goldens`,
//! `load_model_preview`), which is Baboon's.

// moved from blam-render objects/cloth.rs
#[cfg(all(test, target_os = "macos"))]
mod cloth_flag_tests {
    //! GPU and kit: each game's multiplayer flag, drawn through its game's
    //! object frame on wgpu as the view draws it (`build_object_draws`,
    //! `draw_with_frame`), moves as the clock runs. The controls: the same
    //! moment drawn again (a still frame, Animate off: the clock stands, so
    //! nothing steps) gives the same picture and the same sheet; and the
    //! flag with its sheet hidden differs from it shown (the sheet draws, not
    //! the loaded vertices at the origin).

    use std::sync::Arc;

    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use blam_render::harness::device;
    use blam_render::render::views::render_object_view_draws::build_object_draws;
    use blam_render::render::views::render_object_view::ObjectDraw;
    use blam_render::render::views::render_object_view::draw_with_frame;
    use blam_tags::game::GameId;

    const SIZE: [u32; 2] = [320, 240];
    const FLAG: &str = "objects\\weapons\\multiplayer\\flag\\flag";

    /// `draws` drawn at `frame` until every pipeline and texture landed.
    fn picture(gpu: &Gpu, caches: &mut ResourceCaches, draws: &[Arc<dyn ObjectDraw>], frame: &ModelGpuFrame) -> Vec<u8> {
        let targets = SceneTargets::new(gpu, SIZE);
        let mut last = Vec::new();
        for _ in 0..40 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("cloth test") });
            let stats = draw_with_frame(gpu, draws, frame, caches, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            assert!(stats.errors.is_empty(), "{:?}", stats.errors);
            last = read_back_rgba8(gpu, &targets.ldr);
            if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 && caches.textures.pending() == 0 {
                return last;
            }
            caches.pipelines.wait_idle();
            std::thread::yield_now();
        }
        last
    }

    /// Pixels more than two steps apart in any channel.
    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 2)).count()
    }

    fn draws_for(source: &blam_tags::tag_file_backends::TagSource, frame: &ModelGpuFrame, caches: &mut ResourceCaches) -> Vec<Arc<dyn ObjectDraw>> {
        let (draws, notes) = build_object_draws(&crate::app::model_preview::load::render_host::render_host(), Some(source), frame, &[]).unwrap_or_else(|why| panic!("{why}"));
        assert!(!notes.iter().any(|note| note.contains("drawn plainly")), "{notes:?}");
        for draw in &draws {
            draw.register(&mut caches.shaders);
        }
        draws
    }

    #[test]
    fn each_games_flag_cloth_moves_on_wgpu_and_stands_still_when_the_clock_does() {
        let Some(gpu) = device::gpu_for("each_games_flag_cloth_moves_on_wgpu_and_stands_still_when_the_clock_does") else { return };
        let mut failures = Vec::new();
        let mut tested = 0;
        for game in [GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4] {
            let Some(source) = kit_source(game) else {
                eprintln!("{game:?}: kit skipped");
                continue;
            };
            let shot = Shot { model: FLAG.to_owned(), shaders: true, lights: true, yaw: 1.2, pitch: 0.2, kind: Some("weapon".to_owned()) };
            let loaded = shot_frame(&source, &shot, &ShotOptions::new(game));
            let mut frame = loaded.frame;
            if frame.preview.cloth.is_empty() {
                failures.push(format!("{game:?}: the flag has no cloth"));
                continue;
            }
            let mut caches = ResourceCaches::new(gpu, Budget::default());
            let draws = draws_for(&source, &frame, &mut caches);
            let Some(cloth) = draws.iter().find_map(|draw| draw.cloth()) else {
                failures.push(format!("{game:?}: the game's draw keeps no cloth"));
                continue;
            };
            frame.time = 2.0;
            let early = picture(gpu, &mut caches, &draws, &frame);
            let early_sheet = cloth.writes();
            frame.time = 3.5;
            let late = picture(gpu, &mut caches, &draws, &frame);
            let late_sheet = cloth.writes();
            // The control: the clock stands (Animate off), the frame drawn again.
            let still = picture(gpu, &mut caches, &draws, &frame);
            let still_sheet = cloth.writes();
            let moved = differing(&early, &late);
            let unmoved = differing(&late, &still);
            // The control for the sheet drawing at all: the flag without it.
            // The sheet's batches: those drawing its vertices.
            let sheets: Vec<(usize, usize)> = frame.preview.cloth.iter().map(|at| at.vertex_range()).collect();
            let on_sheet = |vertex: u32| sheets.iter().any(|&(first, count)| (first..first + count).contains(&(vertex as usize)));
            let sheet_batches: Vec<usize> = frame.preview.batches.iter().enumerate().filter(|(_, batch)| frame.preview.indices.get(batch.index_start as usize).is_some_and(|&vertex| on_sheet(vertex))).map(|(index, _)| index).collect();
            let mut bare = frame.clone();
            bare.visible_batches.retain(|index| !sheet_batches.contains(index));
            let bare_draws = draws_for(&source, &bare, &mut caches);
            let without = picture(gpu, &mut caches, &bare_draws, &bare);
            let sheet_pixels = differing(&still, &without);
            eprintln!("NOTE {game:?}: {moved} pixels moved from 2 s to 3.5 s; {unmoved} moved with the clock still; the sheet covers {sheet_pixels} (hidden batches {sheet_batches:?})");
            if early_sheet == late_sheet || early_sheet.is_empty() {
                failures.push(format!("{game:?}: the sheet's vertices did not move with the clock"));
            }
            if late_sheet != still_sheet {
                failures.push(format!("{game:?}: the sheet moved with the clock standing"));
            }
            if moved < 50 {
                failures.push(format!("{game:?}: only {moved} pixels moved as the clock ran"));
            }
            if unmoved != 0 {
                failures.push(format!("{game:?}: {unmoved} pixels moved with the clock standing"));
            }
            if sheet_pixels < 200 {
                failures.push(format!("{game:?}: the sheet draws only {sheet_pixels} pixels"));
            }
            if let Some(dir) = std::env::var_os("BABOON_CLOTH_SHOTS") {
                for (name, pixels) in [("early", &early), ("late", &late), ("bare", &without)] {
                    let row = SIZE[0] as usize * 4;
                    let upright: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
                    let path = std::path::PathBuf::from(&dir).join(format!("cloth_{game:?}_{name}.png"));
                    image::RgbaImage::from_raw(SIZE[0], SIZE[1], upright).expect("a whole picture").save(&path).expect("the PNG saves");
                }
            }
            tested += 1;
        }
        eprintln!("NOTE {tested} games' flags tested");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
