//! CE-WATER (f15): b30's ocean at the user's two cameras (the Baboon shot,
//! cluster 0 of b30a, and Sapien's), drawn through the app's path
//! (`visible_level_layered`, `advance_level`, `scene_at`, the level frame):
//! the water ripples, the ripples move with the level clock, and the base
//! map's mask no longer blots the open sea (see `ce::shaders::water` and
//! `special::water_passes`).

#[cfg(test)]
mod tests {
    use blam_sim::visibility::visibility_collection::CameraClusterState;

    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render_layer_filter::{LevelLayers, layered_frame, visible_level_layered};
    use blam_render::render::render_debug_structure::DebugColour;
    use blam_render::render::render::LevelMoment;
    use blam_render::render::render::advance_level;
    use blam_sim::structures::cluster_partitions::engine_point;
    use blam_render::render::render::scene_at;
    use blam_render::main::main_game::{LevelRequest, LoadedLevel, load_level};
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [1280, 720];
    /// The Baboon shot's camera (status bar), then Sapien's; the yaw and pitch
    /// matched by eye to the user's pictures (the level shot harness).
    const CAMERAS: [([f32; 3], &str); 2] = [([-45.61, 33.55, 22.30], "baboon"), ([-49.64, 37.50, 23.62], "sapien")];
    const YAW: f32 = 3.5;
    const PITCH: f32 = -0.45;

    fn b30() -> Option<std::sync::Arc<LoadedLevel>> {
        let tags = crate::core::test_kits::kit_tags(GameId::HaloCe);
        let file = tags.join("levels/b30/b30.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HCEEK", &file);
            return None;
        }
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::HaloCe,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\b30\\b30".to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("b30 loads"))
    }

    /// `loaded` from `camera` at the still `time` with `layers`, drawn until
    /// every pipeline is built: the LDR picture as stored (rows bottom up).
    fn shoot(loaded: &LoadedLevel, gpu: &Gpu, caches: &mut ResourceCaches, camera: &FlyingCamera, time: f32, layers: LevelLayers) -> Vec<[u8; 4]> {
        let mut walk = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, camera, SIZE, false, &mut walk, layers);
        advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(time));
        let scene = scene_at(&loaded.scene.scene, time);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut last = Vec::new();
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &scene, &visible.visible, caches, &view, encoder, &targets));
            assert!(shot.stats.pipelines_failed == 0 && shot.stats.errors.is_empty(), "{:?}", shot.stats.errors);
            last = shot.ldr;
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.as_chunks::<4>().0.to_vec()
    }

    fn near(a: [u8; 4], b: [u8; 4], within: u8) -> bool {
        a[..3].iter().zip(&b[..3]).all(|(p, q)| p.abs_diff(*q) <= within)
    }

    fn luma(p: [u8; 4]) -> f32 {
        0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
    }

    /// Under the water the sea floor is fogged to one colour (the frame
    /// without transparents shows it flat): the commonest colour of `dry`.
    fn sea_colour(dry: &[[u8; 4]]) -> [u8; 4] {
        let mut counts = std::collections::HashMap::new();
        for p in dry {
            *counts.entry([p[0], p[1], p[2]]).or_insert(0usize) += 1;
        }
        let ([r, g, b], _) = counts.into_iter().max_by_key(|(_, n)| *n).expect("a picture");
        [r, g, b, 255]
    }

    /// The mean luminance step between `picture`'s neighbouring pixels where
    /// both lie in `sea`: the ripples' fine detail.
    fn detail(picture: &[[u8; 4]], sea: &[bool]) -> f32 {
        let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
        let (mut sum, mut n) = (0.0f32, 0usize);
        for y in 0..h - 1 {
            for x in 0..w - 1 {
                let k = y * w + x;
                for other in [k + 1, k + w] {
                    if sea[k] && sea[other] {
                        sum += (luma(picture[k]) - luma(picture[other])).abs();
                        n += 1;
                    }
                }
            }
        }
        sum / n.max(1) as f32
    }

    fn save(name: &str, picture: &[[u8; 4]]) {
        let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") else { return };
        let dir = std::path::PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&dir);
        let row = SIZE[0] as usize;
        let upright: Vec<u8> = picture.chunks_exact(row).rev().flatten().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
        if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], upright) {
            let _ = image.save(dir.join(format!("ce_water_b30_{name}.png")));
        }
    }

    /// How strongly `picture`'s luminance gradients over `region` share one
    /// direction (the structure tensor's coherence, 0 for no preferred
    /// direction, 1 for streaks all one way). The gradients are central
    /// differences: forward ones share the centre pixel, which ties x to y
    /// (independent noise scored 0.5, a pixel checker 1).
    fn coherence(picture: &[[u8; 4]], region: &[bool]) -> f32 {
        let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
        let (mut xx, mut yy, mut xy) = (0.0f64, 0.0f64, 0.0f64);
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let k = y * w + x;
                if !(region[k] && region[k - 1] && region[k + 1] && region[k - w] && region[k + w]) {
                    continue;
                }
                let gx = f64::from(luma(picture[k + 1]) - luma(picture[k - 1]));
                let gy = f64::from(luma(picture[k + w]) - luma(picture[k - w]));
                xx += gx * gx;
                yy += gy * gy;
                xy += gx * gy;
            }
        }
        let trace = xx + yy;
        if trace <= 0.0 {
            return 0.0;
        }
        (((xx - yy) * (xx - yy) + 4.0 * xy * xy).sqrt() / trace) as f32
    }

    /// The metric's own control: stripes all one way are coherent; a field
    /// of independent random pixels (fine detail with no direction) is not,
    /// nor is a pixel checker (no central difference at all).
    #[test]
    fn coherence_tells_streaks_from_fine_detail() {
        let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
        let all = vec![true; w * h];
        let stripes: Vec<[u8; 4]> = (0..w * h).map(|k| if (k / w) % 4 < 2 { [200, 200, 200, 255] } else { [50, 50, 50, 255] }).collect();
        let mut seed = 0x2545_f491_u32;
        let noise: Vec<[u8; 4]> = (0..w * h)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let v = (seed >> 24) as u8;
                [v, v, v, 255]
            })
            .collect();
        assert!(coherence(&stripes, &all) > 0.95);
        let checker: Vec<[u8; 4]> = (0..w * h).map(|k| if (k % w + k / w) % 2 == 0 { [200, 200, 200, 255] } else { [50, 50, 50, 255] }).collect();
        assert!(coherence(&noise, &all) < 0.05, "{}", coherence(&noise, &all));
        assert!(coherence(&checker, &all) < 0.05, "{}", coherence(&checker, &all));
    }

    /// b30's surf at the user's near-shore cameras (f15 shot 397 and
    /// Sapien's): the `waves` shader's detail map stores `map u-scale` 0 and
    /// `v-scale` 18, which the shader postprocess makes `(18, 18)`
    /// (`transparent::map_scale`); read as `(1, 18)` the foam smeared into
    /// streaks along one screen direction. Over the foam (where the transparents
    /// brighten the frame by more than 40 levels) the gradients have no strong
    /// common direction.
    #[test]
    fn b30_surf_has_no_streaks() {
        let Some(loaded) = b30() else { return };
        let Some(gpu) = blam_render::harness::device::gpu_for("b30_surf_has_no_streaks") else { return };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let dry_layers = LevelLayers::parse_off("transparents").expect("a layer");
        let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloCe), None, SIZE);
        for (position, name) in [([-76.50, 29.15, 8.71], "surf_baboon"), ([-77.76, 26.04, 9.04], "surf_sapien")] {
            let camera = FlyingCamera { position: engine_point(position), yaw: 4.4, pitch: -0.75, fov_y, speed: 1.0 };
            let wet = shoot(&loaded, gpu, &mut caches, &camera, 0.0, LevelLayers::ALL_ON);
            let dry = shoot(&loaded, gpu, &mut caches, &camera, 0.0, dry_layers);
            save(name, &wet);
            // The foam: where the water and waves brighten the frame most.
            let surf: Vec<bool> = wet.iter().zip(&dry).map(|(a, b)| luma(*a) - luma(*b) > 40.0).collect();
            let count = surf.iter().filter(|s| **s).count();
            let streaks = coherence(&wet, &surf);
            eprintln!("NOTE b30 {name}: surf {count} px, coherence {streaks:.3}");
            assert!(count * 50 > wet.len(), "{name}: the foam covers 2% of the view ({count} px)");
            // Central differences on the 14:08 and 15:21 shots (Python, the
            // test's own measure): before the fix 0.53 here and 0.51 from
            // Sapien's camera; fixed 0.28 and 0.25. The bar is the Sapien
            // camera's fixed value with a margin, well under either before.
            assert!(streaks < 0.38, "{name}: the surf streaks (coherence {streaks})");
        }
    }

    /// The reflection's tint by its plane (`rasterizer_water_draw`): looking
    /// straight down the plane's normal, the perpendicular tint; along the
    /// surface, the parallel one; from below (a negative dot), the parallel
    /// one too. Control: a group with no plane keeps white.
    #[test]
    fn the_water_tint_follows_the_view_across_its_plane() {
        use blam_render::render_methods::render_method_submit_halo1::materials::CeWaterTint;
        let tint = CeWaterTint { normal: [0.0, 0.0, 1.0], perpendicular: [0.3, 0.5, 0.4], parallel: [1.0, 1.0, 1.0] };
        assert_eq!(tint.constant([0.0, 0.0, -1.0]), [0.3, 0.5, 0.4, 0.0]);
        assert_eq!(tint.constant([1.0, 0.0, 0.0]), [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(tint.constant([0.0, 0.0, 1.0]), [1.0, 1.0, 1.0, 0.0]);
        let half = tint.constant([0.0, 0.866, -0.5]);
        assert!((half[0] - 0.65).abs() < 1e-5, "{half:?}");
        let none = CeWaterTint { normal: [0.0; 3], ..tint };
        assert_eq!(none.constant([0.0, 0.0, -1.0]), [1.0, 1.0, 1.0, 0.0]);
    }

    /// b30's ocean at the user's cameras. The open sea is where the frame
    /// without transparents shows the fogged floor's one colour.
    ///
    /// - Splotches: the base map (`water mask`, alpha 0 in a blot) clamped
    ///   as the game binds it covers one stretch, so over the open sea the
    ///   reflection adds everywhere: under 2% of the sea is left as the bare
    ///   floor (wrapped, the blot repeated into the dark patches of the
    ///   user's shot, each exactly the floor's colour).
    /// - Ripples: the sea has fine detail (a mean neighbouring step above 1
    ///   luminance level, where the control, the floor without the water,
    ///   has none).
    /// - Animate: from 0 s to 2 s most of the sea changes (the ripples scroll);
    ///   the control, one moment drawn twice, is the same picture.
    #[test]
    fn b30_water_ripples_without_splotches() {
        let Some(loaded) = b30() else { return };
        let Some(gpu) = blam_render::harness::device::gpu_for("b30_water_ripples_without_splotches") else { return };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let dry_layers = LevelLayers::parse_off("transparents").expect("a layer");
        let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloCe), None, SIZE);
        for (position, name) in CAMERAS {
            let camera = FlyingCamera { position: engine_point(position), yaw: YAW, pitch: PITCH, fov_y, speed: 1.0 };
            // In time order, so the level's particles only run forward.
            let wet = shoot(&loaded, gpu, &mut caches, &camera, 0.0, LevelLayers::ALL_ON);
            let dry = shoot(&loaded, gpu, &mut caches, &camera, 0.0, dry_layers);
            let later = shoot(&loaded, gpu, &mut caches, &camera, 2.0, LevelLayers::ALL_ON);
            let again = shoot(&loaded, gpu, &mut caches, &camera, 2.0, LevelLayers::ALL_ON);
            save(name, &wet);
            save(&format!("{name}_dry"), &dry);
            let floor = sea_colour(&dry);
            let sea: Vec<bool> = dry.iter().map(|p| near(*p, floor, 3)).collect();
            let sea_count = sea.iter().filter(|s| **s).count();
            let bare = (0..wet.len()).filter(|&k| sea[k] && near(wet[k], dry[k], 2)).count();
            let (wet_detail, dry_detail) = (detail(&wet, &sea), detail(&dry, &sea));
            let moved = (0..wet.len()).filter(|&k| sea[k] && !near(wet[k], later[k], 0)).count();
            let control = later.iter().zip(&again).filter(|(a, b)| a != b).count();
            eprintln!(
                "NOTE b30 {name}: floor {floor:?}, sea {sea_count} px ({:.1}%), bare {bare} px ({:.2}%), detail {wet_detail:.2} (floor {dry_detail:.2}), moved 0→2 s {moved} px ({:.1}%), one moment twice {control} px",
                100.0 * sea_count as f32 / wet.len() as f32,
                100.0 * bare as f32 / sea_count.max(1) as f32,
                100.0 * moved as f32 / sea_count.max(1) as f32,
            );
            assert!(sea_count * 10 > wet.len(), "{name}: the open sea fills a tenth of the view ({sea_count} px)");
            assert!(bare * 50 < sea_count, "{name}: {bare} of {sea_count} sea pixels show the bare floor (the mask's splotches)");
            assert!(dry_detail < 0.2, "{name}: control: the fogged floor is flat ({dry_detail})");
            assert!(wet_detail > 1.0, "{name}: the sea ripples (detail {wet_detail})");
            assert!(control <= 4, "{name}: one moment drawn twice agrees ({control} px)");
            assert!(moved * 2 > sea_count, "{name}: the ripples move with the clock ({moved} of {sea_count})");
        }
    }
}
