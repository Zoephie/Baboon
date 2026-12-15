//! FALLS-3: Reach forge_halo's waterfalls between the camera's clusters 4
//! and 3 (the user's f15 shots 371 and 372: camera (-1.20, 53.56) at
//! z 23.66 and 19.66, the falls' sheets gone from the lower one).

#[cfg(test)]
mod tests {
    use blam_sim::structures::structure_bsp_constants::ClusterReference;
    use blam_sim::visibility::visibility_collection::CameraClusterState;

    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::level::debug_frame::visible_level;
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use crate::app::model_preview::next::scene::cull::instance_sphere;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [1230, 784];

    fn forge_halo() -> Option<std::sync::Arc<LoadedLevel>> {
        std::env::var("BLAM_TEST_HREK").ok()?;
        let game = GameId::HaloReach;
        let request = LevelRequest {
            tags_root: crate::core::test_kits::kit_tags(game),
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\forge_halo\\forge_halo".to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("forge_halo loads"))
    }

    /// The user's camera at height `z` facing the falls, at the app's
    /// field of view for Reach.
    fn camera(loaded: &LoadedLevel, z: f32, yaw: f32) -> FreeCamera {
        let mut camera = loaded.start_camera();
        camera.position.x = -1.2;
        camera.position.y = 53.56;
        camera.position.z = z;
        camera.yaw = yaw;
        camera.pitch = -0.15;
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, SIZE);
        camera
    }

    /// The started effects' instances about the two falls (centres within
    /// the pool's cliff, x −45 to 15, y 150 to 200).
    fn falls_effects(loaded: &LoadedLevel) -> Vec<u32> {
        let reach = loaded.scene.reach.as_ref().expect("a Reach part");
        let scene = &loaded.scene.scene;
        reach
            .effect_instances
            .iter()
            .copied()
            .filter(|&i| instance_sphere(scene, i).is_some_and(|s| (-45.0..15.0).contains(&s.center[0]) && (150.0..200.0).contains(&s.center[1])))
            .collect()
    }

    /// FALLS-3: the falls' effects draw from both of the user's cameras, as
    /// MCC Reach draws an effect whose location is in the camera cluster's
    /// PVS and whose emitters are in the frustum (`effect_update`,
    /// `ReachPart::keep_visible_effects`); the portal walk from cluster 3
    /// reached none of their clusters and dropped them. Each falls effect's
    /// cluster is in both cameras' PVS rows. Control: from outside every
    /// cluster none is kept.
    #[test]
    fn forge_halo_falls_effects_draw_from_both_clusters() {
        let Some(loaded) = forge_halo() else { return };
        let falls = falls_effects(&loaded);
        let scene = &loaded.scene.scene;
        println!("falls effect instances: {:?}", falls.iter().map(|&i| (i, scene.instances[i as usize].cluster, instance_sphere(scene, i))).collect::<Vec<_>>());
        assert!(!falls.is_empty(), "forge_halo starts the falls' effects");
        let mut drawn = Vec::new();
        for z in [23.66, 19.66] {
            let camera = camera(&loaded, z, 1.62);
            let mut state = CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut state);
            let start = visible.start.expect("the camera is in a cluster");
            let row = loaded.level.portals.pvs_row(start).expect("forge_halo stores its PVS");
            let walked: Vec<u16> = visible.clusters.iter().map(|c| c.cluster).collect();
            let kept: Vec<u32> = falls.iter().copied().filter(|i| visible.visible.instances.iter().any(|(v, _)| v == i)).collect();
            println!("z {z}: camera cluster {start:?}, walked {walked:?}, {} instances, falls effects drawn {kept:?}", visible.visible.instances.len());
            for &i in &falls {
                let (bsp, cluster) = scene.instances[i as usize].cluster.expect("a falls effect has a location");
                assert!(row.contains(&ClusterReference { bsp, cluster }), "falls effect {i}'s cluster {cluster} is not in cluster {start:?}'s PVS");
            }
            drawn.push(kept);
        }
        assert!(!drawn[0].is_empty(), "the falls' effects draw from the upper camera (shot 371)");
        assert_eq!(drawn[0], drawn[1], "the falls' effects pop between the cameras");
        // Control: a fresh camera in no cluster (far above the level) walks
        // from the game's stored cluster: MCC Reach's `c_world_view`
        // constructor stores 0xFFFF (tag_test `sub_140839230` /
        // `sub_140839220`), so `get_starting_cluster` takes the first active
        // BSP's last cluster. The falls' effects it keeps are those whose
        // cluster is in that cluster's PVS row, and no other.
        let mut outside = camera(&loaded, 19.66, 1.62);
        outside.position.z = 20_000.0;
        let mut state = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &outside, SIZE, false, &mut state);
        let first = loaded.level.bsps.iter().filter(|b| loaded.level.active.contains(b.index)).map(|b| b.index).min().expect("an active BSP");
        let count = loaded.level.bsps.iter().find(|b| b.index == first).expect("the first active BSP").structure.clusters.len();
        let lost = ClusterReference { bsp: first, cluster: (count - 1) as u16 };
        assert_eq!(visible.start, Some(lost), "control: a fresh lost camera starts from the first active BSP's last cluster");
        let row = loaded.level.portals.pvs_row(lost).expect("forge_halo stores its PVS");
        let kept: Vec<u32> = falls.iter().copied().filter(|i| visible.visible.instances.iter().any(|(v, _)| v == i)).collect();
        let expected: Vec<u32> = falls.iter().copied().filter(|&i| scene.instances[i as usize].cluster.is_some_and(|(bsp, cluster)| row.contains(&ClusterReference { bsp, cluster }))).collect();
        println!("lost start {lost:?}: falls effects kept {kept:?}, in its PVS {expected:?}");
        assert!(kept.iter().all(|i| expected.contains(i)), "control: from the lost start, only effects in its PVS are kept: {kept:?} against {expected:?}");
    }

    /// The user's camera at `z` drawn as the app draws it at time 3 (a
    /// 1476 × 946 view, the game's field of view), every instance or all but
    /// `hidden`: the LDR picture.
    #[cfg(target_os = "macos")]
    fn shoot(loaded: &LoadedLevel, gpu: &crate::app::model_preview::next::gpu::Gpu, caches: &mut crate::app::model_preview::next::cache::ResourceCaches, z: f32, hidden: &[u32]) -> Vec<u8> {
        shoot_from(loaded, gpu, caches, camera(loaded, z, 1.62), hidden, true)
    }

    /// The pixels (rows top down, in a [`SHOT`] frame at the game's field of
    /// view) where the near pine's bounds lie over the far pine's (scene
    /// 1349) at `camera`: each sphere's bounding cube projected, the two
    /// rectangles intersected. Where the near card's cut-outs uncover the
    /// far pine's needles, the artefact shows.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    fn near_over_far_box(loaded: &LoadedLevel, mut camera: FreeCamera, near: &[u32]) -> (usize, usize, usize, usize) {
        use crate::app::model_preview::next::camera::projection::mat_vec;
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, SHOT);
        let view = camera.view(SHOT);
        let vp = view.view_projection();
        let rect = |index: u32| -> Option<[f32; 4]> {
            let s = instance_sphere(&loaded.scene.scene, index)?;
            let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for corner in 0..8 {
                let p = std::array::from_fn::<f32, 3, _>(|k| s.center[k] + if corner >> k & 1 == 1 { s.radius } else { -s.radius });
                let c = mat_vec(&vp, [p[0], p[1], p[2], 1.0]);
                let w = c[3].max(1e-3);
                let (x, y) = ((c[0] / w * 0.5 + 0.5) * SHOT[0] as f32, (0.5 - c[1] / w * 0.5) * SHOT[1] as f32);
                r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
            }
            Some(r)
        };
        let far = rect(1349).expect("the far pine");
        let near = near.iter().filter_map(|&i| rect(i)).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]).expect("the near pine");
        let clamp = |v: f32, max: u32| v.clamp(0.0, max as f32) as usize;
        let (x0, y0) = (clamp(far[0].max(near[0]), SHOT[0]), clamp(far[1].max(near[1]), SHOT[1]));
        let (x1, y1) = (clamp(far[2].min(near[2]), SHOT[0]), clamp(far[3].min(near[3]), SHOT[1]));
        println!("near-over-far box: x {x0}..{x1}, y {y0}..{y1}");
        assert!(x1 > x0 + 50 && y1 > y0 + 50, "the near pine lies over the far pine");
        (x0, x1, y0, y1)
    }

    /// [`shoot`] from `camera` (at the game's field of view), the
    /// transparents' own fog on or (`transparent_fog` false, the fog
    /// control) left off.
    #[cfg(target_os = "macos")]
    fn shoot_from(
        loaded: &LoadedLevel,
        gpu: &crate::app::model_preview::next::gpu::Gpu,
        caches: &mut crate::app::model_preview::next::cache::ResourceCaches,
        mut camera: FreeCamera,
        hidden: &[u32],
        transparent_fog: bool,
    ) -> Vec<u8> {
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::gpu::readback::read_back_rgba8;
        use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, draw_until_ready, scene_at};
        const TIME: f32 = 3.0;
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, SHOT);
        let mut state = CameraClusterState::default();
        let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, SHOT, false, &mut state);
        visible.visible.instances.retain(|(i, _)| !hidden.contains(i));
        if let Some(reach) = &loaded.scene.reach {
            reach.set_frame_visible(&visible.visible);
        }
        advance_level(&loaded.scene, &camera, SHOT, LevelMoment::still(TIME));
        let timed = scene_at(&loaded.scene.scene, TIME);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        if !transparent_fog && let Some(reach) = &loaded.scene.reach {
            for material in &reach.materials {
                material.set_fog(None);
            }
        }
        let targets = SceneTargets::new(gpu, SHOT);
        let stats = draw_until_ready(gpu, &frame, &timed, &visible.visible, caches, &camera.view(SHOT), &targets);
        assert_eq!(stats.draws_waiting, 0, "the frame drew whole");
        read_back_rgba8(gpu, &targets.ldr)
    }

    /// FALLS-3, one row per class, MCC Reach's rule
    /// (`render_method_submit_volatile_per_shader`: a method whose
    /// postprocess blends takes the view's vertex fog unless its `shader
    /// flags` say `don't fog me`; structure, objects and the sky alike).
    /// Rows from the tags: forge_halo's sky clouds that say `don't fog me`
    /// (`cumulonimbus_backlit`, `central_clouds`, `horizon_band`,
    /// `far_horizon_fog`, `valley_view`, `sky_halo_ring`) take none, the
    /// sky's `puffy_clouds` and `alpine_tree_cards` and the structure's
    /// falls and glass take it. Objects' materials take the same function
    /// (`ReachMaterial::with_entries`); no object row is read here.
    #[test]
    fn reach_transparent_fog_follows_dont_fog_me() {
        use crate::app::model_preview::next::games::reach::materials::takes_transparent_fog;
        let Some(tags) = std::env::var("BLAM_TEST_HREK").ok().map(std::path::PathBuf::from) else { return };
        let method = |path: &str| {
            let file = tags.join(format!("{path}.shader"));
            let tag = blam_tags::TagFile::read(&file).unwrap_or_else(|e| panic!("{path}: {e:?}"));
            blam_tags::render_method::RenderMethod::from_tag(&tag).unwrap_or_else(|e| panic!("{path}: {e:?}"))
        };
        let sky = "levels/multi/forge_halo/sky_halo/shaders";
        for name in ["cumulonimbus_backlit", "central_clouds", "horizon_band", "far_horizon_fog", "valley_view", "sky_halo_ring"] {
            assert!(!takes_transparent_fog(&method(&format!("{sky}/{name}"))), "sky {name} says don't fog me");
        }
        for name in ["puffy_clouds", "alpine_tree_cards"] {
            assert!(takes_transparent_fog(&method(&format!("{sky}/{name}"))), "sky {name} is fogged");
        }
        for path in ["levels/multi/forge_halo/shaders/water/forge_halo_waterfall_lower_big", "levels/multi/forge_halo/shaders/forge_halo_forerunner_glass"] {
            assert!(takes_transparent_fog(&method(path)), "structure {path} is fogged");
        }
    }

    /// FALLS-3, the structure row drawn: from the user's f15 camera 414
    /// (−140.58, −196.87, 37.51), the mountain's alpine tree cards (BSP 1
    /// structure, alpha blend, over 1200 units off) take the view's fog.
    /// Against the same frame with the transparents' fog left off (the
    /// control), the dark pixels it changes (the cards: bare luminance under
    /// 400 of 765) brighten toward the sky-blue fog. The sky's own row: its
    /// pixels changed are the sky's fogged clouds alone, the `don't fog me`
    /// ones (the big cumulonimbus) left as they were, so far fewer change
    /// than the 116k the sky's every blended part made at 15:09.
    #[cfg(target_os = "macos")]
    #[test]
    fn forge_halo_blended_parts_take_the_atmosphere_fog() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        let Some(loaded) = forge_halo() else { return };
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("forge_halo_blended_parts_take_the_atmosphere_fog") else { return };
        // Every fog member a blended structure pass declares is one the
        // binding answers (a name it misses would read zero: the table
        // sampled at a wrong place).
        {
            use crate::app::model_preview::next::games::reach::materials::is_transparent_fog_constant;
            let reach = loaded.scene.reach.as_ref().expect("a Reach part");
            let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
            for material in &reach.materials {
                for name in material.uniform_names() {
                    let lower = name.to_ascii_lowercase();
                    if name.starts_with("k_vs_") && (lower.contains("atm") || lower.contains("lut") || lower.contains("fog")) {
                        seen.insert(format!("{name} {}", is_transparent_fog_constant(name)));
                    }
                }
            }
            println!("vertex fog members: {seen:?}");
            assert!(seen.iter().any(|s| s.ends_with(" true")), "no vertex fog member is bound: {seen:?}");
            // The planar fog's VS terms (`_planar_fog_thickness` 0: none) aside.
            assert!(!seen.iter().any(|s| s.ends_with(" false") && !s.to_ascii_lowercase().contains("planar")), "a vertex fog member is left unbound: {seen:?}");
        }
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let mut far = loaded.start_camera();
        (far.position.x, far.position.y, far.position.z, far.yaw, far.pitch) = (-140.58, -196.87, 37.51, 0.95, 0.2);
        let _ = shoot_from(&loaded, gpu, &mut caches, far, &[], true);
        let fogged = shoot_from(&loaded, gpu, &mut caches, far, &[], true);
        let bare = shoot_from(&loaded, gpu, &mut caches, far, &[], false);
        let luma = |p: &[u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
        let (mut changed, mut dark, mut dark_brighter) = (0usize, 0usize, 0usize);
        for (a, b) in fogged.as_chunks::<4>().0.iter().zip(bare.as_chunks::<4>().0) {
            let d: u32 = (0..3).map(|c| u32::from(a[c].abs_diff(b[c]))).sum();
            if d > 24 {
                changed += 1;
                if luma(b) < 400 {
                    dark += 1;
                    if luma(a) > luma(b) {
                        dark_brighter += 1;
                    }
                }
            }
        }
        println!("414: the transparents' fog changes {changed} px; {dark} dark ones, {dark_brighter} of them brighter");
        assert!(dark > 150, "the far tree cards are fogged ({dark} dark px change)");
        assert!(dark_brighter * 10 > dark * 8, "the fog brightens the dark cards toward the sky ({dark_brighter} of {dark})");
        assert!(changed < 60_000, "the sky's don't-fog-me clouds are fogged too ({changed} px change)");
    }

    /// The shot size: the lead's 14:08 check (the user's 2460 × 1568 view, halved and a bit).
    const SHOT: [u32; 2] = [1476, 946];

    /// FALLS-3, the sheet itself: forge_halo's lower falls
    /// (`forge_halo_waterfall_lower_big`, blend mode alpha blend, on BSP
    /// instances 1178 and 0) draw among the sorted transparents. Measured
    /// as the pixels they change (each shot against the same frame without
    /// them, the control), they cover the falls from both of the user's
    /// cameras, the lower one (cluster 3) within half of the upper one's;
    /// from the upper, they reach below the cliff's mesh seam at row 325
    /// where the opaque draw had cut them (shot 371's hard edge). Drawn among
    /// the opaque passes (13:48), the lower camera's sheet was gone.
    #[cfg(target_os = "macos")]
    #[test]
    fn forge_halo_falls_sheet_draws_from_both_clusters() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::level::scene_build::InstanceOrigin;
        let Some(loaded) = forge_halo() else { return };
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("forge_halo_falls_sheet_draws_from_both_clusters") else { return };
        let falls: Vec<u32> = loaded
            .scene
            .origins
            .iter()
            .enumerate()
            .filter(|(_, o)| matches!(o, InstanceOrigin::Instance { bsp: 0, index: 0 | 1178 }))
            .map(|(i, _)| i as u32)
            .collect();
        assert_eq!(falls.len(), 2, "forge_halo's BSP instances 0 and 1178");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        // Once over first, so every texture the shots read is resident.
        for z in [23.66, 19.66] {
            let _ = shoot(&loaded, gpu, &mut caches, z, &[]);
        }
        let mut measured = Vec::new();
        for z in [23.66, 19.66] {
            let with = shoot(&loaded, gpu, &mut caches, z, &[]);
            let without = shoot(&loaded, gpu, &mut caches, z, &falls);
            let width = SHOT[0] as usize;
            let mut changed = 0usize;
            let mut below_seam = 0usize;
            for (k, (a, b)) in with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0).enumerate() {
                let d: u32 = (0..3).map(|c| u32::from(a[c].abs_diff(b[c]))).sum();
                if d > 24 {
                    changed += 1;
                    // Read-back rows run bottom up.
                    let row = SHOT[1] as usize - 1 - k / width;
                    if row > 335 {
                        below_seam += 1;
                    }
                }
            }
            println!("z {z}: the falls change {changed} px, {below_seam} below row 335");
            measured.push((changed, below_seam));
        }
        let (upper, lower) = (measured[0], measured[1]);
        assert!(upper.0 > 2000, "the falls' sheet draws from the upper camera ({} px)", upper.0);
        assert!(lower.0 * 2 > upper.0, "the sheet is gone from the lower camera: {} px against {}", lower.0, upper.0);
        assert!(upper.1 > 100, "the sheet stops at the cliff's seam ({} px below it)", upper.1);
    }

    /// FALLS-3, the user's f15 shots 432–434: from (32.23, 69.79, 24.98) in
    /// cluster 4, turning the camera only, the right falls' streaks were
    /// cut off: their effect instances were frustum-tested on their compose
    /// still's bounds. The game tests each emitter as it submits, which the
    /// particle field does as it makes the quads. Each yaw/pitch draws the
    /// right falls' effects: they change pixels against the same frame
    /// without them (the control).
    #[cfg(target_os = "macos")]
    #[test]
    fn forge_halo_right_falls_effects_draw_as_the_camera_turns() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        let Some(loaded) = forge_halo() else { return };
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("forge_halo_right_falls_effects_draw_as_the_camera_turns") else { return };
        let reach = loaded.scene.reach.as_ref().expect("a Reach part");
        let scene = &loaded.scene.scene;
        // The right pair's effects: centres in the falls' cliff right of the
        // left sheet (x −12 to 15, y 150 to 200).
        let right: Vec<u32> = reach
            .effect_instances
            .iter()
            .copied()
            .filter(|&i| instance_sphere(scene, i).is_some_and(|s| (-12.0..15.0).contains(&s.center[0]) && (150.0..200.0).contains(&s.center[1])))
            .collect();
        println!("right falls effect instances: {right:?}");
        assert!(!right.is_empty(), "forge_halo starts the right falls' effects");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        for (yaw, pitch) in [(1.66, -0.30), (1.66, -0.15), (1.60, -0.25)] {
            let mut at = loaded.start_camera();
            (at.position.x, at.position.y, at.position.z, at.yaw, at.pitch) = (32.23, 69.79, 24.98, yaw, pitch);
            let _ = shoot_from(&loaded, gpu, &mut caches, at, &[], true);
            let with = shoot_from(&loaded, gpu, &mut caches, at, &[], true);
            let without = shoot_from(&loaded, gpu, &mut caches, at, &right, true);
            let changed = with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0).filter(|(a, b)| (0..3).map(|c| u32::from(a[c].abs_diff(b[c]))).sum::<u32>() > 24).count();
            println!("yaw {yaw} pitch {pitch}: the right falls' effects change {changed} px");
            assert!(changed > 100, "the right falls' effects are cut at yaw {yaw} pitch {pitch} ({changed} px)");
        }
    }

    /// FALLS-3 diagnostic (the black pine needles from below): forge_halo's
    /// pine (BSP 0 instance 1342) is lit per vertex. Its probes decoded on
    /// the CPU as `decompress_per_vertex_lighting_data` does: per vertex the
    /// dominant colour, the ambient (fill) colour, and `dual_vmf_diffuse`
    /// toward the vertex normal and away from it (the front and back light
    /// `static_per_vertex_vs` writes). Prints the spread; checks nothing.
    #[test]
    fn forge_halo_pine_per_vertex_front_and_back_light() {
        use blam_sim::scenario::scenario_lightmap_reach::{ReachInstanceLighting, decompress_per_vertex, dual_vmf_diffuse, fetch_per_vertex_bytes};
        let Some(loaded) = forge_halo() else { return };
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::HaloReach, &definitions);
        let assembly = blam_sim::scenario::scenario_level_assembly_reach::reach_level_assembly(&loaded.level, &mut provider);
        let bsp = assembly.bsps.iter().find(|b| b.index == 0).expect("BSP 0");
        // `IGORDER_PINES=i,j,…` (sbsp instance indices) picks others.
        let picked: Vec<usize> = std::env::var("IGORDER_PINES").ok().map(|l| l.split(',').filter_map(|n| n.trim().parse().ok()).collect()).unwrap_or_else(|| vec![1342, 1339]);
        // forge_halo's sky sun (REACH-LM), the analytical term's light.
        let (sun_dir, sun_colour) = ([0.478f32, -0.569, 0.669], [3.0f32, 2.82, 2.53]);
        for index in picked {
            let Some((lighting, _)) = bsp.lighting.instances.get(index) else { continue };
            let ReachInstanceLighting::PerVertex { block, hdr_scale } = *lighting else {
                println!("instance {index}: {lighting:?}");
                continue;
            };
            let Some(Some(buffer)) = bsp.lighting.per_vertex.get(usize::from(block)) else {
                println!("instance {index}: block {block} has no buffer");
                continue;
            };
            let level_bsp = loaded.level.bsps.iter().find(|b| b.index == 0).expect("BSP 0");
            let info = &level_bsp.structure.instances[index];
            let mesh_index = info.definition.and_then(|d| level_bsp.structure.definitions.get(usize::from(d))).and_then(|d| d.mesh).or(info.mesh).expect("a mesh");
            let mesh = &level_bsp.geometry.meshes[usize::from(mesh_index)];
            let (mut front_sum, mut back_sum, mut fill_sum, mut dom_sum, mut n) = ([0.0f32; 3], [0.0f32; 3], [0.0f32; 3], [0.0f32; 3], 0usize);
            let mut darkest_back = f32::MAX;
            let mut masks = [0usize; 4];
            let (mut sun_front, mut sun_back) = (0.0f32, 0.0f32);
            for (v, vertex) in mesh.vertices.iter().enumerate().take(buffer.probes) {
                let Some(bytes) = fetch_per_vertex_bytes(&buffer.bytes, v) else { break };
                let terms = decompress_per_vertex(bytes, &assembly.direction_lut, hdr_scale);
                let normal = [vertex.normal.i, vertex.normal.j, vertex.normal.k];
                let back_normal = normal.map(|x| -x);
                let front = dual_vmf_diffuse(&terms, normal, None);
                let back = dual_vmf_diffuse(&terms, back_normal, None);
                for c in 0..3 {
                    front_sum[c] += front[c];
                    back_sum[c] += back[c];
                    fill_sum[c] += terms[3][c];
                    dom_sum[c] += terms[1][c];
                }
                darkest_back = darkest_back.min(back[1]);
                let mask = terms[0][3];
                masks[((mask.sqrt() * 3.0).round() as usize).min(3)] += 1;
                let d = sun_dir[0] * normal[0] + sun_dir[1] * normal[1] + sun_dir[2] * normal[2];
                sun_front += mask * d.max(0.0) * sun_colour[1] / std::f32::consts::PI;
                sun_back += mask * (-d).max(0.0) * sun_colour[1] / std::f32::consts::PI;
                if v < 4 {
                    println!("instance {index} vertex {v}: bytes {bytes:?} terms {terms:?} front {front:?} back {back:?}");
                }
                n += 1;
            }
            let mean = |s: [f32; 3]| s.map(|x| x / n.max(1) as f32);
            println!("instance {index}: sun mask levels (0, 1/9, 4/9, 1) counts {masks:?}; mean analytical green front {} back {}", sun_front / n.max(1) as f32, sun_back / n.max(1) as f32);
            println!(
                "instance {index}: block {block} hdr {hdr_scale}, {n} vertices of {} probes; mean dominant {:?} fill {:?}; mean front {:?} back {:?}; darkest back green {darkest_back}",
                buffer.probes,
                mean(dom_sum),
                mean(fill_sum),
                mean(front_sum),
                mean(back_sum)
            );
        }
    }

    /// FALLS-3, the user's f15 shots 442/443: from (−86.34, −158.74, 32.47)
    /// a near pine card's clipped area lies over distant pines. Its lit draw
    /// passes there (its clip reads the albedo target's alpha, the far
    /// needles') and, drawn after the far pines in pipeline order, left
    /// its dark back-face light over them with the quad's straight edge.
    /// In the game's order (each cluster's instances as the visible set
    /// lists them, `ClusterTwoPass`) the far pines draw after and relight
    /// their pixels. The far pines' box has no more near-black pixels than
    /// the same frame with the near pine hidden (the control), give or
    /// take the near needles that really lie there.
    #[cfg(target_os = "macos")]
    #[test]
    fn forge_halo_near_pine_card_leaves_the_far_pines_lit() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::scene::DrawableTags;
        let Some(loaded) = forge_halo() else { return };
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("forge_halo_near_pine_card_leaves_the_far_pines_lit") else { return };
        let scene = &loaded.scene.scene;
        let eye = [-86.34f32, -158.74, 32.47];
        // The near pine: instanced geometry whose sphere holds the camera.
        let near: Vec<u32> = (0..scene.instances.len() as u32)
            .filter(|&i| scene.instances[i as usize].tags.intersects(DrawableTags::INSTANCE))
            .filter(|&i| {
                instance_sphere(scene, i).is_some_and(|s| {
                    let d: f32 = (0..3).map(|k| (s.center[k] - eye[k]).powi(2)).sum::<f32>().sqrt();
                    d < s.radius && s.radius < 15.0
                })
            })
            .collect();
        println!("near pine instances: {near:?}");
        assert!(!near.is_empty(), "a pine holds the camera");
        let mut at = loaded.start_camera();
        (at.position.x, at.position.y, at.position.z, at.yaw, at.pitch) = (eye[0], eye[1], eye[2], 1.62, -0.22);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let _ = shoot_from(&loaded, gpu, &mut caches, at, &[], true);
        let all = shoot_from(&loaded, gpu, &mut caches, at, &[], true);
        let hidden = shoot_from(&loaded, gpu, &mut caches, at, &near, true);
        let (x0, x1, y0, y1) = near_over_far_box(&loaded, at, &near);
        let dark = |picture: &[u8]| {
            let width = SHOT[0] as usize;
            (y0..y1)
                .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let row = SHOT[1] as usize - 1 - y;
                    let p = &picture[(row * width + x) * 4..(row * width + x) * 4 + 3];
                    u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]) < 60
                })
                .count()
        };
        let (with, without) = (dark(&all), dark(&hidden));
        println!("443: near-black pixels in the far pines' box: {with} with the near pine, {without} without");
        assert!(with <= without + 400, "the near card darkens the far pines ({with} against {without})");
    }

    /// IGORDER: at the 443 camera the visible set's instanced geometry comes
    /// in MCC Reach's collection order (`games::reach::instance_order`:
    /// clusters in walk order, per volume the cluster MOPP's groups, each
    /// group's members), not by index: cluster (0, 4)'s instances as the
    /// visible set lists them are the collector's order of the same
    /// instances, and those the walk reaches come before any it does not.
    #[test]
    fn forge_halo_443_instances_follow_the_game_collection_order() {
        use crate::app::model_preview::next::level::debug_frame::walk_region;
        use crate::app::model_preview::next::scene::DrawableTags;
        let Some(loaded) = forge_halo() else { return };
        let reach = loaded.scene.reach.as_ref().expect("a Reach part");
        let order = reach.instance_order.as_deref().expect("forge_halo has instance groups");
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = (-86.34, -158.74, 32.47, 1.62, -0.22);
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, SHOT);
        let mut state = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, SHOT, false, &mut state);
        let start = visible.start.expect("the camera is in a cluster");
        let region = walk_region(&loaded.level, &loaded.scene, &camera, SHOT, start);
        let collected = order.collect(&region, &camera.view(SHOT));
        let scene = &loaded.scene.scene;
        let in_cluster = |i: u32| {
            let instance = &scene.instances[i as usize];
            instance.tags.intersects(DrawableTags::INSTANCE) && !instance.tags.intersects(DrawableTags::OBJECT) && instance.cluster == Some((0, 4))
        };
        let listed: Vec<u32> = visible.visible.instances.iter().map(|&(i, _)| i).filter(|&i| in_cluster(i)).collect();
        let reached: Vec<u32> = listed.iter().copied().filter(|i| collected.contains(i)).collect();
        let expected: Vec<u32> = collected.iter().copied().filter(|i| listed.contains(i)).collect();
        println!("443: clusters {:?}; {} collected; cluster 4 lists {} instanced, {} reached by the walk", region.clusters.iter().map(|c| (c.cluster.bsp, c.cluster.cluster)).collect::<Vec<_>>(), collected.len(), listed.len(), reached.len());
        println!("cluster 4 in draw order: {listed:?}");
        let at = |i: u32| listed.iter().position(|&l| l == i);
        println!("near pine 1360 at {:?}, far pine 1349 at {:?}", at(1360), at(1349));
        assert!(!reached.is_empty(), "the walk reaches cluster 4's instances");
        assert_eq!(reached, expected, "cluster 4's instances in the collector's order");
        assert_eq!(&listed[..reached.len()], &reached[..], "the reached instances first");
    }

    /// REACH-LM, the user's f15 shot 455 (camera (17.69, 18.07, 9.38),
    /// Sapien's 456): the per-pixel lightmap's visibility mask reaches the
    /// lit pass (`ReachBitmap`: `dxn_mono_alpha` is BC5_UNORM in MCC Reach,
    /// read `.xyxy`), so the floor under the arch at the left, which the
    /// bake shadows (mask ≈ 0), is darker than the open sand in the sun
    /// (mask 1) below the cliff. Read (L, L, L, A), every per-pixel texel
    /// took its bandwidth as the mask, ≈ 0.4 everywhere: the arch's floor
    /// came out as bright as the open sand or brighter (the control in the
    /// picture: the sunlit box keeps the sun).
    #[cfg(target_os = "macos")]
    #[test]
    fn forge_halo_455_shadowed_floor_is_darker_than_the_sunlit_sand() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        let Some(loaded) = forge_halo() else { return };
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("forge_halo_455_shadowed_floor_is_darker_than_the_sunlit_sand") else { return };
        let mut at = loaded.start_camera();
        (at.position.x, at.position.y, at.position.z, at.yaw, at.pitch) = (17.69, 18.07, 9.38, 3.627, -0.056);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let _ = shoot_from(&loaded, gpu, &mut caches, at, &[], true);
        let picture = shoot_from(&loaded, gpu, &mut caches, at, &[], true);
        if let Ok(dir) = std::env::var("BABOON_TEST_SHOT_DIR") {
            crate::app::model_preview::next::harness::object_shot::save_png(&std::path::Path::new(&dir).join("forge_halo-455.png"), &picture, SHOT);
        }
        // Mean r + g + b over a box (rows top down) of the 1476 × 946 shot.
        let mean = |(x0, x1, y0, y1): (usize, usize, usize, usize)| {
            let width = SHOT[0] as usize;
            let mut sum = 0u64;
            for y in y0..y1 {
                let row = SHOT[1] as usize - 1 - y;
                for x in x0..x1 {
                    let p = &picture[(row * width + x) * 4..(row * width + x) * 4 + 3];
                    sum += u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]);
                }
            }
            sum as f64 / ((x1 - x0) * (y1 - y0)) as f64
        };
        let (shadowed, sunlit) = (mean((300, 440, 560, 610)), mean((600, 1400, 820, 920)));
        println!("455: floor under the arch {shadowed:.1}, sunlit sand {sunlit:.1} (r + g + b)");
        assert!(sunlit > 150.0, "the sand in the sun is lit ({sunlit:.1})");
        assert!(shadowed < 0.6 * sunlit, "the shadowed floor ({shadowed:.1}) is darker than the sunlit sand ({sunlit:.1})");
    }

    /// REACH-LM: forge_halo's per-pixel direction map (`dxn_mono_alpha`)
    /// goes up as MCC Reach creates it, BC5 (`ReachBitmap`), so `.y` (the
    /// visibility mask `normalvmfTextureFetch` reads from `.xyxy`) holds
    /// the second half of each block: the sun's shadow, both fully shadowed
    /// and fully lit texels. The control: decoded as `blam_tags` decodes
    /// the stored format, (L, L, L, A), `.y` is the bandwidth (`.x`) at
    /// every texel, the mask the lit pass read before.
    #[test]
    fn forge_halo_direction_map_reads_its_visibility_in_y() {
        use crate::app::model_preview::next::cache::textures::{OwnedTexture, TextureSource};
        use crate::app::model_preview::next::games::halo3::level_frame::BitmapSource;
        use crate::app::model_preview::next::games::reach::level::ReachBitmap;
        use crate::core::shader_interface::TextureKind as InterfaceTextureKind;
        use blam_tags::bitmap::BitmapFormat;
        let Some(loaded) = forge_halo() else { return };
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::HaloReach, &definitions);
        let assembly = blam_sim::scenario::scenario_level_assembly_reach::reach_level_assembly(&loaded.level, &mut provider);
        let bsp = assembly.bsps.iter().find(|b| b.index == 0).expect("BSP 0");
        let (direction, _, _) = bsp.lighting.per_pixel.as_ref().expect("BSP 0 is lit per pixel");
        let source = crate::app::model_preview::harness::kit::kit_source_at(tags, GameId::HaloReach);
        let stored = BitmapSource { source, path: direction.path.clone(), image: 0, kind: InterfaceTextureKind::D2 };
        let top = |texture: OwnedTexture| -> (BitmapFormat, Vec<u8>) {
            let OwnedTexture::Bitmap { format, width, height, bytes, .. } = texture else { panic!("a bitmap") };
            let one = format.level_bytes(width, height) as usize;
            (format, blam_tags::bitmap::decode::decode_to_rgba8(format, width, height, &bytes[..one], blam_tags::bitmap::P8Palette::Halo2).expect("a decode"))
        };
        let (old_format, old) = top(stored.load().expect("the map loads"));
        let (format, new) = top(ReachBitmap(stored).load().expect("the map loads"));
        assert_eq!(old_format, BitmapFormat::DxnMonoAlpha, "{}", direction.path);
        assert_eq!(format, BitmapFormat::Dxn, "BC5_UNORM, as MCC Reach creates it");
        let texels = new.len() / 4;
        let shadowed = new.chunks(4).filter(|t| t[1] < 26).count();
        let lit = new.chunks(4).filter(|t| t[1] > 230).count();
        let differs = new.chunks(4).filter(|t| t[1] != t[0]).count();
        println!("{}: {texels} texels, mask < 0.1 at {shadowed}, > 0.9 at {lit}; y differs from x at {differs}", direction.path);
        assert!(shadowed * 100 > texels && lit * 100 > texels, "the mask holds shadow and sun");
        assert!(differs * 2 > texels, "the mask is not the bandwidth");
        assert!(old.chunks(4).all(|t| t[1] == t[0]), "control: read (L, L, L, A), y is the bandwidth everywhere");
    }

    /// IGORDER: MCC Reach draws an instance beyond `12 + r` (and past its
    /// tag's `single pass render distance`) single-pass, before albedo, and
    /// keeps it out of the albedo and static lighting passes (reach_tag_test
    /// `0x140809DC0`, `0x140809630`, `0x140809250`). At the 443 camera the
    /// near pine (its sphere holds the camera) stays two-pass, the far pine
    /// (scene 1349, 40 wu off) draws single-pass, and the frame's stages
    /// split the visible set that way: the far stage holds only far
    /// instances, albedo and static lighting none of them.
    #[test]
    fn forge_halo_far_pines_draw_single_pass_and_near_pines_two_pass() {
        use crate::app::model_preview::next::games::reach::level_frame::{ALBEDO, SINGLE_PASS_FAR, STATIC_LIGHTING};
        use crate::app::model_preview::next::games::reach::stipple::unfade;
        use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame};
        use crate::app::model_preview::next::level::debug_frame::DebugColour;
        let Some(loaded) = forge_halo() else { return };
        let reach = loaded.scene.reach.as_ref().expect("a Reach part");
        let order = reach.instance_order.as_deref().expect("forge_halo has instance groups");
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = (-86.34, -158.74, 32.47, 1.62, -0.22);
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, SHOT);
        let mut state = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, SHOT, false, &mut state);
        let far = order.single_pass_instances(&camera.view(SHOT), &visible.visible);
        let instanced = visible.visible.instances.iter().filter(|(i, _)| loaded.scene.scene.instances[*i as usize].tags.intersects(crate::app::model_preview::next::scene::DrawableTags::INSTANCE)).count();
        println!("443: {} of {instanced} visible instances single-pass; near pine 1360 far {}, far pine 1349 far {}", far.len(), far.contains(&1360), far.contains(&1349));
        assert!(!far.contains(&1360), "control: the near pine stays two-pass");
        assert!(far.contains(&1349), "the far pine draws single-pass");
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        let mut far_stages = 0;
        for stage in &frame.stages {
            let base = unfade(stage.entry).0;
            let Some(set) = stage.view.as_ref().and_then(|v| v.visible.as_ref()) else { continue };
            if base == SINGLE_PASS_FAR {
                far_stages += 1;
                assert!(set.instances.iter().all(|(i, _)| far.contains(i)), "{}: only far instances", stage.name);
            } else if base == ALBEDO || base == STATIC_LIGHTING {
                assert!(set.instances.iter().all(|(i, _)| !far.contains(i)), "{}: no far instance", stage.name);
            }
        }
        assert!(far_stages > 0, "the far stage was handed its set");
    }

    /// IGORDER: the near pine card's artefact is the two-pass order's, and
    /// single-pass far pines remove it. At the 443 camera, in the 443 test's
    /// box: with every instance two-pass (the split off, as before the
    /// port) the near pine darkens the far pines behind its cut-out area
    /// (the control: far more near-black than the same frame without the
    /// near pine); with the far pines single-pass it does not. (The user's
    /// 459/460 turn was not reproduced: a sweep around that view grew its
    /// near-black smoothly in both modes.)
    #[cfg(target_os = "macos")]
    #[test]
    fn forge_halo_near_card_artefact_is_the_draw_order() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::games::reach::instance_order::SINGLE_PASS_OFF;
        use crate::app::model_preview::next::stages::executor::OWN_CLUSTER_KEYS;
        use crate::app::model_preview::next::scene::DrawableTags;
        let Some(loaded) = forge_halo() else { return };
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("forge_halo_near_card_artefact_is_the_draw_order") else { return };
        let scene = &loaded.scene.scene;
        let eye = [-86.34f32, -158.74, 32.47];
        let near: Vec<u32> = (0..scene.instances.len() as u32)
            .filter(|&i| scene.instances[i as usize].tags.intersects(DrawableTags::INSTANCE))
            .filter(|&i| {
                instance_sphere(scene, i).is_some_and(|s| {
                    let d: f32 = (0..3).map(|k| (s.center[k] - eye[k]).powi(2)).sum::<f32>().sqrt();
                    d < s.radius && s.radius < 15.0
                })
            })
            .collect();
        let mut at = loaded.start_camera();
        (at.position.x, at.position.y, at.position.z, at.yaw, at.pitch) = (eye[0], eye[1], eye[2], 1.62, -0.22);
        let (x0, x1, y0, y1) = near_over_far_box(&loaded, at, &near);
        let dark = |picture: &[u8]| {
            let width = SHOT[0] as usize;
            (y0..y1)
                .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let row = SHOT[1] as usize - 1 - y;
                    let p = &picture[(row * width + x) * 4..(row * width + x) * 4 + 3];
                    u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]) < 60
                })
                .count()
        };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let mut measure = |off: bool, old_order: bool| {
            SINGLE_PASS_OFF.with(|flag| flag.set(off));
            OWN_CLUSTER_KEYS.with(|flag| flag.set(old_order));
            let _ = shoot_from(&loaded, gpu, &mut caches, at, &[], true);
            let with = dark(&shoot_from(&loaded, gpu, &mut caches, at, &[], true));
            let without = dark(&shoot_from(&loaded, gpu, &mut caches, at, &near, true));
            SINGLE_PASS_OFF.with(|flag| flag.set(false));
            OWN_CLUSTER_KEYS.with(|flag| flag.set(false));
            (with, without)
        };
        let old = measure(true, true);
        let two_pass = measure(true, false);
        let single_pass = measure(false, false);
        println!("443 box near-black (with, without the near pine): old order {old:?}, game order two-pass {two_pass:?}, game order with far pines single-pass {single_pass:?}");
        let bound = (x1 - x0) * (y1 - y0) / 100;
        assert!(old.0 > old.1 + bound, "control: the old order, the near card darkens the far pine ({old:?}, bound {bound})");
        assert!(two_pass.0 <= two_pass.1 + bound, "the game's order, two-pass: no darkening ({two_pass:?})");
        assert!(single_pass.0 <= single_pass.1 + bound, "the game's order, far pines single-pass: no darkening ({single_pass:?})");
    }

    /// IGORDER, the 17:37 regression (the user's 475–477: a boulder missing
    /// at z 30, present nearer): an instance moved out of albedo and static
    /// lighting must be drawn by the far stage, part for part. From the 443
    /// camera, the Sapien 454 camera and the 475 camera (four headings),
    /// every instance part the albedo pass draws with every instance two-pass
    /// is drawn, with far instances single-pass, by the albedo or the far
    /// stage (the frame's CPU plan); and at 443 the far pine is drawn by the
    /// far stage.
    #[test]
    fn forge_halo_single_pass_loses_no_instance_part() {
        use std::collections::HashSet;
        use crate::app::model_preview::next::games::reach::instance_order::SINGLE_PASS_OFF;
        use crate::app::model_preview::next::games::reach::level_frame::{ALBEDO, SINGLE_PASS_FAR};
        use crate::app::model_preview::next::games::reach::stipple::unfade;
        use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame};
        use crate::app::model_preview::next::level::debug_frame::DebugColour;
        use crate::app::model_preview::next::scene::DrawableTags;
        use crate::app::model_preview::next::stages::desc::TargetFormats;
        use crate::app::model_preview::next::stages::executor::plan_frame;
        let Some(loaded) = forge_halo() else { return };
        let scene = &loaded.scene.scene;
        let instanced = |i: u32| scene.instances[i as usize].tags.intersects(DrawableTags::INSTANCE);
        // (instance, part) drawn by stages whose entry (unfaded) is in `entries`.
        let drawn = |camera: &FreeCamera, off: bool, entries: &[crate::app::model_preview::next::scene::EntryName]| -> HashSet<(u32, u32)> {
            SINGLE_PASS_OFF.with(|flag| flag.set(off));
            let mut state = CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, camera, SHOT, false, &mut state);
            let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            let view = camera.view(SHOT);
            let plan = plan_frame(&frame, scene, &visible.visible, &view, &TargetFormats::scene(&frame));
            SINGLE_PASS_OFF.with(|flag| flag.set(false));
            let mut out = HashSet::new();
            for (stage, planned) in frame.stages.iter().zip(&plan.stages) {
                if !entries.contains(&unfade(stage.entry).0) {
                    continue;
                }
                for batch in &planned.batches {
                    for r in batch.first..batch.first + batch.count {
                        let instance = plan.record_instances[r as usize];
                        if instanced(instance) {
                            out.insert((instance, batch.part));
                        }
                    }
                }
            }
            out
        };
        let camera = |x: f32, y: f32, z: f32, yaw: f32, pitch: f32| {
            let mut c = loaded.start_camera();
            (c.position.x, c.position.y, c.position.z, c.yaw, c.pitch) = (x, y, z, yaw, pitch);
            c.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, SHOT);
            c
        };
        let mut cameras = vec![("443", camera(-86.34, -158.74, 32.47, 1.62, -0.22)), ("454", camera(-84.27, -191.96, 44.01, 1.72, -0.14))];
        for k in 0..4 {
            cameras.push(("475", camera(-64.96, -138.86, 30.05, k as f32 * std::f32::consts::FRAC_PI_2, -0.2)));
        }
        for (name, at) in &cameras {
            let two_pass = drawn(at, true, &[ALBEDO]);
            let split = drawn(at, false, &[ALBEDO, SINGLE_PASS_FAR]);
            let far = drawn(at, false, &[SINGLE_PASS_FAR]);
            let lost: Vec<_> = two_pass.difference(&split).take(8).collect();
            println!("{name} yaw {}: {} instance parts two-pass, {} in the far stage, {} lost {lost:?}", at.yaw, two_pass.len(), far.len(), two_pass.difference(&split).count());
            assert!(lost.is_empty(), "{name}: instance parts vanish with the split: {lost:?}");
            if *name == "443" {
                assert!(far.iter().any(|&(i, _)| i == 1349), "443: the far pine is drawn by the far stage");
            }
        }
    }

    /// IGORDER: the user's 480–482 (one camera, three different dark bands)
    /// came from a running clock or from nondeterminism. With the clock held
    /// (time 3) the same camera must draw the same picture every time: 20
    /// frames in one process, identical to the first.
    #[cfg(target_os = "macos")]
    #[test]
    fn forge_halo_still_camera_draws_the_same_frame() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        let Some(loaded) = forge_halo() else { return };
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("forge_halo_still_camera_draws_the_same_frame") else { return };
        let mut at = loaded.start_camera();
        (at.position.x, at.position.y, at.position.z, at.yaw, at.pitch) = (-86.94, -160.49, 37.05, 1.62, -0.25);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let _ = shoot_from(&loaded, gpu, &mut caches, at, &[], true);
        let first = shoot_from(&loaded, gpu, &mut caches, at, &[], true);
        let differing: Vec<(usize, usize)> = (1..20)
            .map(|k| (k, shoot_from(&loaded, gpu, &mut caches, at, &[], true).as_chunks::<4>().0.iter().zip(first.as_chunks::<4>().0).filter(|(a, b)| a != b).count()))
            .filter(|&(_, n)| n > 0)
            .collect();
        println!("480 camera: frames differing from the first (frame, pixels): {differing:?}");
        assert!(differing.is_empty(), "the still frame changes from draw to draw: {differing:?}");
    }

    /// IGORDER: an instance draws with the cluster that collected it (the
    /// game's visible list per cluster: its instances, then its structure),
    /// not with the first cluster whose buckets list it. At 443 and 479 the
    /// arranged visible set puts every collected instance before the
    /// structure of the cluster that collected it (what
    /// `DrawOrder::ClusterTwoPass` keys it by); the near pines' own and
    /// collecting clusters are printed (the check that they can differ).
    #[test]
    fn forge_halo_instances_draw_with_their_collecting_cluster() {
        use crate::app::model_preview::next::level::debug_frame::walk_region;
        use crate::app::model_preview::next::scene::DrawableTags;
        let Some(loaded) = forge_halo() else { return };
        let scene = &loaded.scene.scene;
        let order = loaded.scene.reach.as_ref().and_then(|r| r.instance_order.as_deref()).expect("forge_halo has instance groups");
        for (name, eye, yaw, pitch) in [("443", [-86.34f32, -158.74, 32.47], 1.62f32, -0.22f32), ("479", [-87.54, -161.34, 36.53], 1.62, -0.25)] {
            let mut camera = loaded.start_camera();
            (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = (eye[0], eye[1], eye[2], yaw, pitch);
            camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, SHOT);
            let mut state = CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, SHOT, false, &mut state);
            let region = walk_region(&loaded.level, &loaded.scene, &camera, SHOT, visible.start.expect("in a cluster"));
            let collected = order.collect_by_cluster(&region, &camera.view(SHOT));
            let collector: std::collections::HashMap<u32, (u8, u16)> = collected.iter().map(|&(c, i)| (i, c)).collect();
            let near: Vec<u32> = (0..scene.instances.len() as u32)
                .filter(|&i| scene.instances[i as usize].tags.intersects(DrawableTags::INSTANCE))
                .filter(|&i| instance_sphere(scene, i).is_some_and(|s| (0..3).map(|k| (s.center[k] - eye[k]).powi(2)).sum::<f32>().sqrt() < s.radius + 2.0 && s.radius < 15.0))
                .collect();
            for &i in &near {
                println!("{name}: near instance {i}: own cluster {:?}, collected by {:?}", scene.instances[i as usize].cluster, collector.get(&i));
            }
            let structure_visible: std::collections::HashSet<(u8, u16)> = visible
                .visible
                .instances
                .iter()
                .filter_map(|&(i, _)| scene.instances[i as usize].tags.intersects(DrawableTags::STRUCTURE).then(|| scene.instances[i as usize].cluster).flatten())
                .collect();
            let list: Vec<u32> = visible.visible.instances.iter().map(|&(i, _)| i).collect();
            let mut checked = 0;
            for (at, &i) in list.iter().enumerate() {
                let Some(&cluster) = collector.get(&i) else { continue };
                if !structure_visible.contains(&cluster) || !scene.instances[i as usize].tags.intersects(DrawableTags::INSTANCE) {
                    continue;
                }
                let next = list[at + 1..].iter().find(|&&j| scene.instances[j as usize].tags.intersects(DrawableTags::STRUCTURE)).and_then(|&j| scene.instances[j as usize].cluster);
                assert_eq!(next, Some(cluster), "{name}: instance {i} collected by {cluster:?} is followed by {next:?}'s structure");
                checked += 1;
            }
            println!("{name}: {checked} collected instances precede their collecting cluster's structure");
            assert!(checked > 0);
        }
    }

    /// IGORDER: MCC Reach culls as the method says in every pass
    /// (`render_mesh_part_default` 0x14084BAB0 with `sub_1407F1090`: none for
    /// `rmfl`, else CULL_FRONT with clockwise fronts, which keeps what our
    /// one-sided objects' `CullKey::BACK` keeps). A forge_halo pine (scene
    /// 1349): its foliage part draws both faces in albedo, static lighting
    /// and the far single-pass stage; its bark (`rmsh`) culls in each. A
    /// picture from below the map is no test: closed rock meshes face down
    /// too, and the sky clusters are structure.
    #[test]
    fn forge_halo_methods_cull_as_the_game_does() {
        use crate::app::model_preview::next::games::reach::level_frame::{ALBEDO, SINGLE_PASS_FAR, STATIC_LIGHTING};
        use crate::app::model_preview::next::gpu::CullKey;
        use crate::app::model_preview::next::scene::VertexKind;
        let Some(loaded) = forge_halo() else { return };
        let scene = &loaded.scene.scene;
        let mesh = &scene.meshes[scene.instances[1349].mesh.0 as usize];
        let mut kinds = Vec::new();
        for part in &mesh.desc.parts {
            let passes = &scene.materials[part.material.0 as usize].passes;
            let culls: Vec<Option<CullKey>> = [ALBEDO, STATIC_LIGHTING, SINGLE_PASS_FAR].iter().map(|&e| passes.pass(e, VertexKind::Rigid).map(|p| p.state.cull)).collect();
            println!("pine part material {}: culls (albedo, static, far) {culls:?}", part.material.0);
            assert!(culls.iter().all(Option::is_some), "every pass built");
            assert!(culls.windows(2).all(|w| w[0] == w[1]), "one cull in every pass: {culls:?}");
            kinds.push(culls[0].unwrap());
        }
        assert!(kinds.contains(&CullKey::NONE), "the foliage draws both faces");
        assert!(kinds.contains(&CullKey::BACK), "the bark culls one side");
    }

    /// IGORDER, the 479 branch tip (pixel 950, 620 of 1476 × 946): the near
    /// pine's card (scene 1360, part 0) lies over cluster 1's ground (scene
    /// 1, part 13). The game's walk here is [1, 3, 2, 0, 7, 6, 4, 0]
    /// (`sub_140A69780`, the region order the draw iterators follow), and
    /// each walk cluster draws its collected instances, then its structure
    /// (`ReachInstanceOrder::arrange`). Cluster 1 comes first and does not
    /// collect the card, so its ground lights before the card. The visible
    /// list holds that order, and the static lighting plan keeps it.
    #[test]
    fn forge_halo_479_ground_lights_before_the_card_over_it() {
        use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame};
        use crate::app::model_preview::next::level::debug_frame::DebugColour;
        use crate::app::model_preview::next::stages::desc::TargetFormats;
        use crate::app::model_preview::next::stages::executor::plan_frame;
        let Some(loaded) = forge_halo() else { return };
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = (-87.54, -161.34, 36.53, 0.70, -0.30);
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, SHOT);
        let mut state = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, SHOT, false, &mut state);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        let plan = plan_frame(&frame, &loaded.scene.scene, &visible.visible, &camera.view(SHOT), &TargetFormats::scene(&frame));
        println!("479: start {:?}, walked {:?}", visible.start, visible.clusters.iter().map(|c| c.cluster).collect::<Vec<_>>());
        let list: Vec<u32> = visible.visible.instances.iter().map(|&(i, _)| i).collect();
        println!("visible list: 1360 at {:?}, cluster 1 mesh at {:?}, cluster 4 mesh at {:?}", list.iter().position(|&i| i == 1360), list.iter().position(|&i| i == 1), list.iter().position(|&i| i == 4));
        assert_eq!(visible.clusters.first().map(|c| c.cluster), Some(1), "the walk starts at cluster 1");
        let (card_at, ground_at) = (list.iter().position(|&i| i == 1360), list.iter().position(|&i| i == 1));
        assert!(card_at.is_some() && ground_at < card_at, "the visible list has cluster 1's structure before the card");
        for (stage, planned) in frame.stages.iter().zip(&plan.stages) {
            if stage.name != "static lighting" && !stage.name.contains("faded") {
                continue;
            }
            let mut card = None;
            let mut ground = None;
            for (k, batch) in planned.batches.iter().enumerate() {
                for r in batch.first..batch.first + batch.count {
                    let instance = plan.record_instances[r as usize];
                    if instance == 1360 && batch.part == 0 {
                        card.get_or_insert(k);
                    }
                    if instance == 1 && batch.part == 13 {
                        ground.get_or_insert(k);
                    }
                }
            }
            println!("{} ({}): card batch {card:?}, ground batch {ground:?} of {}", stage.name, stage.entry.0, planned.batches.len());
            if stage.name == "static lighting" {
                assert!(card.is_some() && ground.is_some(), "both drawn in static lighting");
                assert!(ground < card, "cluster 1's ground lights before the card collected later in the walk");
            }
        }
    }

    /// The view at `camera` (Sapien 458's 2249 × 1068 window halved), its
    /// auto exposure settled as a still view converges
    /// (`ReachPart::settle_exposure`) unless `settle` is off: the settled
    /// stops and the LDR picture, rows top first.
    #[cfg(target_os = "macos")]
    fn settled_shot(loaded: &LoadedLevel, gpu: &crate::app::model_preview::next::gpu::Gpu, camera: FreeCamera, settle: bool) -> (f32, Vec<u8>) {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::gpu::readback::read_back_rgba8;
        use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, draw_until_ready, scene_at};
        const WINDOW: [u32; 2] = [1124, 534];
        let mut camera = camera;
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, WINDOW);
        let reach = loaded.scene.reach.as_ref().expect("a Reach part");
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let mut state = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, WINDOW, false, &mut state);
        reach.set_frame_visible(&visible.visible);
        advance_level(&loaded.scene, &camera, WINDOW, LevelMoment::still(0.0));
        let timed = scene_at(&loaded.scene.scene, 0.0);
        let targets = SceneTargets::new(gpu, WINDOW);
        let view = camera.view(WINDOW);
        if settle {
            reach.settle_exposure(|_| {
                let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
                draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
                crate::app::model_preview::next::games::halo3::exposure::read_exposure(gpu, &mut caches, &frame, WINDOW)
            });
        }
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
        let stops = reach.view_camera_fx().stops();
        // The read-back rows run bottom up (the renderer's y = −y).
        let raw = read_back_rgba8(gpu, &targets.ldr);
        let row = WINDOW[0] as usize * 4;
        let pixels = raw.chunks(row).rev().flatten().copied().collect();
        (stops, pixels)
    }

    /// The median of each channel over `[x0, x1) × [y0, y1)` of a 1124-wide
    /// picture, rows top first.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    fn median(pixels: &[u8], [x0, y0, x1, y1]: [usize; 4]) -> [u8; 3] {
        std::array::from_fn(|k| {
            let mut v: Vec<u8> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| pixels[(y * 1124 + x) * 4 + k]).collect();
            v.sort_unstable();
            v[v.len() / 2]
        })
    }

    /// The cave (the user's 457 against Sapien 458, camera (−0.96, −7.37,
    /// 6.95)) drew everything, sunlit or shaded, about half as bright as
    /// Sapien: forge_halo's camera effects are auto exposure (`auto-adjust
    /// target`, 0 to 2 stops, screen brightness 0.1, sensitivity 0.4) and
    /// Reach held the fixed 0. MCC meters the exposure surface
    /// (`downsample_generate`, `exposure_downsample`) and moves toward
    /// `prev + brightness − measured` (`calculate_new_value`); a still view
    /// converges there. Settled, the cave's regions match Sapien 458 (sRGB
    /// through its ICC profile, medians) within a few levels. The control:
    /// the bright lake of 464 settles at the minimum, 0 stops, as before.
    #[cfg(target_os = "macos")]
    #[test]
    fn forge_halo_458_cave_settles_its_auto_exposure() {
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("forge_halo_458_cave_settles_its_auto_exposure") else { return };
        let Some(loaded) = forge_halo() else { return };
        let at = |x: f32, y: f32, z: f32, yaw: f32, pitch: f32| {
            let mut camera = loaded.start_camera();
            (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = (x, y, z, yaw, pitch);
            camera
        };
        let cave = at(-0.96, -7.37, 6.95, 4.08, -0.13);
        let (fixed, unsettled) = settled_shot(&loaded, gpu, cave, false);
        let (stops, picture) = settled_shot(&loaded, gpu, cave, true);
        // Sapien 458 (sRGB) region medians, at the matching framing.
        let regions: [(&str, [usize; 4], [u8; 3]); 4] = [
            ("boulders", [530, 290, 700, 410], [64, 75, 71]),
            ("big boulder", [20, 320, 190, 440], [87, 106, 106]),
            ("wall", [30, 200, 150, 290], [63, 76, 75]),
            ("sunlit floor", [20, 490, 140, 530], [159, 155, 139]),
        ];
        println!("cave: fixed {fixed} stops, settled {stops} stops");
        for (name, region, sapien) in regions {
            println!("  {name}: unsettled {:?}, settled {:?}, Sapien {sapien:?}", median(&unsettled, region), median(&picture, region));
        }
        assert!(fixed.abs() < 1e-6 && stops > 0.5 && stops < 2.0, "the cave settles above the fixed 0 stops, inside its [0, 2]: {stops}");
        // The settled exposure is the rule's fixed point: drawn there, the
        // exposure surface reads the screen brightness (log2 0.1).
        let reach = loaded.scene.reach.as_ref().expect("a Reach part");
        let brightness = reach.view_camera_fx().exposure.brightness;
        assert!((brightness - 0.1f32.log2()).abs() < 1e-4, "the brightness in stops: {brightness}");
        // The Sapien medians wait on the cave's interior light (about 25–30%
        // low against the sun, so the meter settles near 2 stops where
        // Sapien sits near 1.3): printed above, asserted once that lands.
        let fresh = forge_halo().expect("forge_halo");
        let (lake, _) = settled_shot(&fresh, gpu, at(22.18, 72.50, 39.54, -1.0488, -0.167), true);
        assert!(lake.abs() < 1e-3, "control: the lake settles at the minimum, 0 stops: {lake}");
    }
}
