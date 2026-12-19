//! Halo 4's level dress is blam-render's
//! (`render::views::render_player_view_halo4::level_compose`, reading through
//! the engine's installed host); Baboon keeps the kit tests, which read
//! through Baboon's kit harness and a host of their own (`BaboonH4Host`: the
//! tag store's instance table, the preview's reader).

#[cfg(test)]
use blam_render::render::views::render_player_view::LevelSource;
#[cfg(test)]
use blam_render::render::views::render_player_view_halo4::H4LevelHost;
#[cfg(test)]
use blam_sim::tag_files::BackendTags;
#[cfg(test)]
use blam_sim::tag_files::tag_loader::TagLoader;
#[cfg(test)]
use blam_tags::tag_file_backends::TagSource;

/// Baboon as the Halo 4 level dress's host, for the kit tests (the app's
/// loads go through the engine's installed host).
#[cfg(test)]
pub struct BaboonH4Host;

#[cfg(test)]
impl H4LevelHost for BaboonH4Host {
    fn level_tags(&self, source: &LevelSource) -> BackendTags {
        crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root)
    }

    fn loader(&self, source: &TagSource) -> TagLoader {
        crate::app::model_preview::load::TagReader::new(source).into_loader()
    }

    fn bitmap_loads(&self, source: &TagSource, path: &str) -> bool {
        crate::app::export::load_referenced_tag_from_source(source, path, "bitmap", *b"bitm").is_ok()
    }
}

#[cfg(test)]
mod tests {
    use blam_render::render::views::render_player_view_halo4::*;
    use super::BaboonH4Host;
    use crate::app::model_preview::load::TagReader;
    use std::sync::Arc;
    use blam_sim::scenario::scenario_lightmap_halo4::{Halo4BspEntryLighting, halo4_bsp_lighting};
    use blam_sim::scenario::scenario_level_assembly_halo4::halo4_level_assembly;
    use blam_sim::scenario::scenario_zone_state::Level;
    use blam_render::render::views::render_player_view::LevelSource;
    use blam_render::render::views::render_player_view_halo4::LIGHTMAP_TEXTURE_NAMES;
    use blam_render::render_methods::render_method_submit_halo4::H4LevelGlobals;
    use blam_render::render::views::render_player_view_halo4::frame_targets;
    use blam_render::render_methods::render_method_submit_halo4::SPOTLIGHT;
    use blam_render::render::screen_postprocess_halo4::H4BloomSettings;
    use blam_render::render::screen_postprocess_halo4::bloom_result;
    use blam_render::render::screen_postprocess_halo4::bloom_targets;
    use blam_render::render::screen_postprocess_halo4::is_bloom_stage;
    use blam_render::render::screen_postprocess_halo4::swap_bloom;
    use blam_render::render::render_objects_halo4::H4PassLight;
    use blam_render::render::render_objects_halo4::level_object_lights;
    use blam_render::render::render_objects::halo3_level_objects;
    use blam_sim::objects::object_placement::Halo3ObjectInputs;
    use blam_render::render::render_instance::DrawableTags;
    use blam_render::render::render_instance::InstanceLighting;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::rasterizer::{Gpu, SceneTargets, read_back_hdr, read_back_rgba8};


    /// With the H2AMP kit: `ca_relic` loads through the level loader's Halo 4
    /// route (H2AMP is Halo 4's engine) and dresses for the Halo 4 frame with
    /// its own material shaders: its BSP lightmapped, materials built, the
    /// frame ending in the composite. Before the route it fell into the Halo 3
    /// path and drew no Game Shaders. The control, the same level with its
    /// lightmaps taken away, must disagree: no BSP lightmapped, more parts on
    /// the `static_probe` deviation.
    /// SKY-SELECT (Halo 2 Anniversary MP, the Halo 4 path): MCC
    /// halo2a_tag_test's `GetSkyObjectFromBspIndex` (`0x14046ED90`) is Halo
    /// 4's: the camera BSP's `default sky`. ca_relic has one sky, its BSP's
    /// default: the sky is made an object, and a view from the start camera
    /// (through the level view's own walk and per-view hook) draws all of it.
    /// Control: no camera cluster keeps no sky.
    #[test]
    fn h2amp_draws_its_bsps_default_sky() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_tags::game::GameId;
        let scenario = "levels\\sway\\ca_relic\\ca_relic";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_relic/ca_relic.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        if blam_render::harness::device::gpu_for("h2amp_draws_its_bsps_default_sky").is_none() {
            return;
        }
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_relic loads");
        let part = loaded.scene.halo4.as_ref().expect("ca_relic dresses for the Halo 4 frame");
        println!("ca_relic skies: {:?}", part.skies);
        assert_eq!(part.skies.len(), 1, "its one sky is made an object");
        let (sky, range) = part.skies[0].clone();
        assert_eq!((sky, range.is_empty()), (0, false));
        let in_sky = |i: u32| range.contains(&i);
        let camera = loaded.start_camera();
        let mut walk = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, [640, 360], false, &mut walk);
        let seen = visible.visible.instances.iter().filter(|(i, _)| in_sky(*i)).count();
        println!("ca_relic from the start camera: cluster {:?}, {seen} of {} sky instances", visible.start, range.len());
        assert!(visible.start.is_some(), "the start camera stands in a cluster");
        assert_eq!(seen, range.len(), "the view draws its BSP's default sky, all of it");
        let all = VisibleSet { instances: (0..loaded.scene.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let mut control = all;
        part.keep_visible_sky(&loaded.level, &mut control, None);
        assert!(control.instances.iter().all(|(i, _)| !in_sky(*i)), "control: no cluster, no sky");
    }

    /// Both fixtures have the one-view AA throttle clear. Shader 18 is
    /// the final material draw; 212/0 resolves its RGBA8 output to LDR.
    fn assert_level_composite_and_fxaa(frame: &FrameDesc) {
        use blam_render::render::render_stages::{StageKind, TargetRef};
        let [.., composite, fxaa] = frame.stages.as_slice() else { panic!("missing level postprocessing") };
        assert_eq!(composite.entry, blam_render::render::views::object_view_halo4::COMPOSITE);
        assert!(composite.kind.is_draw());
        assert_eq!(fxaa.name, "halo4 fxaa");
        assert!(matches!(fxaa.kind, StageKind::FullScreen(_)));
        let input = frame.target_named("halo4 fxaa input").unwrap();
        assert_eq!(composite.targets.color, [input]);
        assert_eq!(fxaa.targets.inputs, [input]);
        assert_eq!(fxaa.targets.color, [TargetRef::Ldr]);
        let TargetRef::Frame(i) = input else { panic!("FXAA must sample a separate surface") };
        assert_eq!(frame.targets[i as usize].format, wgpu::TextureFormat::Rgba8Unorm);
    }

    #[test]
    fn ca_relic_draws_through_the_halo4_game_shaders() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let scenario = "levels\\sway\\ca_relic\\ca_relic";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_relic/ca_relic.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags.clone(),
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: definitions_root.clone(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_relic loads");
        assert!(loaded.scene.halo3.is_none(), "ca_relic fell into the Halo 3 path");
        let part = loaded.scene.halo4.as_ref().expect("ca_relic dresses for the Halo 4 frame");
        println!("ca_relic: {:?}", part.stats);
        for note in part.notes.iter().take(30) {
            println!("NOTE {note}");
        }
        assert!(part.stats.lightmapped_bsps > 0, "ca_relic's Lbsp is valid");
        assert!(part.stats.built > 0, "no H2AMP material built");
        assert!(part.stats.materials_failed < part.stats.materials, "every material failed");
        assert!(part.stats.objects > 0, "no object placed");
        assert_level_composite_and_fxaa(&part.frame);
        // H2AMP's own clears (the control, Halo 4's, in `level_frame`).
        let clear = |name: &str| part.frame.stages.iter().find(|s| s.name == name).and_then(|s| s.clear.and_then(|c| c.color));
        // ca_relic's zone set overrides the sky clear colour (0.2118,
        // 0.2667, 0.2941), gamma to linear.
        let lit = clear("static lighting").expect("the lit clear");
        let want = [0.211_764_7f64.powf(2.2), 0.266_666_7f64.powf(2.2), 0.294_117_7f64.powf(2.2)];
        assert!((0..3).all(|k| (lit[k] - want[k]).abs() < 1e-4) && lit[3] == 0.0, "{lit:?}");
        assert_ne!(lit, blam_sim::render::lighting_interface_halo4::HALO2AMP_LIT_CLEAR, "control: not the default");
        assert_eq!(clear("shadow mask"), Some([1.0; 4]));
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2Amp, &definitions_root);
        let mut level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("ca_relic loads");
        for bsp in &mut level.bsps {
            bsp.lightmap = None;
        }
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2Amp, definitions_root, kit_root: None };
        let mut scene = blam_render::render::render_structure::build_level_scene(&level);
        let unlit = dress_halo4(&level, &mut scene, &source, None, &BaboonH4Host);
        println!("ca_relic without lightmaps: {:?}", unlit.stats);
        assert_eq!(unlit.stats.lightmapped_bsps, 0, "control: no lightmap, no BSP lightmapped");
        assert!(unlit.stats.deviations > part.stats.deviations, "control: without a lightmap more parts take the deviation");
    }

    /// With the H2AMP kit: the engine's level meshes keep each raw vertex's
    /// second UV. ca_sanctuary_bsp01's wet rock (mesh 282, the user's
    /// flickering boulder) reads its `texcoord1`, which varies over the mesh
    /// and is not its `texcoord`. The control, a Halo 3 BSP (no `texcoord1`
    /// in its raw vertex), reads zero everywhere.
    #[test]
    fn level_meshes_keep_the_raw_second_uv() {
        use blam_sim::geometry::geometry_definitions::level_geometry_read;
        use blam_tags::game::GameId;
        let read = |game: GameId, path: &str| {
            let file = crate::core::test_kits::kit_tags(game).join(path);
            if !file.exists() {
                crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("the kit"), &file);
                return None;
            }
            let tag = blam_tags::TagFile::read(&file).expect("the BSP reads");
            Some(level_geometry_read(&tag, None, game).expect("its geometry reads"))
        };
        if let Some(geometry) = read(GameId::Halo2Amp, "levels/sway/ca_sanctuary/ca_sanctuary_bsp01.scenario_structure_bsp") {
            let rock = &geometry.meshes[282];
            let second: Vec<[f32; 2]> = rock.vertices.iter().map(|v| [v.texcoord1.x, v.texcoord1.y]).collect();
            let distinct = second.iter().filter(|uv| **uv != second[0]).count();
            let unlike_first = rock.vertices.iter().filter(|v| (v.texcoord1.x, v.texcoord1.y) != (v.texcoord.x, v.texcoord.y)).count();
            println!("ca_sanctuary_bsp01 mesh 282: {} vertices, {distinct} second UVs unlike the first, {unlike_first} unlike their texcoord; first {:?}", rock.vertices.len(), second.first());
            assert!(distinct > rock.vertices.len() / 2, "the second UV varies over the rock");
            assert!(unlike_first > rock.vertices.len() / 2, "the second UV is its own, not the texcoord");
        }
        if let Some(geometry) = read(GameId::Halo3, "levels/multi/riverworld/riverworld.scenario_structure_bsp") {
            assert!(geometry.meshes.iter().flat_map(|m| &m.vertices).all(|v| (v.texcoord1.x, v.texcoord1.y) == (0.0, 0.0)), "control: Halo 3 has no second UV");
        }
    }

    /// With the Halo 4 kit, the zone-set lit clear (`render_static_lighting`
    /// M 0x1408B8930): `z11_valhalla`'s zone set 0 overrides it with (1, 1,
    /// 0), `m95_epilogue` (map id 12100, no override) clears black, and
    /// `ca_warhouse` (no override, the control) keeps the default.
    #[test]
    fn halo4_zone_sets_pick_the_lit_clear() {
        use blam_sim::render::lighting_interface_halo4::DEFAULT_LIT_CLEAR;
        use blam_tags::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo4) else {
            eprintln!("no Halo 4 kit, skipped");
            return;
        };
        let reader = TagReader::new(&source);
        assert_eq!(scenario_lit_clear(&reader, "levels\\multi\\z11_valhalla\\z11_valhalla", Some(0), GameId::Halo4), [1.0, 1.0, 0.0, 0.0]);
        assert_eq!(scenario_lit_clear(&reader, "environments\\solo\\m95_epilogue\\m95_epilogue", Some(0), GameId::Halo4), [0.0; 4]);
        assert_eq!(scenario_lit_clear(&reader, "levels\\multi\\ca_warhouse\\ca_warhouse", Some(0), GameId::Halo4), DEFAULT_LIT_CLEAR, "control");
        assert_eq!(scenario_lit_clear(&reader, "levels\\multi\\z11_valhalla\\z11_valhalla", None, GameId::Halo4), DEFAULT_LIT_CLEAR, "control: no zone set");
    }

    /// With the H2AMP kit: `ca_sanctuary` places decorators
    /// (`ca_sanctuary_deco`), and H2AMP draws none of them (MCC Sapien
    /// `render_decorators` 0x140BEC5C0 draws only the decorator brush's
    /// overlay): no decorator stage, no instance, the placements counted
    /// as not drawn. The control is the count itself: the level does place
    /// them, so the gate is what kept them out; Halo 4 still draws its own.
    #[test]
    fn h2amp_draws_no_placed_decorators() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        let scenario = "levels\\sway\\ca_sanctuary\\ca_sanctuary";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_sanctuary/ca_sanctuary.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_sanctuary loads");
        let part = loaded.scene.halo4.as_ref().expect("ca_sanctuary dresses for the Halo 4 frame");
        println!("ca_sanctuary: {:?}", part.stats);
        assert!(part.stats.decorators_not_drawn > 0, "control: ca_sanctuary places decorators");
        assert_eq!((part.stats.decorator_blocks, part.stats.decorator_instances), (0, 0), "H2AMP draws no placed decorator");
        assert!(!part.frame.stages.iter().any(|s| s.name == "decorators"), "no decorator stage");
        assert!(draws_placed_decorators(GameId::Halo4) && !draws_placed_decorators(GameId::Halo2Amp));
    }

    /// H2A-SKY diagnostic: ca_zanzibar's screen-fog input at the user's
    /// Sapien camera (-16.24, -4.85, 6.37), as uploaded (palette entry,
    /// blend, constants, function-table samples), and the kit shader's own
    /// math (`screen_atmospheric_fog.fx`'s table generation, mixed fog with
    /// function tables, and `GetAtmosphericFogTableCoords`) evaluated on the
    /// CPU at three world points. The CPU constants are MCC's (read stage by
    /// stage), so this is MCC's extinction there, and Baboon's GPU fog can be
    /// compared with it. Prints only.
    #[test]
    fn ca_zanzibar_fog_at_sapiens_camera() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_zanzibar\\ca_zanzibar".to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_zanzibar loads");
        let part = loaded.scene.halo4.as_ref().expect("Halo 4 frame");
        let fog = part.fog.as_ref().expect("a screen fog");
        // `BABOON_FOG_EYE=x,y,z`: another camera (a RenderDoc capture's),
        // else Sapien's first ca_zanzibar camera.
        let eye = std::env::var("BABOON_FOG_EYE").ok().map_or(blam_tags::math::RealPoint3d { x: -16.24, y: -4.85, z: 6.37 }, |spec| {
            let v: Vec<f32> = spec.split(',').map(|n| n.trim().parse().expect("BABOON_FOG_EYE=x,y,z")).collect();
            blam_tags::math::RealPoint3d { x: v[0], y: v[1], z: v[2] }
        });
        println!("eye {eye:?}");
        println!("palette {:?}; settings {:?}", fog.atmosphere.palette, fog.atmosphere.settings.iter().map(|(r, _)| &r.path).collect::<Vec<_>>());
        if let Some((_, s)) = fog.atmosphere.settings.first() {
            println!("postprocessed setting: flags {:?}\n sky {:?}\n ground {:?}\n fog light {:?}", s.flags, s.sky, s.ground, s.fog_light);
        }
        let (weights, blend, c) = fog.atmosphere.sample(fog.palette_entry(None), eye, fog.sun);
        let tables = fog.atmosphere.function_tables(&weights, &blend);
        println!("weights {weights:?}\nblend {blend:?}\nconstants {c:?}");
        if let Some(t) = &tables {
            println!("ground table [0, 64, 128, 192, 255]: {:?}", [0, 64, 128, 192, 255].map(|i| t.ground[i]));
            println!("sky table [0, 64, 128, 192, 255]: {:?}", [0, 64, 128, 192, 255].map(|i| t.sky[i]));
            // The whole tables, in the order the table pass's
            // `atmosphereGroundFunction` / `atmosphereSkyFunction` constants
            // hold them (64 float4s each), to diff against a capture.
            println!("ground table (256): {:?}", t.ground);
            println!("sky table (256): {:?}", t.sky);
        }
        // The shader, transcribed (mixed fog, `blendFunctions`).
        let [l0, l1, l2, _] = c.lut;
        let (max_d, floor, ceil, clamped_view_z) = (l0[0], l0[2], l0[3], l1[2]);
        let (coeff_a, coeff_b) = (l1[0], l1[1]);
        let (exp2_neg_a, log_one_over_b) = (l2[2], l2[3]);
        let [sky, ground, _] = c.layers;
        let bias = sky[1][3];
        let table = |t: &[f32; 256], weight: f32, d: f32, max: f32| -> f32 {
            let f = if max == 0.0 { 0.0 } else { weight * d / max };
            let x = (255.0 * f).clamp(0.0, 255.0);
            let i = x.floor() as usize;
            let j = (i + 1).min(255);
            t[i] + (t[j] - t[i]) * x.fract()
        };
        let tw = |rel: f32, h: f32| if h == 0.0 { 0.0 } else { ((h - rel) / h).clamp(0.0, 1.0).powi(2) };
        let extinction = |world: [f32; 3]| -> (f32, [f32; 2]) {
            let v = [world[0] - eye.x, world[1] - eye.y, world[2] - eye.z];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let delta = 0.0001;
            let view_off = v[2].abs() + delta;
            let world_off = (world[2].clamp(floor, ceil) - clamped_view_z).abs() + delta;
            let tx = ((1.0 / max_d) * world_off / (view_off / len)).sqrt().clamp(0.0, 1.0);
            let ty = (((world[2] - floor).max(delta) + log_one_over_b) * exp2_neg_a).clamp(0.0, 1.0);
            let Some(t) = &tables else { return (f32::NAN, [tx, ty]) };
            // Table generation at (tx, ty).
            let world_z = (coeff_a * ty).powf(coeff_b) + floor;
            let view_distance = tx * tx * max_d;
            let (vz, sz) = (eye.z, world_z);
            let top = vz.max(sz) + 0.001;
            let bottom = vz.min(sz);
            let diff = top - bottom;
            let ground_abs = ground[1][0] + ground[1][1];
            // calc_solo for the sky above the ground fog.
            let (s_top, s_bot) = (top - sky[1][1], bottom.max(ground_abs) - sky[1][1]);
            let s_top = s_top.min(sky[1][0]);
            let s_ratio = ((s_top - s_bot) / diff).clamp(0.0, 1.0);
            let s_w = tw(s_bot, sky[1][0]);
            let s_d = ((view_distance + bias) * s_ratio).max(0.0).min(sky[1][2]);
            let sky_ext = table(&t.sky, s_w, s_d, sky[1][2]);
            // calc_mixed for the ground.
            let (g_top, g_bot) = (top.min(ground_abs) - ground[1][1], bottom - ground[1][1]);
            let g_top = g_top.min(ground[1][0]);
            let g_ratio = ((g_top - g_bot) / diff).clamp(0.0, 1.0);
            let g_w = tw(g_bot, ground[1][0]);
            let g_d = ((view_distance + bias) * g_ratio).max(0.0);
            let base_d = g_d.min(sky[1][2] - s_d);
            let g_d = g_d.min(ground[1][2]);
            let ext = table(&t.ground, g_w, g_d, ground[1][2]) * table(&t.sky, 1.0, base_d, sky[1][2]);
            (sky_ext * ext, [tx, ty])
        };
        for (name, p) in [
            ("sea 1000 u out at z -4", [eye.x - 1000.0, eye.y, -4.0]),
            ("city 1500 u out at z 50", [eye.x, eye.y + 1500.0, 50.0]),
            ("sky 20° up at 4300 u", [eye.x + 4300.0 * 20f32.to_radians().cos(), eye.y, eye.z + 4300.0 * 20f32.to_radians().sin()]),
            ("rocks 30 u out at z 0", [eye.x - 30.0, eye.y, 0.0]),
        ] {
            let (e, coords) = extinction(p);
            println!("{name}: table coords {coords:?}, shader extinction {e:.3}");
        }
        // `BABOON_FOG_POINTS=x,y,z;x,y,z…`: world points (a capture's
        // reconstructed pixels) through the same transcription.
        if let Ok(spec) = std::env::var("BABOON_FOG_POINTS") {
            for p in spec.split(';') {
                let v: Vec<f32> = p.split(',').map(|n| n.trim().parse().expect("BABOON_FOG_POINTS=x,y,z;…")).collect();
                let (e, coords) = extinction([v[0], v[1], v[2]]);
                println!("point {v:?}: table coords {coords:?}, shader extinction {e:.3}");
            }
        }
    }

    /// ca_zanzibar loaded from the H2AMP kit, or `None` (skipped) without it.
    fn zanzibar() -> Option<std::sync::Arc<blam_render::main::main_game::LoadedLevel>> {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return None;
        }
        Some(
            load_level(LevelRequest {
                host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: tags,
                kit_root: None,
                game: GameId::Halo2Amp,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "levels\\sway\\ca_zanzibar\\ca_zanzibar".to_owned(),
                document: None,
                selection: None,
            })
            .expect("ca_zanzibar loads"),
        )
    }

    /// The camera at `x, y, z, yaw, pitch` with the game's field of view at
    /// `size` (the user's report and the MCC capture's views).
    fn zanzibar_camera(loaded: &blam_render::main::main_game::LoadedLevel, at: [f32; 5], size: [u32; 2]) -> blam_sim::camera::flying_camera::FlyingCamera {
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = (at[0], at[1], at[2], at[3], at[4]);
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(blam_tags::game::GameId::Halo2Amp), None, size);
        camera
    }

    /// ZAN-BAND: the user's view B (-38.82, -35.83, 81.86) showed a ragged,
    /// triangle-edged dark band on the far sea, where the sky model's opaque
    /// ocean (part 2, `ca_zan_water_ocean_calm`, z -4.1229 to -4.1231) and
    /// its alpha-blended fake fog sheet (part 4, `ca_zanzibar_skybox_fake_fog`,
    /// z -4.12305) fought: Baboon drew the ocean in the albedo pass with
    /// depth written, so the sheet failed the depth test wherever the tag's
    /// floats put the ocean a hair above it. The MCC capture (RenderDoc on
    /// H2AMP Sapien, view B) draws every sky part once, in "transparents >
    /// sky", with depth tested and never written, in the order background
    /// (1148), sun, ocean (1201), fake fog (1228), island (1247): the sheet
    /// passes everywhere and lands on the ocean. The rule: the sky materials
    /// set `render flags` bit 0, which `c_material::postprocess` (X360
    /// 0x83A7BC40, H2AMP tag_test 0x14087FAD0) makes flag 7 `disable
    /// atmosphere fog`; `render_object_mesh_parts` (X360 0x82A9EC88, H2AMP
    /// 0x1408F3530) queues an opaque part with that flag among the
    /// transparents and draws it nowhere else; the queue sorts by the
    /// material's `sort offset` (10, 5, 1, 0) from the sky's origin.
    /// Controls: the island sheet was blended before and stays so; a
    /// structure part without the flag keeps its albedo pass.
    #[test]
    fn ca_zanzibar_sky_parts_draw_once_among_the_transparents_in_the_games_order() {
        use blam_render::render::render::{plan_frame, vertex_kind};
        use blam_render::render::render_mesh::PartKind;
        use blam_render::render::render_stages::TargetFormats;
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render_visibility::visible_level;
        let Some(loaded) = zanzibar() else { return };
        let scene = &loaded.scene.scene;
        // The sky model's parts by their index range (the render model's
        // mesh 0: background 6+7650, ocean 7656+783, fake fog 8505+1446,
        // island 9951+66).
        let sky: Vec<(u32, &blam_render::render::render_instance::Instance)> =
            scene.instances.iter().enumerate().filter(|(_, i)| i.tags.intersects(DrawableTags::SKY)).map(|(k, i)| (k as u32, i)).collect();
        let part = |start: u32| {
            sky.iter()
                .find_map(|(k, instance)| {
                    let mesh = &scene.meshes[instance.mesh.0 as usize].desc;
                    mesh.parts.iter().position(|p| p.index_start == start).map(|p| (*k, instance.mesh, p as u32, mesh.parts[p].clone(), vertex_kind(instance.tags)))
                })
                .unwrap_or_else(|| panic!("the sky part at index {start}"))
        };
        let (background, ocean, fake_fog, island) = (part(6), part(7656), part(8505), part(9951));
        for (name, (_, _, _, mesh_part, vertex)) in [("background", &background), ("ocean", &ocean)] {
            let passes = &scene.materials[mesh_part.material.0 as usize].passes;
            assert_eq!(mesh_part.kind, PartKind::Transparent, "the sky {name} is queued among the transparents");
            assert!(passes.pass(TRANSPARENT, *vertex).is_some(), "the sky {name} draws in the transparent pass");
            assert!(passes.pass(ALBEDO, *vertex).is_none() && passes.pass(STATIC_LIGHTING, *vertex).is_none(), "the sky {name} draws nowhere else");
        }
        assert_eq!(island.3.kind, PartKind::Transparent, "control: the island sheet is blended");
        let sort = |p: &(u32, blam_render::render::render_mesh::MeshId, u32, blam_render::render::render_mesh::MeshPart, blam_render::render_methods::render_method_submit::VertexKind)| {
            scene.materials[p.3.material.0 as usize].passes.sort_offset()
        };
        assert_eq!((sort(&background), sort(&ocean), sort(&fake_fog)), (10.0, 1.0, 0.0), "the materials' sort offsets");
        // Control: a structure part whose material leaves the fog on keeps
        // its albedo pass.
        let deferred = scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::STRUCTURE)).any(|i| {
            scene.meshes[i.mesh.0 as usize].desc.parts.iter().any(|p| p.kind == PartKind::Opaque && scene.materials[p.material.0 as usize].passes.pass(ALBEDO, vertex_kind(i.tags)).is_some())
        });
        assert!(deferred, "control: the structure keeps its albedo passes");

        // The sky stage's plan from view B: background, ocean, fake fog.
        let size = [1230, 784];
        let camera = zanzibar_camera(&loaded, [-38.82, -35.83, 81.86, 2.6, -0.02], size);
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        let frame = loaded.scene.frame(DebugColour::Game);
        let stage = frame.stages.iter().find(|s| s.name == REACH_SKY_TRANSPARENTS_STAGE).expect("the sky's transparent stage");
        let formats = blam_render::harness::device::gpu().map_or_else(
            || TargetFormats::scene(&frame),
            |gpu| TargetFormats::for_output(gpu, &frame, &SceneTargets::for_frame(gpu, size, &frame)),
        );
        let plan = plan_frame(&FrameDesc { stages: vec![stage.clone()], ..FrameDesc::default() }, scene, &visible, &camera.view(size), &formats);
        let batches = &plan.stages[0].batches;
        let at = |p: &(u32, blam_render::render::render_mesh::MeshId, u32, blam_render::render::render_mesh::MeshPart, blam_render::render_methods::render_method_submit::VertexKind)| {
            batches.iter().position(|b| b.instance == p.0 && b.mesh == p.1 && b.part == p.2)
        };
        println!("sky stage order: background {:?}, ocean {:?}, fake fog {:?}, island {:?} of {}", at(&background), at(&ocean), at(&fake_fog), at(&island), batches.len());
        let (b, o, f) = (at(&background).expect("the background is drawn"), at(&ocean).expect("the ocean is drawn"), at(&fake_fog).expect("the fake fog is drawn"));
        assert!(b < o && o < f, "the game's order: background, ocean, then the fake fog over it ({b}, {o}, {f})");
    }

    /// ZAN-FOG: the user's view A (-38.82, -35.83, 19.10, toward the sun)
    /// washed to flat grey-white with the fog on. The MCC capture (view A)
    /// shows the screen fog (events 1405 table, 1431 apply) running before
    /// any sky part: at the sky, far-sea and island pixels the apply writes
    /// onto a cleared (black, depth 0) target, then the sky background and
    /// ocean replace it (blend one/zero) and the sheets blend over them, all
    /// with `s_atmosphere_fog_enable` 0. So the screen fog never reaches the
    /// sky. View A holds no level geometry (the capture's `A_near_sea` is
    /// the sky ocean too, depth 0), so removing the screen fog from the
    /// frame must leave the picture as it was (the HDR target, exact, under
    /// 10% of pixels changed). Control: view C (-16.24, -4.85, 6.37), whose
    /// lower rows are the beach (the capture's `C_near_sea`, depth
    /// 0.000287, fogged to extinction 0.894), changes some pixels.
    #[cfg(target_os = "macos")]
    #[test]
    fn ca_zanzibar_screen_fog_leaves_the_sky_alone() {
        use blam_render::render::render_layer_filter::{Layer, LevelGame, neutered_stages};
        let Some(loaded) = zanzibar() else { return };
        let Some(_) = blam_render::harness::device::gpu_for("ca_zanzibar_screen_fog_leaves_the_sky_alone") else { return };
        let size = [640, 408];
        let mut caches = blam_render::cache::ResourceCaches::new(blam_render::harness::device::gpu().expect("a windowless adapter"), Default::default());
        let differs = |a: &[f32; 4], b: &[f32; 4]| (0..3).any(|c| (a[c] - b[c]).abs() > 1e-3 + 0.01 * a[c].abs().max(b[c].abs()));
        // The pixels the screen fog changes from `at`: the frame against the
        // same frame with the stage emptied.
        let mut changed_from = |at: [f32; 5]| -> (usize, usize) {
            let camera = zanzibar_camera(&loaded, at, size);
            let fogged = level_hdr(&loaded, camera, &|_, _| {}, &mut caches, size);
            let unfogged = level_hdr(
                &loaded,
                camera,
                &|frame, _| {
                    for stage in frame.stages.iter_mut().filter(|s| s.name == "screen fog") {
                        stage.select.tags = DrawableTags(0);
                    }
                },
                &mut caches,
                size,
            );
            (fogged.iter().zip(&unfogged).filter(|(a, b)| differs(a, b)).count(), fogged.len())
        };
        assert!(neutered_stages(LevelGame::Halo4, Layer::Fog).contains(&"screen fog"), "control: the stage removed is the Fog layer's screen fog");
        let (changed, total) = changed_from([-38.82, -35.83, 19.10, 2.6, 0.09]);
        let (beach, _) = changed_from([-16.24, -4.85, 6.37, 2.62, 0.0]);
        let share = changed as f32 / total as f32;
        println!("the screen fog changed {changed} of {total} pixels at view A ({:.1}%), {beach} at view C", share * 100.0);
        assert!(beach > 0, "control: the screen fog reaches view C's beach");
        assert!(share < 0.10, "the screen fog reached the sky: it changed {:.1}% of the picture", share * 100.0);
    }

    /// With the H2AMP kit, at Sapien's ca_zanzibar camera facing the fog
    /// light: the light shafts run with the Fog layer shown, and not with it
    /// hidden. Sapien's `render_atmosphere_fog 0` (`g_rasterizer_game_states
    /// +2`, A 0x140844630) makes `sample_atmosphere` (A 0x140888EF0) leave the
    /// view's parameters zeroed, so `RenderLightShaftBuffer`'s shaft weight
    /// (+364) is 0 and the shafts are skipped; Baboon ran them with the fog
    /// hidden, the cream wash over the fog-off sky. The control is the
    /// shown layer.
    #[test]
    fn ca_zanzibar_shafts_follow_the_fog_layer() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_zanzibar\\ca_zanzibar".to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_zanzibar loads");
        let part = loaded.scene.halo4.as_ref().expect("Halo 4 frame");
        assert!(part.light_shafts.is_some(), "ca_zanzibar's fog has light shafts");
        // Sapien's camera, facing the fog light (yaw 132°, pitch 20°).
        let eye = [-16.26, -4.86, 6.37];
        let toward = [-0.629, 0.698, 0.342];
        part.set_frame_view(camera_at(eye, std::array::from_fn(|k| eye[k] + 100.0 * toward[k])).view([1280, 720]));
        let shafts = |part: &Halo4Part| part.frame_now().stages.iter().filter(|s| s.name.starts_with("light shaft")).count();
        part.lighting.exposure.set_fog_hidden(false);
        assert_eq!(shafts(part), 3, "the control: with the fog shown, the three shaft passes");
        part.lighting.exposure.set_fog_hidden(true);
        let hidden = shafts(part);
        part.lighting.exposure.set_fog_hidden(false);
        assert_eq!(hidden, 0, "the fog hidden still frames the shafts");
    }

    /// With the H2AMP kit: `ca_forge_skybox01`'s `tempcubeshape` (BSP
    /// instance flags 0x0802, `render only` + `cinema only`; material
    /// `ca_forge_invisible`, plain `srf_pbr`) was drawn as a black box around
    /// the start camera. The game's per-instance visibility skips `cinema
    /// only` outside a cinematic (`halo2a_tag_test` 0x140775960), so the
    /// level view leaves it out. Controls: the flag is read by name on that
    /// instance, and the BSP's clusters still reach the scene.
    #[test]
    fn h2amp_leaves_cinema_only_instances_out() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_render::render::render_structure::InstanceOrigin;
        use blam_tags::game::GameId;
        let scenario = "levels\\sway\\ca_forge_skybox01\\ca_forge_skybox01";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_forge_skybox01/ca_forge_skybox01.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_forge_skybox01 loads");
        let mut cinema_only = Vec::new();
        for bsp in &loaded.level.bsps {
            for (i, instance) in bsp.structure.instances.iter().enumerate() {
                if instance.flags.cinema_only {
                    cinema_only.push((bsp.index, i as u16, instance.name.clone()));
                }
            }
        }
        println!("cinema only: {cinema_only:?}");
        assert!(cinema_only.iter().any(|(_, _, name)| name == "tempcubeshape"), "control: tempcubeshape reads as cinema only");
        let origins = &loaded.scene.origins;
        for (bsp, index, name) in &cinema_only {
            let placed = origins.iter().any(|o| matches!(o, InstanceOrigin::Instance { bsp: b, index: i } if b == bsp && i == index));
            assert!(!placed, "{name} (cinema only) reached the scene");
        }
        // That BSP holds only `tempcubeshape`: its clusters are the control.
        let bsp = cinema_only[0].0;
        assert!(origins.iter().any(|o| matches!(o, InstanceOrigin::Cluster { bsp: b, .. } if *b == bsp)), "control: the BSP's clusters are drawn");
    }

    /// With the Halo 4 kit: `ca_blood_crash` (a valid `Lbsp`) dresses for the
    /// Halo 4 frame: its BSP lightmapped, materials built on `world` and
    /// `rigid`, per-pixel instances on their own UVs, every mesh and
    /// instance still named. The control, the same level with its lightmaps
    /// taken away, must disagree: no BSP lightmapped, no per-pixel instance,
    /// every part on the `static_probe` deviation.
    #[test]
    fn ca_blood_crash_dresses_for_the_halo4_frame() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_blood_crash/ca_blood_crash.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
        let mut level = level_load(&provider, "levels\\multi\\ca_blood_crash\\ca_blood_crash", None, &CreationOptions::default()).expect("ca_blood_crash loads");
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let dress = |level: &Level| {
            let mut scene = blam_render::render::render_structure::build_level_scene(level);
            let part = dress_halo4(level, &mut scene, &source, None, &BaboonH4Host);
            (scene, part)
        };
        let (scene, part) = dress(&level);
        let per_pixel = scene.scene.instances.iter().filter(|i| matches!(i.lighting, InstanceLighting::PerPixel { .. })).count();
        println!("ca_blood_crash: {} bsps, {:?}, {per_pixel} per-pixel instances, timings {:?}", level.bsps.len(), part.stats, part.timings);
        for note in part.notes.iter().take(20) {
            println!("NOTE {note}");
        }
        assert!(part.stats.lightmapped_bsps > 0, "ca_blood_crash's Lbsp is valid");
        assert!(part.stats.built > 0, "no Halo 4 material built");
        assert!(part.stats.materials_failed < part.stats.materials, "every material failed");
        assert!(per_pixel > 0 && part.stats.uv_copies > 0, "no per-pixel instance on its own UVs");
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        assert_level_composite_and_fxaa(&part.frame);
        for bsp in &mut level.bsps {
            bsp.lightmap = None;
        }
        let (unlit_scene, unlit) = dress(&level);
        let unlit_per_pixel = unlit_scene.scene.instances.iter().filter(|i| matches!(i.lighting, InstanceLighting::PerPixel { .. })).count();
        println!("ca_blood_crash without lightmaps: {:?}, {unlit_per_pixel} per-pixel", unlit.stats);
        assert_eq!((unlit.stats.lightmapped_bsps, unlit_per_pixel, unlit.stats.uv_copies), (0, 0, 0));
        assert!(unlit.stats.deviations > part.stats.deviations, "without a lightmap every part takes the deviation");
    }

    /// With the Halo 4 kit: `ca_gore_valley` with H4-A's assembly places its
    /// objects and sky through Halo 4's materials, each object lit by its
    /// root's sample. The control: the same objects with no H4-A lights all
    /// take the default light, where with them some do not.
    #[test]
    fn gore_valley_places_lit_objects_and_its_sky() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &provider);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = blam_render::render::render_structure::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly), &BaboonH4Host);
        println!("ca_gore_valley: {:?}, timings {:?}", part.stats, part.timings);
        for note in part.notes.iter().take(30) {
            println!("NOTE {note}");
        }
        assert!(part.stats.objects > 0, "no object placed");
        assert!(part.stats.object_materials > 0, "no object material built");
        assert!(part.stats.sky > 0, "the sky did not place");
        assert!(scene.scene.instances.iter().any(|i| i.tags.intersects(DrawableTags::SKY) && matches!(i.lighting, InstanceLighting::Probe(_))));
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &provider);
        let lit = level_object_lights(&objects, &assembly.object_lights);
        let unlit = level_object_lights(&objects, &[]);
        let differing = lit.iter().filter(|l| **l != H4PassLight::DEFAULT).count();
        println!("ca_gore_valley: {} of {} objects lit by a sample; H4-A sampled {}", differing, lit.len(), part.stats.lit_objects);
        assert!(differing > 0, "every object took the default light: H4-A's samples did not reach the objects");
        assert!(unlit.iter().all(|l| *l == H4PassLight::DEFAULT), "the control: no samples, every object default");
    }

    /// With the Halo 4 kit: `ca_gore_valley`'s decorators dress as stage 5
    /// draws (one per block, tagged `DECORATOR`) with the stage before the
    /// albedo and explicit 144 after static lighting. The control: the same
    /// level with H4-A's decorators emptied gets neither stage and no block.
    #[test]
    fn gore_valley_dresses_its_decorators() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let mut assembly = halo4_level_assembly(&level, &provider);
        let placed: usize = assembly.decorators.bsps.iter().map(|b| b.placed).sum();
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = blam_render::render::render_structure::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly), &BaboonH4Host);
        println!("ca_gore_valley decorators: {placed} placed by H4-A; {:?}", part.stats);
        for note in part.notes.iter().filter(|n| n.contains("decorator") || n.contains("144")).take(20) {
            println!("NOTE {note}");
        }
        assert!(placed > 0, "H4-A placed no decorator in ca_gore_valley");
        assert!(part.stats.decorator_blocks > 0, "no decorator block dressed");
        assert!(part.stats.single_pass_composite, "explicit 144 did not build");
        // One instance per block and LOD model, one pick per block.
        let picks: std::collections::BTreeSet<u32> = scene.scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::DECORATOR)).map(|i| i.pick.0).collect();
        assert_eq!(picks.len(), part.stats.decorator_blocks);
        let names: Vec<&str> = part.frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} stage in {names:?}"));
        assert!(at("clear") < at("decorators") && at("decorators") < at("albedo"));
        assert!(at("clear") < at("stipple") && at("stipple") < at("decorators"), "the stipple pattern before the decorators");
        assert!(at("static lighting") < at("single-pass composite") && at("single-pass composite") < at("transparents"));
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        for b in &mut assembly.decorators.bsps {
            b.clusters.iter_mut().for_each(Vec::clear);
            b.placed = 0;
        }
        let mut bare = blam_render::render::render_structure::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, Some(&assembly), &BaboonH4Host);
        assert_eq!(control.stats.decorator_blocks, 0);
        assert!(!control.frame.stages.iter().any(|s| s.name == "decorators"), "the control has no decorator stage");
        // The stipple pattern stays only for the object imposters' hand-over.
        let object_imposters = control.object_imposters.is_some();
        assert!(object_imposters || !control.frame.stages.iter().any(|s| s.name == "stipple"), "the control's stipple serves only the object imposters");
        // The composite stays only for what the imposters stamp (stage 12 is
        // added for them when the decorators did not).
        println!("control: {} imposters, composite {}", control.stats.imposters, control.stats.single_pass_composite);
        assert_eq!(control.frame.stages.iter().any(|s| s.name == "single-pass composite"), control.stats.imposters > 0, "the control composites only for imposters");
    }

    /// Finish one draw attempt; each probe reads only its requested
    /// attachments after the pipelines settle.
    fn submit_level_frame(
        gpu: &Gpu,
        record: impl FnOnce(&mut wgpu::CommandEncoder) -> blam_render::render::render::FrameStats,
    ) -> blam_render::render::render::FrameStats {
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot") });
        let stats = record(&mut encoder);
        let submission = gpu.queue.submit([encoder.finish()]);
        gpu.device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(std::time::Duration::from_secs(30)) })
            .expect("the level shot finishes");
        stats
    }

    /// One frame of `loaded` from `camera`: `edit` changes the frame,
    /// `keep` filters the visible instances. Redrawn until the pipelines
    /// settle.
    fn level_shot(
        loaded: &blam_render::main::main_game::LoadedLevel,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        edit: &dyn Fn(&mut FrameDesc, &blam_sim::render::render_view::View),
        keep: &dyn Fn(u32) -> bool,
        caches: &mut blam_render::cache::ResourceCaches,
        size: [u32; 2],
    ) -> Vec<u8> {
        level_shot_with_stats(loaded, camera, edit, keep, caches, size).0
    }

    /// The frame's counts beside a shot, for a gate to tell a stage that
    /// drew nothing from one whose draws changed no pixel.
    fn stats_line(stats: &blam_render::render::render::FrameStats) -> String {
        format!(
            "{} stages, {} draws, {} instances, {} waiting, {} failed pipelines, {} parts without pass, {} layout mismatches, {} missing textures, {} frame textures",
            stats.stages, stats.draws, stats.instances, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.frame_textures
        )
    }

    /// [`level_shot`] with the last frame's counts.
    fn level_shot_with_stats(
        loaded: &blam_render::main::main_game::LoadedLevel,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        edit: &dyn Fn(&mut FrameDesc, &blam_sim::render::render_view::View),
        keep: &dyn Fn(u32) -> bool,
        caches: &mut blam_render::cache::ResourceCaches,
        size: [u32; 2],
    ) -> (Vec<u8>, blam_render::render::render::FrameStats) {
        let gpu = blam_render::harness::device::gpu().expect("a windowless adapter");
        let (targets, _, stats) = render_level_shot(loaded, camera, edit, keep, caches, size);
        (read_back_rgba8(gpu, &targets.ldr), stats)
    }

    /// Keep the frame and the actual attachments together until the caller
    /// has read back the final picture or the meter it needs.
    fn render_level_shot(
        loaded: &blam_render::main::main_game::LoadedLevel,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        edit: &dyn Fn(&mut FrameDesc, &blam_sim::render::render_view::View),
        keep: &dyn Fn(u32) -> bool,
        caches: &mut blam_render::cache::ResourceCaches,
        size: [u32; 2],
    ) -> (SceneTargets, FrameDesc, blam_render::render::render::FrameStats) {
        use blam_render::harness::device;
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::render::render::run_frame;
        let gpu = device::gpu().expect("a windowless adapter");
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        visible.instances.retain(|(i, _)| keep(*i));
        let view = camera.view(size);
        let mut frame = loaded.scene.frame(DebugColour::Game);
        // Diagnostic edits can remove the stage that declares the HDR preference.
        let targets = SceneTargets::for_frame(gpu, size, &frame);
        edit(&mut frame, &view);
        let mut last = blam_render::render::render::FrameStats::default();
        let mut told = std::collections::HashSet::new();
        for _ in 0..12 {
            last = submit_level_frame(gpu, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, caches, &view, encoder, &targets));
            // Each distinct error once, on one line, its head (the label) and
            // its tail (naga's reason follows the source excerpt).
            for error in &last.errors {
                let flat = error.split_whitespace().collect::<Vec<_>>().join(" ");
                if told.insert(flat.clone()) {
                    let chars: Vec<char> = flat.chars().collect();
                    let text = if chars.len() <= 360 {
                        flat
                    } else {
                        format!("{} … {}", chars[..180].iter().collect::<String>(), chars[chars.len() - 180..].iter().collect::<String>())
                    };
                    println!("  error: {text}");
                }
            }
            if last.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        (targets, frame, last)
    }

    /// One frame of `loaded` from `camera` (edited by `edit`), read back as
    /// its depth and stencil after the last stage, with the visible
    /// instances it drew. Redrawn until the pipelines settle.
    fn level_depth_stencil(
        loaded: &blam_render::main::main_game::LoadedLevel,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        edit: &dyn Fn(&mut FrameDesc, &blam_sim::render::render_view::View),
        caches: &mut blam_render::cache::ResourceCaches,
        size: [u32; 2],
    ) -> (Vec<f32>, Vec<u8>, Vec<u32>) {
        use blam_render::rasterizer::rasterizer_readback::read_back;
        use blam_render::rasterizer::rasterizer_readback::read_back_depth;
        use blam_render::harness::device;
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::render::render::run_frame;
        let gpu = device::gpu().expect("a windowless adapter");
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        let view = camera.view(size);
        let mut frame = loaded.scene.frame(DebugColour::Game);
        let targets = SceneTargets::for_frame(gpu, size, &frame);
        edit(&mut frame, &view);
        for _ in 0..12 {
            let stats = submit_level_frame(gpu, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, caches, &view, encoder, &targets));
            if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let depth = read_back_depth(gpu, &targets.depth);
        let stencil = read_back(gpu, &targets.depth.texture, wgpu::TextureAspect::StencilOnly, 0, 0).expect("the texture reads back");
        (depth, stencil, visible.instances.iter().map(|(i, _)| *i).collect())
    }

    /// One frame of `loaded` from `camera` (edited by `edit`), its HDR
    /// target read back after the last stage as exact RGBA floats (alpha
    /// 1 for packed RGB). Redrawn until the pipelines settle.
    fn level_hdr(
        loaded: &blam_render::main::main_game::LoadedLevel,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        edit: &dyn Fn(&mut FrameDesc, &blam_sim::render::render_view::View),
        caches: &mut blam_render::cache::ResourceCaches,
        size: [u32; 2],
    ) -> Vec<[f32; 4]> {
        level_hdr_edited(loaded, camera, edit, &|_| true, caches, size)
    }

    /// [`level_hdr`] with only the visible instances `keep` passes.
    fn level_hdr_kept(
        loaded: &blam_render::main::main_game::LoadedLevel,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        keep: &dyn Fn(u32) -> bool,
        caches: &mut blam_render::cache::ResourceCaches,
        size: [u32; 2],
    ) -> Vec<[f32; 4]> {
        level_hdr_edited(loaded, camera, &|_, _| {}, keep, caches, size)
    }

    fn level_hdr_edited(
        loaded: &blam_render::main::main_game::LoadedLevel,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        edit: &dyn Fn(&mut FrameDesc, &blam_sim::render::render_view::View),
        keep: &dyn Fn(u32) -> bool,
        caches: &mut blam_render::cache::ResourceCaches,
        size: [u32; 2],
    ) -> Vec<[f32; 4]> {
        use blam_render::harness::device;
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::render::render::run_frame;
        let gpu = device::gpu().expect("a windowless adapter");
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        visible.instances.retain(|(i, _)| keep(*i));
        let view = camera.view(size);
        let mut frame = loaded.scene.frame(DebugColour::Game);
        let targets = SceneTargets::for_frame(gpu, size, &frame);
        edit(&mut frame, &view);
        for _ in 0..12 {
            let stats = submit_level_frame(gpu, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, caches, &view, encoder, &targets));
            if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        read_back_hdr(gpu, &targets.hdr).as_chunks::<4>().0.iter().map(|t| t.map(half_to_f32)).collect()
    }

    use blam_tags::math::floating_point_tools::half_to_f32;

    /// One frame of `loaded` from `camera` (edited by `edit`), its frame
    /// target `target` (an `Rg16Float` one) read back after the last stage
    /// as (R, G) floats. Redrawn until the pipelines settle. The texture is
    /// the frame-target cache's, looked up again after the frame: empty when
    /// the frame has no such target.
    fn level_frame_target_rg(
        loaded: &blam_render::main::main_game::LoadedLevel,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        edit: &dyn Fn(&mut FrameDesc, &blam_sim::render::render_view::View),
        caches: &mut blam_render::cache::ResourceCaches,
        size: [u32; 2],
        target: u32,
    ) -> Vec<[f32; 2]> {
        use blam_render::rasterizer::rasterizer_readback::read_back;
        use blam_render::harness::device;
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::render::render::run_frame;
        let gpu = device::gpu().expect("a windowless adapter");
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        let view = camera.view(size);
        let mut frame = loaded.scene.frame(DebugColour::Game);
        let targets = SceneTargets::for_frame(gpu, size, &frame);
        edit(&mut frame, &view);
        for _ in 0..12 {
            let stats = submit_level_frame(gpu, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, caches, &view, encoder, &targets));
            if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let Some(&(format, extent, nth)) = frame.targets_for_output(gpu, &targets).get(target as usize) else { return Vec::new() };
        assert_eq!(format, wgpu::TextureFormat::Rg16Float, "frame target {target} ({}) is not Rg16Float", frame.targets[target as usize].name);
        let texture = caches.meshes.frame.target_nth(gpu, format, extent, nth);
        let bytes = read_back(gpu, &texture.texture, wgpu::TextureAspect::All, 0, 0).expect("the texture reads back");
        bytes.as_chunks::<4>().0.iter().map(|t| [half_to_f32(u16::from_le_bytes([t[0], t[1]])), half_to_f32(u16::from_le_bytes([t[2], t[3]]))]).collect()
    }

    /// Vertex `v`'s position (three floats at the record's start).
    fn engine_mesh_position(vertices: &[u8], stride: usize, v: usize) -> [f32; 3] {
        let f = |at: usize| vertices.get(at..at + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        [f(v * stride), f(v * stride + 4), f(v * stride + 8)]
    }

    /// With the H2AMP kit and a GPU, at the user's two ca_relic cameras:
    /// the near-shore sea (`ca_relic_closewater_01` on `water_io_relic`, a
    /// part of the sky model `ca_relic_sky`, drawn among the transparents;
    /// the scenery `ca_relic_oceanwater_close` is in the palette but not
    /// placed) builds and covers pixels. Before, its effect did not parse
    /// (the D3D11 `SamplerState MeshTextureSampler { .. }` block) and no
    /// pass was compiled, so the seabed showed bare. The material must
    /// build: no "closewater … not drawn" note. The control is the same
    /// frame without its transparents stages (the sky's sort and the sorted
    /// list): the change between the two is
    /// the water's (the level's other transparents there are a few
    /// particles). Then its colour from the user's Sapien camera: lit and
    /// translucent with foam, not the near-black sheet it drew while the
    /// sky read the cleared sample (`objects::H4PassLight::sky`).
    /// `BABOON_WATER_SHOTS=<dir>` writes both pictures from each camera.
    #[test]
    fn ca_relic_near_shore_water_covers_the_shore() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        const TEST: &str = "ca_relic_near_shore_water_covers_the_shore";
        let scenario = "levels\\sway\\ca_relic\\ca_relic";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_relic/ca_relic.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        if device::gpu_for(TEST).is_none() {
            return;
        }
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_relic loads");
        let part = loaded.scene.halo4.as_ref().expect("ca_relic dresses for the Halo 4 frame");
        let unbuilt: Vec<&String> = part.notes.iter().filter(|n| n.contains("closewater") || n.contains("water_io")).collect();
        assert!(unbuilt.is_empty(), "the close water's material did not build: {unbuilt:?}");
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        const SIZE: [u32; 2] = [738, 473];
        let all = |_: u32| true;
        // The sky's blended parts, the sea among them, draw in their own
        // sort before the sorted list (`render_transparents` A 0x1408B5BF0:
        // `submit_and_render_sky(2, …)` first): both go.
        use blam_render::render::views::render_player_view_halo4::REACH_SKY_TRANSPARENTS_STAGE;
        let dry = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| s.name != "transparents" && s.name != REACH_SKY_TRANSPARENTS_STAGE);
        let shots = std::env::var("BABOON_WATER_SHOTS").ok();
        // The user's cameras (377 and 378); their yaw and pitch were not
        // given, so each looks round, level and down.
        for (name, position) in [("377", [-6.37, -29.92, 6.77]), ("378", [-14.70, -37.29, -2.72])] {
            let mut best = (0, 0.0, 0.0);
            for k in 0..16 {
                let (yaw, pitch) = ((k % 8) as f32 * std::f32::consts::FRAC_PI_4, if k < 8 { -0.35 } else { 0.0 });
                let camera = FlyingCamera { position: engine_point(position), yaw, pitch, fov_y: 1.0, speed: 1.0 };
                let wet = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
                let bare = level_shot(&loaded, camera, &dry, &all, &mut caches, SIZE);
                let changed = differing(&wet, &bare);
                println!("  camera {name} yaw {yaw:.2} pitch {pitch}: the close water changes {changed} px");
                if let Some(dir) = &shots {
                    let dir = std::path::Path::new(dir);
                    crate::app::model_preview::next::harness::object_shot::save_png(&dir.join(format!("ca_relic_{name}_{k}_water.png")), &wet, SIZE);
                    crate::app::model_preview::next::harness::object_shot::save_png(&dir.join(format!("ca_relic_{name}_{k}_bare.png")), &bare, SIZE);
                }
                if changed > best.0 {
                    best = (changed, yaw, pitch);
                }
            }
            // A tenth of the picture at least: the near-shore sea fills the
            // lower half of both of the user's pictures.
            let floor = (SIZE[0] * SIZE[1] / 10) as usize;
            assert!(best.0 >= floor, "camera {name}: the close water covers {} px at best (yaw {}, pitch {}), under {floor}", best.0, best.1, best.2);
        }
        // The colour, against the user's H2A Sapien shot from (−8.25,
        // −26.46, 1.55) looking out to sea: the near-shore water is
        // translucent (the seabed shows through), lit, with bright foam;
        // it was an opaque near-black sheet while the sky (which carries
        // it) read the cleared sample. Over the pixels the water changes:
        // few near black, the seabed's texture kept, some foam.
        let camera = FlyingCamera { position: engine_point([-8.28, -25.45, 1.47]), yaw: 0.0, pitch: -0.45, fov_y: 1.0, speed: 1.0 };
        let wet = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
        let bare = level_shot(&loaded, camera, &dry, &all, &mut caches, SIZE);
        if let Some(dir) = &shots {
            let dir = std::path::Path::new(dir);
            crate::app::model_preview::next::harness::object_shot::save_png(&dir.join("ca_relic_424_water.png"), &wet, SIZE);
            crate::app::model_preview::next::harness::object_shot::save_png(&dir.join("ca_relic_424_bare.png"), &bare, SIZE);
        }
        let traits = |wet: &[u8]| -> (usize, f32, f32, usize) {
            let luma = |p: &[u8; 4]| 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
            let pairs: Vec<(&[u8; 4], &[u8; 4])> =
                wet.as_chunks::<4>().0.iter().zip(bare.as_chunks::<4>().0.iter()).filter(|(w, b)| w[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 2)).collect();
            let deviation = |values: &[f32]| {
                let mean = values.iter().sum::<f32>() / values.len().max(1) as f32;
                (values.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / values.len().max(1) as f32).sqrt()
            };
            let wet_luma: Vec<f32> = pairs.iter().map(|(w, _)| luma(w)).collect();
            let bare_luma: Vec<f32> = pairs.iter().map(|(_, b)| luma(b)).collect();
            let black = pairs.iter().filter(|(w, _)| w[..3].iter().all(|c| *c < 20)).count();
            // Foam: the water's bright tail, over twice its median (a fixed
            // 8-bit cut counted the white spawn markers drawn among the
            // transparents, and missed the foam once they turned blue).
            let mut sorted = wet_luma.clone();
            sorted.sort_by(f32::total_cmp);
            let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
            let foam = wet_luma.iter().filter(|l| **l > 2.0 * median.max(1.0)).count();
            (pairs.len(), black as f32 / pairs.len().max(1) as f32, deviation(&wet_luma) / deviation(&bare_luma).max(1e-3), foam)
        };
        let (water, black, texture, foam) = traits(&wet);
        println!("  424: water {water} px, near black {black:.3}, texture kept {texture:.3}, foam {foam} px");
        assert!(water >= (SIZE[0] * SIZE[1] / 10) as usize, "the water covers too little of the shot: {water} px");
        // Measured on the 15:51 build next to the Sapien shot: 0.1% near
        // black, the texture's spread 1.19× the bare seabed's, 5.6% of the
        // water over twice its median luminance; the floors keep about a
        // third of that margin.
        assert!(black < 0.05, "{:.0}% of the water is near black (Sapien: lit, translucent)", black * 100.0);
        assert!(texture > 0.5, "the seabed's texture does not show through the water ({texture:.3})");
        assert!(foam * 50 >= water, "no bright foam along the shore ({foam} of {water} px)");
        // The control: the same water painted the old opaque near-black
        // fails each of the colour traits.
        let painted: Vec<u8> = wet
            .as_chunks::<4>()
            .0
            .iter()
            .zip(bare.as_chunks::<4>().0.iter())
            .flat_map(|(w, b)| if w[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 2) { [4, 5, 6, 255] } else { *w })
            .collect();
        let (_, black, texture, foam) = traits(&painted);
        assert!(black >= 0.05 && texture <= 0.5 && foam * 50 < water, "control: a near-black sheet passed ({black:.3}, {texture:.3}, {foam})");
    }

    /// With the H2AMP kit and a GPU: a camera under ca_relic's sea (inside
    /// `structure_design` water volume 281, below its surface at z −4.76)
    /// gets the underwater pass where `render_water` draws it, and loses the
    /// transparents (`render_transparents` skips them under water); the
    /// pass changes the picture (the frame without its two stages is the
    /// comparison). The control: the user's camera 378 at the same x, y,
    /// above the surface, gets no pass, keeps its transparents, and the
    /// same edit changes nothing. `BABOON_WATER_SHOTS=<dir>` writes the
    /// pictures.
    #[test]
    fn ca_relic_underwater_fogs_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::render::render_water_h2a::UNDERWATER_COPY_STAGE;
        use blam_render::render::render_water_h2a::UNDERWATER_STAGE;
        use blam_sim::physics::water_physics_h2a::camera_volume;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        let Some(loaded) = load_ca_relic("ca_relic_underwater_fogs_the_picture") else { return };
        let part = loaded.scene.halo4.as_ref().expect("ca_relic dresses for the Halo 4 frame");
        let under = part.underwater.as_ref().expect("ca_relic has water volumes and its underwater pass builds");
        println!("ca_relic: {} water volumes", under.volumes.len());
        const SIZE: [u32; 2] = [738, 473];
        let below = FlyingCamera { position: engine_point([-14.70, -37.29, -8.0]), yaw: 0.6, pitch: 0.0, fov_y: 1.0, speed: 1.0 };
        let above = FlyingCamera { position: engine_point([-14.70, -37.29, -2.72]), ..below };
        assert!(camera_volume(&under.volumes, [-14.70, -37.29, -8.0]).is_some(), "the camera below is in a volume");
        assert!(camera_volume(&under.volumes, [-14.70, -37.29, -2.72]).is_none(), "control: the camera above is in none");
        let names = |camera: FlyingCamera| {
            let mut frame = part.frame.clone();
            under.apply(&mut frame, &camera.view(SIZE));
            frame.stages.iter().map(|s| s.name).collect::<Vec<_>>()
        };
        let (wet, dry) = (names(below), names(above));
        assert!(wet.contains(&UNDERWATER_STAGE) && wet.contains(&UNDERWATER_COPY_STAGE) && !wet.contains(&"transparents"), "{wet:?}");
        assert!(!dry.contains(&UNDERWATER_STAGE) && dry.contains(&"transparents"), "control: {dry:?}");
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| s.name != UNDERWATER_STAGE && s.name != UNDERWATER_COPY_STAGE);
        let shots = std::env::var("BABOON_WATER_SHOTS").ok();
        let mut changed = Vec::new();
        for (name, camera) in [("below", below), ("above", above)] {
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let bare = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
            let n = differing(&with, &bare);
            println!("  {name}: the underwater pass changes {n} px");
            if let Some(dir) = &shots {
                let dir = std::path::Path::new(dir);
                crate::app::model_preview::next::harness::object_shot::save_png(&dir.join(format!("ca_relic_underwater_{name}.png")), &with, SIZE);
                crate::app::model_preview::next::harness::object_shot::save_png(&dir.join(format!("ca_relic_underwater_{name}_without.png")), &bare, SIZE);
            }
            changed.push(n);
        }
        let floor = (SIZE[0] * SIZE[1] / 2) as usize;
        assert!(changed[0] >= floor, "under water the pass changes {} px, under {floor}", changed[0]);
        // The frames are not bit-exact run to run (51 px of 349,074 seen):
        // a thousandth of the picture.
        assert!(changed[1] <= (SIZE[0] * SIZE[1] / 1000) as usize, "control: above water nothing changes ({} px)", changed[1]);
    }

    /// `ca_relic` loaded with the H2AMP kit and a GPU (skips without).
    fn load_ca_relic(test: &str) -> Option<Arc<blam_render::main::main_game::LoadedLevel>> {
        use blam_render::harness::device;
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_relic/ca_relic.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return None;
        }
        device::gpu_for(test)?;
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_relic\\ca_relic".to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("ca_relic loads"))
    }

    /// SKY-SELECT (Halo 4): every scenario sky is made an object and a view
    /// keeps its camera BSP's `default sky` (`GetSkyObjectFromBspIndex`).
    /// ca_rattler has two skies and both its BSPs name sky 1 (the preview
    /// drew sky 0 before): a camera in BSP 0 keeps all of sky 1's instances
    /// and none of sky 0's. Control: no camera cluster keeps no sky.
    #[test]
    fn a_view_keeps_its_camera_bsps_default_sky() {
        use blam_render::render::render_visibility::VisibleSet;
        let Some(loaded) = load_halo4("levels\\dlc\\ca_rattler\\ca_rattler", "a_view_keeps_its_camera_bsps_default_sky") else { return };
        let part = loaded.scene.halo4.as_ref().expect("a Halo 4 part");
        println!("ca_rattler skies: {:?}", part.skies);
        assert_eq!(part.skies.iter().map(|(s, _)| *s).collect::<Vec<_>>(), vec![0, 1], "both skies are made objects");
        assert_eq!(loaded.level.scenario.bsps[0].default_sky, Some(1));
        let one = part.skies[1].1.clone();
        let in_sky = |i: u32| part.skies.iter().any(|(_, r)| r.contains(&i));
        let all = VisibleSet { instances: (0..loaded.scene.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let mut view = all.clone();
        part.keep_visible_sky(&loaded.level, &mut view, Some((0, 0)));
        let kept: Vec<u32> = view.instances.iter().map(|(i, _)| *i).filter(|&i| in_sky(i)).collect();
        assert!(!one.is_empty() && kept.len() == one.len() && kept.iter().all(|i| one.contains(i)), "sky 1 alone: {kept:?}");
        let mut control = all;
        part.keep_visible_sky(&loaded.level, &mut control, None);
        assert!(control.instances.iter().all(|(i, _)| !in_sky(*i)), "control: no cluster, no sky");
    }

    fn load_halo4(scenario: &str, test: &str) -> Option<Arc<blam_render::main::main_game::LoadedLevel>> {
        use blam_render::harness::device;
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return None;
        }
        device::gpu_for(test)?;
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo4,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("the level loads"))
    }

    /// With the Halo 4 and Reach kits (and a GPU for the load): the
    /// camera-path pop reproduction. A camera at the game's own field of
    /// view walks straight across `z11_valhalla`, `ca_gore_valley` and
    /// `30_settlement` (corner to corner of the structure, mid height) in
    /// 0.25 wu steps; every instance fade that jumps by 0.5 or more between
    /// two steps is a pop. A pop whose own rule has a band of at least 1 wu
    /// (four steps) at that view cannot happen and fails the test; cuts the
    /// game makes too (a band under 1 wu, a decorator block's cull) are
    /// printed. The control is the detector's own test
    /// (`scene::instance::tests::the_path_detector_finds_a_cut_and_not_a_band`).
    #[test]
    fn level_camera_paths_pop_only_where_the_game_cuts() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_render::render::render_instance::fade_band;
        use blam_render::render::render_instance::path_pops;
        use blam_render::render::render_instance::straight_path;
        use blam_tags::math::real_math::Aabb;
        use blam_render::render::render_instance::DrawableTags;
        use blam_tags::game::GameId;
        const SIZE: [u32; 2] = [1920, 1080];
        const STEP: f32 = 0.25;
        for (game, scenario) in [
            (GameId::Halo4, "levels\\multi\\z11_valhalla\\z11_valhalla"),
            (GameId::Halo4, "levels\\multi\\ca_gore_valley\\ca_gore_valley"),
            (GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement"),
        ] {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H4EK / BLAM_TEST_HREK", &file);
                continue;
            }
            if blam_render::harness::device::gpu_for("level_camera_paths_pop_only_where_the_game_cuts").is_none() {
                return;
            }
            let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, kit_root: None, game, definitions_root: crate::core::bundled::locate_definitions_root(), scenario: scenario.to_owned(), document: None, selection: None };
            let loaded = load_level(request).expect("the level loads");
            let scene = &loaded.scene.scene;
            let bounds = scene
                .instances
                .iter()
                .filter(|i| i.tags.intersects(DrawableTags::STRUCTURE) && !i.tags.intersects(DrawableTags::SKY))
                .map(|i| scene.meshes[i.mesh.0 as usize].desc.bounds.transformed(&i.transform))
                .fold(Aabb::EMPTY, Aabb::union);
            let z = 0.5 * (bounds.min[2] + bounds.max[2]);
            let (from, to) = ([bounds.min[0], bounds.min[1], z], [bounds.max[0], bounds.max[1], z]);
            let length = ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2)).sqrt();
            let steps = (length / STEP).ceil() as usize;
            let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(game), None, SIZE);
            let views = straight_path(from, to, steps, fov_y, SIZE);
            let pops = path_pops(scene, &views, 0.5);
            let mut unexpected = Vec::new();
            let mut kinds = std::collections::BTreeMap::<String, usize>::new();
            for &(index, step, before, after) in &pops {
                let instance = &scene.instances[index as usize];
                let band = fade_band(&instance.fade, &views[step]);
                *kinds.entry(format!("{:?}", instance.tags)).or_default() += 1;
                if band.is_some_and(|band| band >= 4.0 * STEP) {
                    unexpected.push((index, step, before, after, band));
                }
            }
            println!("{scenario}: {steps} steps of {STEP} wu at fov_y {:.1}°: {} pops ({} where the rule has a band) by tags {kinds:?}", fov_y.to_degrees(), pops.len(), unexpected.len());
            for pop in unexpected.iter().take(10) {
                println!("  unexpected: {pop:?}");
            }
            assert!(unexpected.is_empty(), "{scenario}: {} pops inside a fade band", unexpected.len());
        }
    }

    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x != y).count()
    }

    /// With the Halo 4 kit and a GPU: from cameras framing `ca_gore_valley`'s
    /// decorator blocks, the decorators change the picture (stages 5 and 12
    /// against neither). The control: stage 5 with nothing visible and stage
    /// 12 kept must equal neither (stage 12 composites only what mode 9
    /// stamped).
    #[test]
    fn gore_valley_decorators_change_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_stages::StageView;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_decorators_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_gore_valley: {:?}", halo4.stats);
        let scene = &loaded.scene.scene;
        let blocks: Vec<[f32; 3]> = scene
            .instances
            .iter()
            .filter(|i| i.tags.intersects(DrawableTags::DECORATOR))
            .map(|i| {
                let b = scene.meshes[i.mesh.0 as usize].desc.bounds;
                std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0)
            })
            .collect();
        assert!(!blocks.is_empty(), "no decorator block in the scene");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        // Stage 12 also moves what the instance imposters stamped (mode 9)
        // into the light, and gore valley has imposters: every shot drops
        // their stage, so the composite carries the decorators' stamps alone.
        let with = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| s.name != "instance imposters");
        let neither = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| s.name != "decorators" && s.name != "single-pass composite" && s.name != "instance imposters" && s.name != "object imposters");
        let empty = |frame: &mut FrameDesc, view: &blam_sim::render::render_view::View| {
            frame.stages.retain(|s| s.name != "instance imposters" && s.name != "object imposters");
            for stage in frame.stages.iter_mut().filter(|s| s.name == "decorators") {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let mut best = 0;
        let step = (blocks.len() / 6).max(1);
        for place in blocks.iter().step_by(step).take(6) {
            // 1280×720: the game's fov scale divides its 1920×1080 by the
            // window in whole numbers, so a small window shortens every LOD.
            const SIZE: [u32; 2] = [1280, 720];
            let camera = FlyingCamera { position: engine_point([place[0] - 3.0, place[1], place[2] + 1.0]), yaw: 0.0, pitch: -0.32, fov_y: 1.2, speed: 1.0 };
            let shown = level_shot(&loaded, camera, &with, &all, &mut caches, SIZE);
            // The shot set this camera's view: the frame now holds its stages.
            let imposter_stages = {
                let mut frame = loaded.scene.frame(blam_render::render::render_debug_structure::DebugColour::Game);
                let before = frame.stages.len();
                with(&mut frame, &camera.view(SIZE));
                before - frame.stages.len()
            };
            let without = level_shot(&loaded, camera, &neither, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&shown, &without), differing(&control, &without));
            println!("  at {place:?}: decorators change {changed} px; the empty control {agreed} px ({imposter_stages} imposter stages dropped)");
            assert!(agreed <= 4, "stage 12 drew where stage 5 stamped nothing ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw the decorators change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU: `ca_warhouse`'s `structure_meta` light
    /// cones change the picture from a camera framing one (the cone
    /// instance kept against dropped alone). The control: the camera turned
    /// round, that cone behind it, must see no change.
    /// With the Halo 4 kit and a GPU: z11_valhalla's base light cone
    /// (`structure_meta` cone 5, `mp_lightcone_default_simple_wide` at
    /// 172.25, 93.33, 8.60) seen from the user's two cameras (f15 shots 339
    /// and 340) is one quad: `RenderCallback` draws a two-triangle fan
    /// (M `0x1408C99F0`, type 4). Its contribution (the frame with it less
    /// the frame without) is sampled at quad points mirrored about its axis,
    /// (−0.125, 0.5) and (0.125, 0.5): the old strip reading left the first
    /// bare (the whole left half at y 0.5) and drew the second twice (the
    /// "X"); the fan covers each once, so they agree. The control: a point
    /// past the quad's side, (−0.75, 0.5), takes nothing.
    ///
    /// Aim: the cameras stand 5 wu out from the cone's axis at the samples'
    /// height (the quad square-on, no angle fade), at bearings 42° (the
    /// user's first) and 25° from +x, where the wall behind both samples is
    /// the same dark recess (at 8°, a lit doorway behind the right sample
    /// split them 24.7 against 7.9; past 55° a pillar hides the left). The user's own cameras were under 3 wu away and below the
    /// cone, so perspective and the wall behind split the sides; and at
    /// x ±0.25 the cone's texture is a dim wing (26 of 255 at its middle
    /// row, against 109 on the axis), which added about 1 to the picture.
    #[test]
    fn valhalla_base_light_cone_is_one_quad() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::render::render_light_cones_halo4::LIGHT_CONE_PICK_KIND;
        use blam_render::harness::device;
        use blam_render::render::render_picking::Picked;
        const SIZE: [u32; 2] = [820, 520];
        const CONE: [f32; 3] = [172.24646, 93.32737, 8.601129];
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_base_light_cone_is_one_quad") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let scene = &loaded.scene.scene;
        let cone = (0..scene.instances.len() as u32)
            .filter(|&i| matches!(scene.instances[i as usize].pick.decode(), Picked::Other(kind, _) if kind == LIGHT_CONE_PICK_KIND))
            .min_by(|&a, &b| {
                let d = |i: u32| {
                    let bounds = scene.meshes[scene.instances[i as usize].mesh.0 as usize].desc.bounds;
                    (0..3).map(|k| ((bounds.min[k] + bounds.max[k]) / 2.0 - CONE[k]).powi(2)).sum::<f32>()
                };
                d(a).total_cmp(&d(b))
            })
            .expect("z11_valhalla places light cones");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let none = |_: &mut FrameDesc, _: &blam_sim::render::render_view::View| {};
        let all = |_: u32| true;
        let without = |i: u32| i != cone;
        // The cone points down (its quaternion turns forward to −z), 3 wide
        // and 2.5 long (`size` = smet width, length).
        let (direction, size) = ([0.0f32, 0.0, -1.0], [3.0f32, 2.5]);
        // At the samples' height (the cone's top less half its length).
        let target = [CONE[0], CONE[1], CONE[2] - 0.5 * size[1]];
        for eye in [[175.973, 96.661, target[2]], [176.778, 95.440, target[2]]] {
            let camera = camera_at(eye, target);
            let view = camera.view(SIZE);
            let with = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
            let bare = level_shot(&loaded, camera, &none, &without, &mut caches, SIZE);
            // The vertex shader's place for quad point (x, y): the cone's
            // left square to its axis and the view (`light_cone.fxh`).
            let to_cone: [f32; 3] = std::array::from_fn(|k| CONE[k] - eye[k]);
            let n = (to_cone.iter().map(|v| v * v).sum::<f32>()).sqrt();
            let v = to_cone.map(|c| c / n);
            let left = [direction[1] * v[2] - direction[2] * v[1], direction[2] * v[0] - direction[0] * v[2], direction[0] * v[1] - direction[1] * v[0]];
            let l = (left.iter().map(|c| c * c).sum::<f32>()).sqrt();
            let left = left.map(|c| c / l);
            let added = |x: f32, y: f32| -> Option<f32> {
                let p: [f32; 3] = std::array::from_fn(|k| CONE[k] + x * size[0] * left[k] + y * size[1] * direction[k]);
                let c = view.clip(p);
                if c[3] <= 0.0 {
                    return None;
                }
                // The shot's rows are the target's: the view's top on the last row.
                let (px, py) = (((c[0] / c[3] + 1.0) / 2.0 * SIZE[0] as f32) as i64, ((1.0 + c[1] / c[3]) / 2.0 * SIZE[1] as f32) as i64);
                let mut sum = 0.0;
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        let (x, y) = (px + dx, py + dy);
                        if x < 0 || y < 0 || x >= SIZE[0] as i64 || y >= SIZE[1] as i64 {
                            return None;
                        }
                        let at = ((y as usize) * SIZE[0] as usize + x as usize) * 4;
                        sum += (0..3).map(|k| with[at + k] as f32 - bare[at + k] as f32).sum::<f32>() / 3.0;
                    }
                }
                Some(sum / 25.0)
            };
            let (l, r, out) = (added(-0.125, 0.5), added(0.125, 0.5), added(-0.75, 0.5));
            println!("camera {eye:?}: added left {l:?}, right {r:?}, past the side {out:?}; {} px differ", differing(&with, &bare));
            let (Some(l), Some(r), Some(out)) = (l, r, out) else { panic!("a sample point is off the picture") };
            assert!(l > 2.0 && r > 2.0, "both sides of the axis take the cone (left {l}, right {r})");
            assert!((l - r).abs() <= 0.35 * l.max(r), "the sides agree: one coverage each (left {l}, right {r})");
            assert!(out.abs() < 1.0, "the control: past the quad's side nothing is added ({out})");
        }
    }

    #[test]
    fn warhouse_light_cones_change_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::render::render_light_cones_halo4::LIGHT_CONE_PICK_KIND;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_picking::Picked;
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_light_cones_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_warhouse: {:?}", halo4.stats);
        for note in halo4.notes.iter().filter(|n| n.contains("light cone")).take(10) {
            println!("NOTE {note}");
        }
        let scene = &loaded.scene.scene;
        let is_cone = |i: u32| matches!(scene.instances[i as usize].pick.decode(), Picked::Other(kind, _) if kind == LIGHT_CONE_PICK_KIND);
        let cones: Vec<(u32, [f32; 3])> = (0..scene.instances.len() as u32)
            .filter(|i| is_cone(*i))
            .map(|i| {
                let b = scene.meshes[scene.instances[i as usize].mesh.0 as usize].desc.bounds;
                (i, std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0))
            })
            .collect();
        assert!(halo4.stats.light_cones > 0 && !cones.is_empty(), "no light cone placed in ca_warhouse");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let none = |_: &mut FrameDesc, _: &blam_sim::render::render_view::View| {};
        let all = |_: u32| true;
        let mut best = 0;
        let step = (cones.len() / 6).max(1);
        // Each framed cone against the frame without it alone (others may
        // stand anywhere, the turned camera's view included).
        for (target, place) in cones.iter().step_by(step).take(6) {
            let no_cones = |i: u32| i != *target;
            for (offset, yaw) in [([-5.0, 0.0], 0.0f32), ([0.0, -5.0], std::f32::consts::FRAC_PI_2)] {
                let position = engine_point([place[0] + offset[0], place[1] + offset[1], place[2]]);
                let camera = FlyingCamera { position, yaw, pitch: 0.0, fov_y: 1.2, speed: 1.0 };
                const SIZE: [u32; 2] = [640, 360];
                let changed = differing(&level_shot(&loaded, camera, &none, &all, &mut caches, SIZE), &level_shot(&loaded, camera, &none, &no_cones, &mut caches, SIZE));
                let behind = FlyingCamera { yaw: yaw + std::f32::consts::PI, ..camera };
                let control = differing(&level_shot(&loaded, behind, &none, &all, &mut caches, SIZE), &level_shot(&loaded, behind, &none, &no_cones, &mut caches, SIZE));
                println!("  cone {target} at {place:?} from {offset:?}: changes {changed} px; turned round {control} px");
                assert!(control <= 4, "a cone behind the camera changed the picture ({control} px)");
                best = best.max(changed);
            }
        }
        assert!(best >= 100, "no camera saw a light cone change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU: `ca_warhouse`'s screen-space spots
    /// project their gobos. From a camera just behind each gobo spot,
    /// looking down its axis, the picture with the gobo differs from the one
    /// with the gobo bound white (the light as it draws without one). The
    /// control: the camera turned round (the spot's pool out of view) sees
    /// no change from the same switch.
    #[test]
    fn warhouse_gobos_change_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        use std::sync::atomic::Ordering;
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_gobos_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_warhouse: {} lights, {} left out, {} gobos", halo4.stats.lights, halo4.stats.lights_left_out, halo4.stats.gobos);
        for note in halo4.notes.iter().filter(|n| n.starts_with("light ")).take(10) {
            println!("NOTE {note}");
        }
        assert!(!halo4.gobos.is_empty() && halo4.stats.gobos == halo4.gobos.len(), "ca_warhouse's six gobo spots drew no gobo");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let none = |_: &mut FrameDesc, _: &blam_sim::render::render_view::View| {};
        let all = |_: u32| true;
        const SIZE: [u32; 2] = [640, 360];
        let mut best = 0;
        for gobo in halo4.gobos.iter().take(6) {
            let (p, d) = (gobo.position, gobo.forward);
            let eye = [p[0] - d[0] * 0.5, p[1] - d[1] * 0.5, p[2] - d[2] * 0.5];
            let pitch = d[2].clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5);
            let camera = FlyingCamera { position: engine_point(eye), yaw: d[1].atan2(d[0]), pitch, fov_y: 1.2, speed: 1.0 };
            let turned = FlyingCamera { yaw: camera.yaw + std::f32::consts::PI, pitch: -pitch, ..camera };
            let mut pair = |camera: FlyingCamera| {
                gobo.shown.store(true, Ordering::Relaxed);
                let with = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
                gobo.shown.store(false, Ordering::Relaxed);
                let without = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
                gobo.shown.store(true, Ordering::Relaxed);
                differing(&with, &without)
            };
            let changed = pair(camera);
            let control = pair(turned);
            println!("  gobo spot at {p:?} facing {d:?}: changes {changed} px; turned round {control} px");
            assert!(control <= 4, "a gobo whose pool is out of view changed the picture ({control} px)");
            best = best.max(changed);
        }
        assert!(best >= 100, "no camera saw a gobo change the picture (best {best} px)");
    }



    /// With the Halo 4 kit: `ca_gore_valley` takes its exposure from its
    /// camera fx, per camera cluster (the shared exposure follows
    /// `set_frame_cluster`); the composite's curve is chosen from the tags.
    /// The control: dressed without an assembly it keeps the preview's stops
    /// and has no camera fx.
    #[test]
    fn gore_valley_exposes_by_its_camera_fx() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &provider);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = blam_render::render::render_structure::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly), &BaboonH4Host);
        let fx = part.camera_fx.as_ref().expect("an assembled level has its camera fx");
        println!(
            "ca_gore_valley camera fx: {} tags, {} palette entries, load stops {} (filmic {}), flares {} of {} sources",
            fx.in_use.tags.len(),
            fx.in_use.palette.len(),
            part.stats.exposure_stops_milli as f32 / 1000.0,
            part.stats.filmic,
            part.stats.flares,
            part.stats.flare_sources
        );
        assert!(!fx.in_use.tags.is_empty(), "no camera_fx_settings read (not even the globals default)");
        let mut seen = std::collections::BTreeSet::new();
        for (bsp, clusters) in &fx.clusters {
            for cluster in 0..clusters.len() as u16 {
                part.set_frame_cluster(Some((*bsp, cluster)));
                let wanted = fx.values(Some((*bsp, cluster))).stops();
                assert_eq!(part.lighting.exposure.stops(), wanted, "the shared exposure follows the cluster");
                seen.insert((wanted * 1000.0).round() as i32);
            }
        }
        println!("  stops by cluster (×1000): {seen:?}");
        assert_eq!(part.flares.is_some(), part.frame.targets.len() > frame_targets().len(), "flare targets only with flares");
        let mut bare = blam_render::render::render_structure::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, None, &BaboonH4Host);
        assert!(control.camera_fx.is_none());
        assert_eq!(control.lighting.exposure.stops(), blam_sim::render::camera_fx_settings_halo4::H4_OBJECT_VIEW_STOPS);
    }

    /// With the Halo 4 kit: `z05_cliffside`'s instances whose `Lbsp` records
    /// name an `stli` light (9 records name instance 102, an Analytic light;
    /// `ca_blood_crash`'s records name only −1 or the sun's 0xFFFF) carry
    /// that analytic light into their draws. The control: the same level with
    /// H4-A's `stli` taken away resolves none.
    #[test]
    fn cliffside_instances_take_their_analytic_lights() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z05_cliffside/z05_cliffside.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&provider, "levels\\multi\\z05_cliffside\\z05_cliffside", None, &CreationOptions::default()).expect("z05_cliffside loads");
        let mut assembly = halo4_level_assembly(&level, &provider);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = blam_render::render::render_structure::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly), &BaboonH4Host);
        println!("z05_cliffside: {} instances with an analytic light; stli for {} BSPs", part.stats.analytic_lights, assembly.lighting_info.len());
        assert!(part.stats.analytic_lights > 0, "no instance resolved its analytic light");
        let lit = part.lighting.analytic.iter().position(Option::is_some).expect("one analytic instance");
        let instance = &scene.scene.instances[lit];
        let view = blam_sim::render::render_view::View::default();
        assert_eq!(part.lighting.global("ps_boolean_using_analytic_light", &view, Some(instance)), Some(blam_sim::render_methods::render_method_types::Gen3Value::Integer(1)));
        assembly.lighting_info.clear();
        let mut bare = blam_render::render::render_structure::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, Some(&assembly), &BaboonH4Host);
        assert_eq!(control.stats.analytic_lights, 0, "the control: no stli, no analytic light");
    }

    /// With the Halo 4 kit: `ca_gore_valley`'s bloom is read from its camera
    /// fx (some bloom: a highlight, inherent or self-illumination share and
    /// an intensity), and its frame runs the chain after the transparents
    /// and before the composite, which reads its result. A palette entry
    /// with bit 3 replaces the inherent bloom and intensity; the control,
    /// the same entry without the bit, keeps the tags'.
    #[test]
    fn gore_valley_reads_its_bloom() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly::CameraFxPaletteEntry;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &provider);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = blam_render::render::render_structure::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly), &BaboonH4Host);
        let bloom = part.bloom.as_ref().expect("an assembled level blooms");
        let (load, _) = &bloom.chains[0];
        println!("ca_gore_valley bloom: {load:?}; {} chains", bloom.chains.len());
        assert!(load.intensity > 0.0 && (load.highlight > 0.0 || load.inherent > 0.0 || load.self_illum > 0.0), "no bloom read: {load:?}");
        let names: Vec<&str> = part.frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
        assert!(at("transparents") < at("halo4 bloom downsample") && at("halo4 bloom small down") < at("composite"));
        // The bloom's seven surfaces from its base (the patchy fog, shafts,
        // water copy and shadow targets follow them).
        let base = bloom.base as usize;
        let named = |targets: &[blam_render::render::render_stages::TargetDesc]| targets.iter().map(|t| t.name).collect::<Vec<_>>();
        assert!(part.frame.targets.len() >= base + 7, "{} targets, bloom base {base}", part.frame.targets.len());
        assert_eq!(named(&part.frame.targets[base..base + 7]), named(&bloom_targets()));
        assert!(part.frame.target_size(bloom.base + 2, [1280, 720]).is_some_and(|s| s == [320, 180]));
        let tag_source = source.tag_source();
        let reader = TagReader::new(&tag_source);
        let mut fx = part.camera_fx.clone().expect("camera fx");
        let entry = CameraFxPaletteEntry { override_inherent_bloom: true, inherent_bloom: 0.625, bloom_intensity: 0.375, ..CameraFxPaletteEntry::default() };
        fx.in_use.palette.push(entry.clone());
        let overridden = halo4_bloom_settings(&reader, &fx, Some(fx.in_use.palette.len() - 1));
        assert_eq!((overridden.inherent, overridden.intensity), (0.625, 0.375));
        assert_eq!(overridden.highlight, load.highlight, "the highlight is not overridden");
        let last = fx.in_use.palette.len() - 1;
        fx.in_use.palette[last] = CameraFxPaletteEntry { override_inherent_bloom: false, ..entry };
        let kept = halo4_bloom_settings(&reader, &fx, Some(last));
        assert_eq!((kept.inherent, kept.intensity), (load.inherent, load.intensity), "the control: no bit 3, the tags' bloom");
    }

    /// With the Halo 4 kit and a GPU: `ca_gore_valley`'s bloom changes the
    /// picture (its chain against the chain of [`H4BloomSettings::NONE`])
    /// from some camera. The control: the `NONE` chain against no chain at
    /// all, its result cleared to black, must agree (≤ 4 px): the
    /// composite adds the chain's result and nothing else.
    #[test]
    fn gore_valley_bloom_changes_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::render::screen_postprocess_halo4::{BloomIntensity, H4BloomLayer};
        use blam_render::harness::device;
        use blam_render::render::render_stages::ClearValues;
        use blam_render::render::render_stages::StageKind;
        use blam_render::render::render_stages::TargetSet;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_bloom_changes_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let bloom = halo4.bloom.as_ref().expect("the level blooms");
        println!("ca_gore_valley: {:?}", halo4.stats);
        let none = H4BloomLayer::for_level(bloom.base, H4BloomSettings::NONE, &[], &BloomIntensity::Alpha);
        let result = bloom_result(bloom.base);
        let dark = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| {
            let chain = none.chain(None);
            swap_bloom(&mut frame.stages, chain);
            frame.shaders.extend(chain.shaders.iter().cloned());
        };
        let cleared = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| {
            frame.stages.retain(|s| !is_bloom_stage(s.name));
            let at = frame.stages.iter().position(|s| s.name == "composite").unwrap_or(frame.stages.len());
            frame.stages.insert(
                at,
                blam_render::render::render_stages::StageDesc {
                    name: "bloom cleared",
                    kind: StageKind::Clear,
                    targets: TargetSet { color: vec![result], depth: None, inputs: Vec::new() },
                    clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
                    ..Default::default()
                },
            );
        };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let start = blam_render::render::render_structure::starting_camera(&loaded.scene.scene);
        let mut best = 0;
        for (k, yaw) in [0.0f32, 1.6, 3.2, 4.8].into_iter().enumerate() {
            const SIZE: [u32; 2] = [640, 360];
            let camera = FlyingCamera { yaw: start.yaw + yaw, ..start };
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let without = level_shot(&loaded, camera, &dark, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &cleared, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &without), differing(&without, &control));
            println!("  view {k}: bloom changes {changed} px; the dark chain against none {agreed} px");
            assert!(agreed <= 4, "the composite adds more than the chain's result ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw the bloom change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU (F18, the user's black rocks and trees
    /// on `z11_valhalla`): every per-vertex lit instance's lit pass reads its
    /// vertex's probe, `static_per_vertex_vs`'s `s_vmf_sample_data` out
    /// `TEXCOORD6` (`float4 coefficients[4]`: `TEXCOORD6`..`9`) and
    /// `static_per_vertex_ao`'s `s_vmf_ao_sample_data` (`TEXCOORD6`), written
    /// by its vertex stage; and every lightmap texture a level lit pass reads
    /// that some BSP's Lbsp names binds its bitmap, never a placeholder. Before,
    /// the struct's members wired to nothing and the pixel stage read zeros:
    /// 392 instances black. The control: the per-pixel instances' passes read
    /// no `TEXCOORD6` (the check can tell them apart).
    #[test]
    fn valhalla_per_vertex_passes_read_their_probe() {
        use blam_render::render::views::render_player_view_halo4::STATIC_LIGHTING;
        use blam_render::render_methods::render_method_submit::DrawContext;
        use blam_render::render::render::vertex_kind;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_per_vertex_passes_read_their_probe") else { return };
        let scene = &loaded.scene.scene;
        let view = blam_sim::camera::flying_camera::FlyingCamera::default().view([64, 64]);
        // The lightmap textures some BSP's Lbsp names (`z11_valhalla`'s has
        // no hybrid overlay or refinement: `Disable Hybrid Refinement`); a
        // slot no BSP names binds the stand-in, as the game binds its
        // default for a NONE reference.
        let named: Vec<&str> = LIGHTMAP_TEXTURE_NAMES
            .iter()
            .enumerate()
            .filter(|(slot, _)| {
                loaded.level.bsps.iter().any(|bsp| {
                    let lighting = halo4_bsp_lighting(bsp.index, &bsp.structure, bsp.lightmap.as_ref(), &Halo4BspEntryLighting::default());
                    lighting.textures.get(*slot).is_some_and(|reference| !reference.path.is_empty())
                })
            })
            .map(|(_, (name, _))| *name)
            .collect();
        println!("z11_valhalla names lightmap textures {named:?}");
        let (mut per_vertex, mut per_pixel, mut per_pixel_reading, mut lightmap_bindings) = (0, 0, 0, 0);
        let mut failures = Vec::new();
        for (index, instance) in scene.instances.iter().enumerate() {
            let vertex_lit = matches!(instance.lighting, InstanceLighting::PerVertex { .. });
            let pixel_lit = matches!(instance.lighting, InstanceLighting::PerPixel { .. });
            if !vertex_lit && !pixel_lit {
                continue;
            }
            for (p, part) in scene.meshes[instance.mesh.0 as usize].desc.parts.iter().enumerate() {
                let passes = &scene.materials[part.material.0 as usize].passes;
                let Some(pass) = passes.pass(STATIC_LIGHTING, vertex_kind(instance.tags)) else { continue };
                let Some(interface) = pass.interface.as_ref() else { continue };
                let reads = interface.varyings.iter().any(|varying| varying.semantic == "TEXCOORD6");
                if vertex_lit {
                    per_vertex += 1;
                    if !reads {
                        failures.push(format!("instance {index} part {p}: its per-vertex lit pass reads no TEXCOORD6 ({:?})", interface.varyings.iter().map(|v| &v.semantic).collect::<Vec<_>>()));
                    }
                } else {
                    per_pixel += 1;
                    per_pixel_reading += usize::from(reads);
                }
                let instances = [index as u32];
                let draw = DrawContext { stage: "static lighting", view: &view, scene, instance: index as u32, instances: &instances, mesh: instance.mesh, part: p as u32, pass: &pass };
                let bound = passes.draw_textures(STATIC_LIGHTING, &draw);
                let mut bindings: Vec<_> = interface.textures.iter().collect();
                bindings.sort_by_key(|binding| binding.binding);
                for (binding, texture) in bindings.iter().zip(&bound) {
                    let engine = binding.name.strip_suffix("_texture").unwrap_or(&binding.name);
                    if !named.contains(&engine) {
                        continue;
                    }
                    lightmap_bindings += 1;
                    if texture.key.tag.starts_with("<halo3 solid") {
                        failures.push(format!("instance {index} part {p}: {} binds the placeholder {:?}", binding.name, texture.key));
                    }
                }
            }
        }
        println!("z11_valhalla: {per_vertex} per-vertex lit parts, {per_pixel} per-pixel ({per_pixel_reading} reading TEXCOORD6), {lightmap_bindings} bindings of named lightmap textures");
        for failure in failures.iter().take(12) {
            println!("FAIL {failure}");
        }
        assert!(per_vertex > 0 && per_pixel > 0, "z11_valhalla lights instances both ways");
        assert!(failures.is_empty(), "{} failures", failures.len());
        assert_eq!(per_pixel_reading, 0, "the control: a per-pixel pass reads no vertex probe");
        assert!(lightmap_bindings > 0);
    }

    /// With the Halo 4 kit: `z11_valhalla` dresses its river as stage 14
    /// (parts placed, the copy, colour and depth stages before the
    /// transparents, one more frame target); `ca_warhouse`, with no water,
    /// gets none of it (the control).
    #[test]
    fn valhalla_dresses_its_water() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z11_valhalla/z11_valhalla.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags.clone(), game: GameId::Halo4, definitions_root: definitions_root.clone(), kit_root: None };
        let dress = |scenario: &str| {
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("loads");
            let assembly = halo4_level_assembly(&level, &provider);
            let mut scene = blam_render::render::render_structure::build_level_scene(&level);
            dress_halo4(&level, &mut scene, &source, Some(&assembly), &BaboonH4Host)
        };
        let part = dress("levels\\multi\\z11_valhalla\\z11_valhalla");
        println!("z11_valhalla water: {} parts, {} triangles, {} left out", part.stats.water_parts, part.stats.water_triangles, part.stats.water_left_out);
        for note in part.notes.iter().filter(|n| n.contains("water")).take(10) {
            println!("NOTE {note}");
        }
        assert!(part.stats.water_parts > 0 && part.water.is_some(), "z11_valhalla's river did not place");
        let names: Vec<&str> = part.frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
        assert!(at("static lighting") < at("halo4 water scene copy") && at("halo4 water scene copy") < at("halo4 water") && at("halo4 water") < at("halo4 water depth") && at("halo4 water depth") < at("transparents"));
        let copy = part.water.as_ref().map(|w| w.scene_copy());
        assert_eq!(copy, part.frame.target_named("water_scene_copy"));
        let control = dress("levels\\multi\\ca_warhouse\\ca_warhouse");
        assert!(control.water.is_none() && !control.frame.stages.iter().any(|s| s.name.starts_with("halo4 water")), "the control: no water, no stage");
    }

    /// With the Halo 4 kit and a GPU: `z11_valhalla`'s river changes the
    /// picture (the frame with its water stages against the frame without
    /// them) from cameras above its parts. The control: the two water draws
    /// given an empty visible set, the copy kept, must equal the frame
    /// without water (≤ 4 px): the copy alone draws nothing.
    #[test]
    fn valhalla_water_changes_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_stages::StageKind;
        use blam_render::render::render_stages::StageView;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_water_changes_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("z11_valhalla: {:?}", halo4.stats);
        let water = halo4.water.as_ref().expect("z11_valhalla has water");
        let scene = &loaded.scene.scene;
        let places: Vec<[f32; 3]> = water
            .instances
            .iter()
            .map(|&i| {
                let b = scene.meshes[scene.instances[i as usize].mesh.0 as usize].desc.bounds;
                std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0)
            })
            .collect();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| !s.name.starts_with("halo4 water"));
        let empty = |frame: &mut FrameDesc, view: &blam_sim::render::render_view::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name.starts_with("halo4 water") && matches!(s.kind, StageKind::Draw)) {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let mut best = 0;
        let step = (places.len() / 6).max(1);
        for place in places.iter().step_by(step).take(6) {
            const SIZE: [u32; 2] = [640, 360];
            let camera = FlyingCamera { position: engine_point([place[0] - 6.0, place[1], place[2] + 4.0]), yaw: 0.0, pitch: -0.5, fov_y: 1.2, speed: 1.0 };
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let dry = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &dry), differing(&control, &dry));
            println!("  at {place:?}: water changes {changed} px; the empty control {agreed} px");
            assert!(agreed <= 4, "the water stages drew with nothing visible ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw the water change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-2129 cameras on
    /// `z11_valhalla` (314 and 317), the boulders in the cliff's shadow
    /// (`static_per_vertex_ao` instances whose baked sun scalar is 0 at
    /// every vertex) are about as bright as the shadowed surfaces around
    /// them. A boulder's pixels are those its draw changes (the frame with
    /// and without it); its neighbours are the per-pixel lit rocks' pixels
    /// (those hiding every per-pixel lit instance changes) in its box grown
    /// by half, all of them. The median boulder pixel must stay within 3×
    /// the median neighbour. (Only the darker half, at 317 the box of
    /// boulder 558, cut by the frame's edge, kept just the cliff faces
    /// turned from the sky: 3.21×, though 558 matches boulder 660 in the
    /// same shade, and build 01:26's control read 33×.) The control
    /// rebuilds both halves of the old glow, which must pass 6×: the cleared
    /// probe's SH (row 7 `w` 1: the vMF lobes' diffuse on) as before
    /// `probe_sh_constants`, and the per-vertex AO bitmap (a 2D image bound
    /// as an array) loaded white, sun 1, as `BitmapSource` answered it before
    /// the one-layer array (into its own caches, so the fixed run's texture
    /// is not reused). With the SH alone, build 00:40 measured boulder 599
    /// at only 4.94×.
    #[test]
    fn valhalla_shadowed_boulders_match_their_neighbours() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::render::views::render_player_view::bitmap_control::set_white_2d_as_array;
        use blam_render::render::views::render_player_view_halo4::control::clear_probe_sh;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_instance::InstanceLighting;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_shadowed_boulders_match_their_neighbours") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        // The control's own caches: its textures load only while the old
        // white AO is on (no decode workers: they load on this thread).
        let mut control_caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        const SIZE: [u32; 2] = [738, 473];
        let luminance = |t: &[f32; 4]| 0.2126 * t[0] + 0.7152 * t[1] + 0.0722 * t[2];
        let median = |mut v: Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v.get(v.len() / 2).copied().unwrap_or(0.0)
        };
        // (shot, eye, yaw, pitch, the boulders' scene instances: picked at
        // the shot's glowing boulders).
        #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
        let cameras: [(&str, [f32; 3], f32, f32, [u32; 2]); 2] =
            [("314", [166.97, 79.71, 6.42], -0.3754, 0.1074, [910, 599]), ("317", [137.74, 73.58, 6.64], 0.4565, -0.5401, [558, 660])];
        let scene = &loaded.scene.scene;
        for (shot, eye, yaw, pitch, boulders) in cameras {
            let camera = blam_sim::camera::flying_camera::FlyingCamera { position: engine_point(eye), yaw, pitch, ..loaded.start_camera() };
            for boulder in boulders {
                assert!(matches!(scene.instances[boulder as usize].lighting, InstanceLighting::PerVertex { .. }), "{shot}: instance {boulder} is not the per-vertex boulder");
                let ratio = |caches: &mut ResourceCaches| -> (f32, usize) {
                    let with = level_hdr_kept(&loaded, camera, &|_| true, caches, SIZE);
                    let without = level_hdr_kept(&loaded, camera, &|i| i != boulder, caches, SIZE);
                    let width = SIZE[0] as usize;
                    let covered: Vec<usize> = (0..with.len()).filter(|&k| (luminance(&with[k]) - luminance(&without[k])).abs() > 1e-5).collect();
                    let (mut lo, mut hi) = ([usize::MAX; 2], [0usize; 2]);
                    for &k in &covered {
                        let (x, y) = (k % width, k / width);
                        lo = [lo[0].min(x), lo[1].min(y)];
                        hi = [hi[0].max(x), hi[1].max(y)];
                    }
                    let grow = [(hi[0].saturating_sub(lo[0])) / 2, (hi[1].saturating_sub(lo[1])) / 2];
                    let (x0, y0) = (lo[0].saturating_sub(grow[0]), lo[1].saturating_sub(grow[1]));
                    let (x1, y1) = ((hi[0] + grow[0]).min(width - 1), (hi[1] + grow[1]).min(SIZE[1] as usize - 1));
                    let inside: std::collections::HashSet<usize> = covered.iter().copied().collect();
                    // The per-pixel lit rocks' pixels: those the frame
                    // changes when every per-pixel lit instance is hidden.
                    let rockless = level_hdr_kept(&loaded, camera, &|i| !matches!(scene.instances[i as usize].lighting, InstanceLighting::PerPixel { .. }), caches, SIZE);
                    let mut around: Vec<f32> = Vec::new();
                    for y in y0..=y1 {
                        for x in x0..=x1 {
                            let k = y * width + x;
                            if !inside.contains(&k) && (luminance(&with[k]) - luminance(&rockless[k])).abs() > 1e-5 {
                                around.push(luminance(&with[k]));
                            }
                        }
                    }
                    let own = median(covered.iter().map(|&k| luminance(&with[k])).collect());
                    let shadowed = median(around).max(1e-6);
                    (own / shadowed, covered.len())
                };
                let (fixed, pixels) = ratio(&mut caches);
                clear_probe_sh(true);
                set_white_2d_as_array(true);
                let (control, _) = ratio(&mut control_caches);
                set_white_2d_as_array(false);
                clear_probe_sh(false);
                println!("{shot}: boulder {boulder} ({pixels} px) at {fixed:.2}× its shadowed neighbours; the control {control:.2}×");
                assert!(pixels >= 200, "{shot}: boulder {boulder} covers only {pixels} px: not the user's view of it");
                assert!(fixed <= 3.0, "{shot}: boulder {boulder} glows at {fixed:.2}× its shadowed neighbours");
                assert!(control >= 6.0, "{shot}: the control's boulder {boulder} is only {control:.2}×: the test cannot see the glow");
            }
        }
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-2129 cameras on
    /// `z11_valhalla` (313: the ground's crack decal `cracks_tough_valhalla`;
    /// 315 and 316: the cliff's `bandage_mesa_grass2`, both
    /// `decals\base_alpha_normal`): the pixels the decal stage changes stay
    /// finite and lit, not black. A decal pixel is black when its HDR
    /// luminance falls under a tenth of the same pixel without the decal
    /// stage; at most 1 in 20 may be. The control: the decal block's model
    /// world matrix left zero, as before `DECAL_MODEL_WORLD` (the normal NaN,
    /// stored 0 by the `Rgb10a2Unorm` normal target), must fail that by at
    /// least twice the bound (1 in 10 black).
    #[test]
    fn valhalla_decals_stay_lit_at_the_users_cameras() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::effects::decals_halo4::control::zero_model_world;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_decals_stay_lit_at_the_users_cameras") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        const SIZE: [u32; 2] = [738, 473];
        let luminance = |t: &[f32; 4]| 0.2126 * t[0] + 0.7152 * t[1] + 0.0722 * t[2];
        let without = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| s.name != "decals");
        // (shot, eye, yaw, pitch): yaw and pitch aim at the status bar's
        // pointer.
        let cameras: [(&str, [f32; 3], f32, f32); 3] =
            [("313", [166.18, 80.01, 5.91], -2.6195, -0.5537), ("315", [147.92, 70.04, 4.78], -2.5179, 0.9190), ("316", [149.04, 68.63, 5.30], -2.3360, 0.4032)];
        for (shot, eye, yaw, pitch) in cameras {
            let camera = blam_sim::camera::flying_camera::FlyingCamera { position: engine_point(eye), yaw, pitch, ..loaded.start_camera() };
            let bare = level_hdr(&loaded, camera, &without, &mut caches, SIZE);
            let lit = level_hdr(&loaded, camera, &|_, _| {}, &mut caches, SIZE);
            zero_model_world(true);
            let control = level_hdr(&loaded, camera, &|_, _| {}, &mut caches, SIZE);
            zero_model_world(false);
            let count = |hdr: &[[f32; 4]]| {
                let (mut covered, mut black, mut unfinite) = (0usize, 0usize, 0usize);
                for (with, bare) in hdr.iter().zip(&bare) {
                    if with[..3].iter().any(|v| !v.is_finite()) {
                        unfinite += 1;
                        continue;
                    }
                    let (a, b) = (luminance(with), luminance(bare));
                    if (a - b).abs() <= 1e-4 {
                        continue;
                    }
                    covered += 1;
                    black += usize::from(a < 0.1 * b);
                }
                (covered, black, unfinite)
            };
            let (covered, black, unfinite) = count(&lit);
            let (control_covered, control_black, _) = count(&control);
            println!("{shot}: the decals change {covered} px, {black} black, {unfinite} not finite; the control changes {control_covered} px, {control_black} black");
            assert!(covered >= 200, "{shot}: the decal stage changed only {covered} px: not the user's view of a decal");
            assert_eq!(unfinite, 0, "{shot}: non-finite pixels");
            assert!(black * 20 <= covered, "{shot}: {black} of {covered} decal pixels black");
            // The control fails the same requirement (at most 1 in 20
            // black) by at least twice its bound.
            assert!(control_black * 10 >= control_covered, "{shot}: the control blackens only {control_black} of {control_covered}: the test cannot see the defect");
        }
    }

    /// With the Halo 4 kit and a GPU: `ca_warhouse`'s decals change the
    /// picture from cameras facing a decal (both decal stages against
    /// neither). The control: the stages kept with an empty visible set
    /// must agree with neither (≤ 4 px).
    #[test]
    fn warhouse_decals_change_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_sim::render::render_view::View;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_stages::TargetRef;
        use blam_tags::render_method::AlphaBlendMode;
        use blam_render::render::render_stages::ClearValues;
        use blam_render::render::render_stages::StageDesc;
        use blam_render::render::render_stages::StageKind;
        use blam_render::render::render_stages::StageView;
        use blam_render::render::render_stages::TargetSet;
        /// Both decal stages in `RenderDecals`' state for `blend`, but depth
        /// Always and no stencil (a diagnostic).
        fn override_decal_state(frame: &mut FrameDesc, blend: AlphaBlendMode) {
            use blam_render::effects::decals_halo4::h4_decal_state;
            use blam_render::rasterizer::rasterizer_states::CompareKey;
            use blam_render::rasterizer::rasterizer_states::StencilKey;
            for stage in frame.stages.iter_mut().filter(|s| s.name == "decals" || s.name == "decals post lighting") {
                let mut state = h4_decal_state(blend, stage.name == "decals post lighting");
                state.depth_compare = CompareKey::new(wgpu::CompareFunction::Always);
                state.stencil = StencilKey::NONE;
                stage.state_override = Some(state);
            }
        }
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_decals_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_warhouse: {:?}", halo4.stats);
        for note in halo4.notes.iter().filter(|n| n.contains("decal")).take(10) {
            println!("NOTE {note}");
        }
        let scene = &loaded.scene.scene;
        let decal_tags = DrawableTags::DECAL.union(DrawableTags::DECAL_LIT);
        // Each decal's scene instance, its centre and its first vertex's
        // normal (bytes 16..28).
        let decals: Vec<(u32, [f32; 3], [f32; 3])> = scene
            .instances
            .iter()
            .enumerate()
            .filter(|(_, i)| i.tags.intersects(decal_tags))
            .map(|(k, i)| {
                let desc = &scene.meshes[i.mesh.0 as usize].desc;
                let b = desc.bounds;
                let f = |at: usize| f32::from_le_bytes(desc.vertices[at..at + 4].try_into().unwrap());
                (k as u32, std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0), [f(16), f(20), f(24)])
            })
            .collect();
        assert!(halo4.stats.decals > 0 && !decals.is_empty(), "no decal placed in ca_warhouse");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let is_decal = |name: &str| name == "decals" || name == "decals post lighting";
        let neither = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| !is_decal(s.name));
        let empty = |frame: &mut FrameDesc, view: &blam_sim::render::render_view::View| {
            for stage in frame.stages.iter_mut().filter(|s| is_decal(s.name)) {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        // Diagnostic, not gated: the depth target cleared just before the
        // decal stage to a surface twice as far as the decal (`near / 5`
        // under the reversed infinite projection, the decal at `near / 2.5`).
        // A decal rasterized at its own depth passes the test against it; one
        // whose depth is 0, NaN or past 5 wu does not. Read against the same
        // clear with no decal stage: it tells an occluder from a decal drawn
        // at the wrong depth.
        let probe_depth = |frame: &mut FrameDesc, view: &View| {
            let depth = view.projection[3][2] / 5.0;
            if let Some(at) = frame.stages.iter().position(|s| s.name == "decals") {
                let clear = StageDesc {
                    name: "decal probe depth",
                    kind: StageKind::Clear,
                    targets: TargetSet { color: Vec::new(), depth: Some(TargetRef::Depth), inputs: Vec::new() },
                    clear: Some(ClearValues { color: None, depth: Some(depth), stencil: None }),
                    ..StageDesc::default()
                };
                frame.stages.insert(at, clear);
            }
        };
        let probe_without = |frame: &mut FrameDesc, view: &View| {
            probe_depth(frame, view);
            neither(frame, view);
        };
        // The same clear with the stencil cleared too: mode 10 skips bit 5
        // (a decorator's or imposter's stamp), which a depth clear keeps.
        let probe_both = |frame: &mut FrameDesc, view: &View| {
            probe_depth(frame, view);
            for stage in frame.stages.iter_mut().filter(|s| s.name == "decal probe depth") {
                if let Some(clear) = stage.clear.as_mut() {
                    clear.stencil = Some(0);
                }
            }
        };
        let probe_both_without = |frame: &mut FrameDesc, view: &View| {
            probe_both(frame, view);
            neither(frame, view);
        };
        // Both shots without the instance imposters (stage 5, mode 9 stamps
        // bit 5 and writes depth before the albedo), counting what they drew.
        let imposters_drawn = std::cell::Cell::new(0usize);
        let no_imposters = |frame: &mut FrameDesc, _: &View| {
            if let Some(stage) = frame.stages.iter().find(|s| s.name == "instance imposters") {
                imposters_drawn.set(stage.view.as_ref().and_then(|v| v.visible.as_ref()).map_or(0, |v| v.instances.len()));
            }
            frame.stages.retain(|s| s.name != "instance imposters");
        };
        let no_imposters_neither = |frame: &mut FrameDesc, view: &View| {
            no_imposters(frame, view);
            neither(frame, view);
        };
        // The frame cut after the decal stage: its depth and stencil are what
        // the decals were tested against (they write neither).
        let cut_after_decals = |frame: &mut FrameDesc, _: &View| {
            if let Some(at) = frame.stages.iter().position(|s| s.name == "decals") {
                frame.stages.truncate(at + 1);
            }
        };
        // Diagnostic: how the first framed decal is placed on the GPU. Its
        // vertex stage's placing lines as translated, its block's placing
        // members as the material writes them for the decal's camera, its
        // first triangle (world, from the mesh) against its centre, and the
        // first vertex through the written matrix read both ways (HLSL
        // `mul(v, M)` with M's floats as rows, and as columns) against the
        // CPU's clip position.
        {
            use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
            use blam_render::effects::decals_halo4::H4_DECAL_ALBEDO;
            use blam_render::render_methods::render_method_submit::DrawContext;
            use blam_render::render_methods::render_method_submit::VertexKind;
            const SIZE: [u32; 2] = [640, 360];
            let (index, centre, n) = decals[0];
            let instance = &scene.instances[index as usize];
            let desc = &scene.meshes[instance.mesh.0 as usize].desc;
            let stride = desc.layout.stride as usize;
            let corner = |v: usize| {
                let p = engine_mesh_position(&desc.vertices, stride, v);
                let f = |at: usize| desc.vertices.get(at..at + 4).map_or(f32::NAN, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                (p, f(v * stride + 12), [f(v * stride + 32), f(v * stride + 36)])
            };
            println!("    probe: decal {index} centre {centre:?}, {} vertices, stride {stride}; first triangle (position, w, uv): {:?}", desc.vertices.len() / stride.max(1), (0..3).map(&corner).collect::<Vec<_>>());
            let eye = [centre[0] + 2.5 * n[0], centre[1] + 2.5 * n[1], centre[2] + 2.5 * n[2]];
            let camera = FlyingCamera { position: engine_point(eye), yaw: (-n[1]).atan2(-n[0]), pitch: (-n[2]).clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5), fov_y: 1.2, speed: 1.0 };
            let view = camera.view(SIZE);
            let material = &scene.materials[desc.parts[0].material.0 as usize].passes;
            if let Some(pass) = material.pass(H4_DECAL_ALBEDO, VertexKind::World) {
                if let Some(stage) = material.stage(pass.vertex)
                    && let StageSource::Glsl { source, .. } = &stage.source
                {
                    let keys = ["gl_Position", "realOutPosition", "layout(location", "view_projection", "Lifetime", "vsNaN", "vs_time", "uniform", "main("];
                    for line in source.lines().filter(|l| keys.iter().any(|k| l.contains(k))) {
                        println!("    probe: decal VS | {}", line.trim());
                    }
                }
                if let Some(interface) = &pass.interface {
                    for a in &interface.attributes {
                        println!("    probe: decal VS attribute {} at location {} ({:?})", a.semantic, a.location, a.ty);
                    }
                }
                // The pixel stage's discards, outputs and texture reads
                // (`default_default_ps`: the texcoord clip, `outColor`).
                if let Some(stage) = pass.fragment.and_then(|id| material.stage(id))
                    && let StageSource::Glsl { source, .. } = &stage.source
                {
                    let keys = ["hlsl_clip", "discard", "o_target", "texture(", "texelFetch(", "layout(location", "color_map", "main("];
                    for line in source.lines().filter(|l| keys.iter().any(|k| l.contains(k))).take(60) {
                        println!("    probe: decal PS | {}", line.trim());
                    }
                }
                let instances = [index];
                let draw = DrawContext { stage: "decals", view: &view, scene, instance: index, instances: &instances, mesh: instance.mesh, part: 0, pass: &pass };
                if let Some(interface) = &pass.interface {
                    let mut bindings: Vec<_> = interface.textures.iter().collect();
                    bindings.sort_by_key(|binding| binding.binding);
                    let bound = material.draw_textures(H4_DECAL_ALBEDO, &draw);
                    for (k, binding) in bindings.iter().enumerate() {
                        println!("    probe: decal texture {} ({:?}, binding {}, slot {}) bound to {:?}", binding.name, binding.kind, binding.binding, binding.sampler_slot, bound.get(k).map(|t| &t.key));
                    }
                }
                let block = material.draw_uniforms(H4_DECAL_ALBEDO, &draw);
                let read = |at: usize, count: usize| -> Vec<f32> { (0..count).filter_map(|k| block.get(at + 4 * k..at + 4 * k + 4)).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect() };
                let mut matrix = Vec::new();
                if let Some(layout) = pass.interface.as_ref().and_then(|i| i.block.as_ref()) {
                    println!("    probe: decal block {} bytes, {} written", layout.size, block.len());
                    for m in layout.members.iter().filter(|m| ["view_projection", "Lifetime", "vsNaN", "vs_time", "compression"].iter().any(|k| m.name.contains(k))) {
                        let values = read(m.offset as usize, if m.name.contains("matrix") { 16 } else { 4 });
                        println!("    probe: decal block {} ({:?}, count {}, stride {}) at {}: {values:?}", m.name, m.ty, m.count, m.stride, m.offset);
                        if m.name == "vs_view_view_projection_matrix" {
                            matrix = values;
                        }
                    }
                }
                let vp = view.view_projection();
                println!("    probe: the view's view_projection (columns): {vp:?}");
                let (p, _, _) = corner(0);
                let v = [p[0], p[1], p[2], 1.0];
                if matrix.len() == 16 {
                    let rows: [f32; 4] = std::array::from_fn(|c| (0..4).map(|r| v[r] * matrix[r * 4 + c]).sum());
                    let columns: [f32; 4] = std::array::from_fn(|c| (0..4).map(|r| v[r] * matrix[c * 4 + r]).sum());
                    println!("    probe: first vertex mul(v, M) with M's floats as rows {rows:?}, as columns {columns:?}; the CPU clip {:?}", view.clip(p));
                }
            }
        }
        let mut best = 0;
        let step = (decals.len() / 6).max(1);
        for &(index, centre, n) in decals.iter().step_by(step).take(6) {
            const SIZE: [u32; 2] = [640, 360];
            let eye = [centre[0] + 2.5 * n[0], centre[1] + 2.5 * n[1], centre[2] + 2.5 * n[2]];
            let camera = FlyingCamera { position: engine_point(eye), yaw: (-n[1]).atan2(-n[0]), pitch: (-n[2]).clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5), fov_y: 1.2, speed: 1.0 };
            let (with, with_stats) = level_shot_with_stats(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let (without, without_stats) = level_shot_with_stats(&loaded, camera, &neither, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &without), differing(&control, &without));
            println!("  decal at {centre:?} facing {n:?}: changes {changed} px; the empty control {agreed} px");
            println!("    with: {}\n    without: {}", stats_line(&with_stats), stats_line(&without_stats));
            let probe_on = level_shot(&loaded, camera, &probe_depth, &all, &mut caches, SIZE);
            let probe_off = level_shot(&loaded, camera, &probe_without, &all, &mut caches, SIZE);
            println!("    probe: the decal stages over the depth cleared to a surface at 5 wu change {} px", differing(&probe_on, &probe_off));
            let both_on = level_shot(&loaded, camera, &probe_both, &all, &mut caches, SIZE);
            let both_off = level_shot(&loaded, camera, &probe_both_without, &all, &mut caches, SIZE);
            println!("    probe: the same with the stencil cleared too change {} px", differing(&both_on, &both_off));
            imposters_drawn.set(0);
            let bare_on = level_shot(&loaded, camera, &no_imposters, &all, &mut caches, SIZE);
            let bare_off = level_shot(&loaded, camera, &no_imposters_neither, &all, &mut caches, SIZE);
            println!(
                "    probe: without the instance imposter stage ({} imposters in it) the decals change {} px; the imposters change the frame by {} px",
                imposters_drawn.get(),
                differing(&bare_on, &bare_off),
                differing(&bare_on, &with)
            );
            // Diagnostic: what the decal stage tests this decal against, over
            // the pixels its vertices span (projected), against its own
            // depth at its centre (reversed: larger is nearer), and the
            // nearest other drawn triangle along the eye ray (CPU pick).
            let (depth, stencil, visible) = level_depth_stencil(&loaded, camera, &cut_after_decals, &mut caches, SIZE);
            let view = camera.view(SIZE);
            let pixel = |p: [f32; 3]| {
                let c = view.clip(p);
                (c[3] > 0.0).then_some(((c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (c[1] / c[3] + 1.0) * 0.5 * SIZE[1] as f32, c[2] / c[3]))
            };
            let own = pixel(centre).map_or(f32::NAN, |p| p.2);
            let desc = &scene.meshes[scene.instances[index as usize].mesh.0 as usize].desc;
            let stride = desc.layout.stride as usize;
            let corners: Vec<(f32, f32, f32)> = (0..desc.vertices.len() / stride.max(1)).filter_map(|v| pixel(engine_mesh_position(&desc.vertices, stride, v))).collect();
            let (mut total, mut stamped, mut nearer, mut blank) = (0usize, 0usize, 0usize, 0usize);
            let mut nearest = 0.0f32;
            if !corners.is_empty() {
                let x0 = corners.iter().map(|c| c.0).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let x1 = (corners.iter().map(|c| c.0).fold(f32::MIN, f32::max).ceil() as usize).min(SIZE[0] as usize);
                let y0 = corners.iter().map(|c| c.1).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let y1 = (corners.iter().map(|c| c.1).fold(f32::MIN, f32::max).ceil() as usize).min(SIZE[1] as usize);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let at = y * SIZE[0] as usize + x;
                        total += 1;
                        stamped += usize::from(stencil[at] & 0x20 != 0);
                        blank += usize::from(depth[at] <= 0.0);
                        nearer += usize::from(depth[at] > own * 1.0001);
                        nearest = nearest.max(depth[at]);
                    }
                }
            }
            println!(
                "    at the decal's {total} px: stencil bit 5 on {stamped}, scene depth nearer than the decal's centre ({own:.6}, {:.3} wu) on {nearer} (nearest {nearest:.6}, {:.3} wu), nothing drawn on {blank}",
                view.projection[3][2] / own,
                view.projection[3][2] / nearest.max(1e-12)
            );
            let eye = view.position;
            let to: [f32; 3] = std::array::from_fn(|k| centre[k] - eye[k]);
            let length = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt().max(1e-6);
            let direction = to.map(|v| v / length);
            let others: Vec<u32> = visible.iter().copied().filter(|&i| !scene.instances[i as usize].tags.intersects(decal_tags)).collect();
            let decal_hit = blam_render::render::render_picking::pick(&loaded.scene, &[index], eye, direction);
            let occluder = blam_render::render::render_picking::pick(&loaded.scene, &others, eye, direction);
            println!(
                "    eye ray: the decal at {:?} wu (in the visible set: {}); nearest other: {:?}",
                decal_hit.map(|h| h.distance),
                visible.contains(&index),
                occluder.map(|h| (h.instance, h.origin, scene.instances[h.instance as usize].tags, h.distance))
            );
            // Diagnostic: the surface under the decal, as static lighting
            // draws it: each part's lit pass (by the executor's vertex kind),
            // and whether its pixel stage reads the albedo target
            // (`SampleDeferredBuffers`' `ps_view_albedo`); a pass that does
            // not drops every albedo-call decal on it.
            if let Some(hit) = occluder {
                use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
                use blam_render::render::views::render_player_view_halo4::STATIC_LIGHTING;
                use blam_render::render_methods::render_method_submit::DrawContext;
                use blam_render::render::render::vertex_kind;
                let under = &scene.instances[hit.instance as usize];
                for (p, part) in scene.meshes[under.mesh.0 as usize].desc.parts.iter().enumerate() {
                    let passes = &scene.materials[part.material.0 as usize].passes;
                    let lit = passes.pass(STATIC_LIGHTING, vertex_kind(under.tags));
                    let reads = lit.as_ref().and_then(|pass| pass.fragment).and_then(|id| passes.stage(id)).map(|stage| match &stage.source {
                        StageSource::Glsl { source, .. } => source.contains("ps_view_albedo"),
                        _ => false,
                    });
                    println!("    probe: under the decal, instance {} part {p} ({:?}): a lit pass {}, its pixel stage reads ps_view_albedo: {reads:?}", hit.instance, part.kind, lit.is_some());
                }
                // Part 0's lit pass as the executor draws it: the instance's
                // lighting, each texture binding's key, and the block's
                // lighting members as the material writes them.
                if let Some(part) = scene.meshes[under.mesh.0 as usize].desc.parts.first()
                    && let Some(lit) = scene.materials[part.material.0 as usize].passes.pass(STATIC_LIGHTING, vertex_kind(under.tags))
                {
                    let passes = &scene.materials[part.material.0 as usize].passes;
                    println!("    probe: lit pass of instance {} part 0: lighting {:?}, pick {:?}, tags {:?}, cluster {:?}", hit.instance, under.lighting, under.pick, under.tags, under.cluster);
                    let instances = [hit.instance];
                    let draw = DrawContext { stage: "static lighting", view: &view, scene, instance: hit.instance, instances: &instances, mesh: under.mesh, part: 0, pass: &lit };
                    if let Some(interface) = &lit.interface {
                        let mut bindings: Vec<_> = interface.textures.iter().collect();
                        bindings.sort_by_key(|binding| binding.binding);
                        let bound = passes.draw_textures(STATIC_LIGHTING, &draw);
                        for (k, binding) in bindings.iter().enumerate() {
                            println!("    probe: lit texture {} ({:?}, slot {}) bound to {:?}", binding.name, binding.kind, binding.sampler_slot, bound.get(k).map(|t| &t.key));
                        }
                        let block = passes.draw_uniforms(STATIC_LIGHTING, &draw);
                        if let Some(layout) = &interface.block {
                            let keys = ["lightmap", "lightprobe", "lighting", "exposure", "ps_boolean", "analytic", "floating", "debug", "compress", "shadow", "sun"];
                            for m in layout.members.iter().filter(|m| keys.iter().any(|k| m.name.contains(k))) {
                                let floats = (m.count.max(1) as usize * 4).min(16);
                                let values: Vec<f32> = (0..floats).filter_map(|k| block.get(m.offset as usize + 4 * k..m.offset as usize + 4 * k + 4)).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                                println!("    probe: lit block {} ({:?}, count {}) at {}: {values:?}", m.name, m.ty, m.count, m.offset);
                            }
                        }
                    }
                }
            }
            // Diagnostic: the drawn depth at the pixel the eye ray to the
            // centre crosses, as a distance, against the CPU's two hits. A
            // drawn surface nearer than the CPU's nearest other (by more than
            // the decal's 1 mm lift) is geometry the GPU places otherwise.
            if let Some((px, py, _)) = pixel(centre).filter(|p| p.0 >= 0.0 && p.1 >= 0.0 && (p.0 as u32) < SIZE[0] && (p.1 as u32) < SIZE[1]) {
                let drawn = depth[py as usize * SIZE[0] as usize + px as usize];
                println!(
                    "    probe: at the centre's pixel ({px:.0}, {py:.0}) the drawn depth {drawn:.7} lies at {:.4} wu; the eye ray meets the decal at {:?}, the nearest other at {:?}",
                    view.projection[3][2] / drawn.max(1e-12),
                    decal_hit.map(|h| h.distance),
                    occluder.map(|h| h.distance)
                );
            }
            // Diagnostic: the decal stages with depth Always and no stencil,
            // alpha blended (the write masks kept), then opaque (no blend:
            // every fragment's colour lands). Opaque changing the picture
            // where blended does not puts the loss in the decal's alpha;
            // neither changing it, in its fragments (the texcoord clip) or
            // its vertices.
            let blended = level_shot(&loaded, camera, &|frame, _| override_decal_state(frame, AlphaBlendMode::AlphaBlend), &all, &mut caches, SIZE);
            let opaque = level_shot(&loaded, camera, &|frame, _| override_decal_state(frame, AlphaBlendMode::Opaque), &all, &mut caches, SIZE);
            println!(
                "    probe: the decal stages with depth Always and no stencil change {} px alpha blended, {} px opaque",
                differing(&blended, &without),
                differing(&opaque, &without)
            );
            // Diagnostic, decisive between the two places the decal can be
            // lost. (1) Its fragments: the albedo-call decal stage drawn into
            // the HDR target instead (zero until then, as the frame is cut
            // just after it), in the game's state and with depth Always, no
            // stencil, opaque; a pixel the decal reached is non-zero there.
            // (2) What static lighting makes of the albedo there: the HDR
            // after static lighting with the decals against without, over
            // the decal's box, beside the box's mean lit value (a lit value
            // near 0 hides any albedo).
            let bounds = (!corners.is_empty()).then(|| {
                (
                    corners.iter().map(|c| c.0).fold(f32::MAX, f32::min).floor(),
                    corners.iter().map(|c| c.0).fold(f32::MIN, f32::max).ceil(),
                    corners.iter().map(|c| c.1).fold(f32::MAX, f32::min).floor(),
                    corners.iter().map(|c| c.1).fold(f32::MIN, f32::max).ceil(),
                )
            });
            let in_box = |at: usize| {
                let (x, y) = ((at % SIZE[0] as usize) as f32, (at / SIZE[0] as usize) as f32);
                bounds.is_some_and(|(x0, x1, y0, y1)| x >= x0 && x < x1 && y >= y0 && y < y1)
            };
            let into_hdr = |frame: &mut FrameDesc, override_state: bool| {
                if override_state {
                    override_decal_state(frame, AlphaBlendMode::Opaque);
                }
                if let Some(at) = frame.stages.iter().position(|s| s.name == "decals") {
                    frame.stages[at].targets.color[0] = TargetRef::Hdr;
                    frame.stages.truncate(at + 1);
                }
            };
            let landed = |hdr: &[[f32; 4]]| {
                let reached: Vec<usize> = (0..hdr.len()).filter(|&at| hdr[at][..3].iter().any(|v| *v != 0.0)).collect();
                let nan = reached.iter().filter(|&&at| hdr[at][..3].iter().any(|v| v.is_nan())).count();
                let mean = reached.iter().map(|&at| hdr[at][0] + hdr[at][1] + hdr[at][2]).sum::<f32>() / (3.0 * reached.len().max(1) as f32);
                (reached.len(), reached.iter().filter(|&&at| in_box(at)).count(), nan, mean)
            };
            let game = level_hdr(&loaded, camera, &|frame, _| into_hdr(frame, false), &mut caches, SIZE);
            let forced = level_hdr(&loaded, camera, &|frame, _| into_hdr(frame, true), &mut caches, SIZE);
            let nothing = level_hdr(
                &loaded,
                camera,
                &|frame, view| {
                    empty(frame, view);
                    into_hdr(frame, true);
                },
                &mut caches,
                SIZE,
            );
            println!(
                "    probe: decal fragments into HDR (total px, in the box of {total}, NaN, mean RGB): game state {:?}; depth Always, no stencil, opaque {:?}; the control (forced, nothing visible) {:?}",
                landed(&game[..]),
                landed(&forced[..]),
                landed(&nothing[..])
            );
            let cut_after_lighting = |frame: &mut FrameDesc| {
                if let Some(at) = frame.stages.iter().position(|s| s.name == "static lighting") {
                    frame.stages.truncate(at + 1);
                }
            };
            let lit_with = level_hdr(&loaded, camera, &|frame, _| cut_after_lighting(frame), &mut caches, SIZE);
            let lit_without = level_hdr(
                &loaded,
                camera,
                &|frame, view| {
                    neither(frame, view);
                    cut_after_lighting(frame);
                },
                &mut caches,
                SIZE,
            );
            let lit_forced = level_hdr(
                &loaded,
                camera,
                &|frame, _| {
                    override_decal_state(frame, AlphaBlendMode::Opaque);
                    cut_after_lighting(frame);
                },
                &mut caches,
                SIZE,
            );
            let boxed: Vec<usize> = (0..lit_with.len()).filter(|&at| in_box(at)).collect();
            let zero = |hdr: &[[f32; 4]]| hdr.iter().filter(|t| t[..3].iter().all(|v| *v == 0.0)).count();
            let centre_at = SIZE[1] as usize / 2 * SIZE[0] as usize + SIZE[0] as usize / 2;
            println!(
                "    probe: after static lighting {} of {} px are exactly 0 in the frame, {} of the box's {}; the centre pixel {:?}",
                zero(&lit_without[..]),
                lit_without.len(),
                boxed.iter().filter(|&&at| lit_without[at][..3].iter().all(|v| *v == 0.0)).count(),
                boxed.len(),
                lit_without.get(centre_at)
            );
            let changed_in = |a: &[[f32; 4]], b: &[[f32; 4]]| boxed.iter().filter(|&&at| a[at][..3] != b[at][..3]).count();
            let mean_lit = boxed.iter().map(|&at| lit_without[at][0] + lit_without[at][1] + lit_without[at][2]).sum::<f32>() / (3.0 * boxed.len().max(1) as f32);
            println!(
                "    probe: static lighting's HDR over the box's {} px: the decals change {} px in the game's state, {} px forced (Always, opaque); the box's mean lit value without decals {mean_lit:.6}",
                boxed.len(),
                changed_in(&lit_with[..], &lit_without[..]),
                changed_in(&lit_forced[..], &lit_without[..])
            );
            assert!(agreed <= 4, "a decal stage with nothing visible changed the picture ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 100, "no camera saw a decal change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU: the static lighting pass reads the
    /// albedo stage's targets back (`SampleDeferredBuffers`,
    /// `entrypoints/static_lighting.fxh`: `ps_view_albedo.Load` at the
    /// pixel), as decals need. From cameras facing `ca_warhouse`'s decals,
    /// the albedo target cleared to magenta just before static lighting
    /// must change far more of the picture than the same clear just after
    /// it, which only the later readers (the screen-space lights, stage
    /// 12's decorator composite) see. The control is that second clear:
    /// the difference between the two is static lighting's own read.
    #[test]
    fn warhouse_static_lighting_reads_the_albedo_target() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use {blam_sim::camera::flying_camera::FlyingCamera, blam_sim::render::render_view::View};
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_stages::ClearValues;
        use blam_render::render::render_stages::StageDesc;
        use blam_render::render::render_stages::StageKind;
        use blam_render::render::render_stages::TargetSet;
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_static_lighting_reads_the_albedo_target") else { return };
        let gpu = blam_render::harness::device::gpu().expect("a windowless adapter");
        let scene = &loaded.scene.scene;
        let decal_tags = DrawableTags::DECAL.union(DrawableTags::DECAL_LIT);
        let decals: Vec<([f32; 3], [f32; 3])> = scene
            .instances
            .iter()
            .filter(|i| i.tags.intersects(decal_tags))
            .map(|i| {
                let desc = &scene.meshes[i.mesh.0 as usize].desc;
                let b = desc.bounds;
                let f = |at: usize| f32::from_le_bytes(desc.vertices[at..at + 4].try_into().unwrap());
                (std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0), [f(16), f(20), f(24)])
            })
            .collect();
        assert!(!decals.is_empty(), "no decal placed in ca_warhouse");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let clear_at = |frame: &mut FrameDesc, after: bool| {
            let Some(lit) = frame.stages.iter().position(|s| s.name == "static lighting") else { return };
            let clear = StageDesc {
                name: "probe albedo clear",
                kind: StageKind::Clear,
                targets: TargetSet { color: vec![blam_render::render::views::render_player_view_halo4::ALBEDO_TARGET], depth: None, inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([1.0, 0.0, 1.0, 1.0]), depth: None, stencil: None }),
                ..StageDesc::default()
            };
            frame.stages.insert(if after { lit + 1 } else { lit }, clear);
        };
        let before = |frame: &mut FrameDesc, _: &View| clear_at(frame, false);
        let after = |frame: &mut FrameDesc, _: &View| clear_at(frame, true);
        const SIZE: [u32; 2] = [640, 360];
        let mut best = 0usize;
        let step = (decals.len() / 3).max(1);
        for (centre, n) in decals.iter().step_by(step).take(3) {
            let eye = [centre[0] + 2.5 * n[0], centre[1] + 2.5 * n[1], centre[2] + 2.5 * n[2]];
            let camera = FlyingCamera { position: engine_point(eye), yaw: (-n[1]).atan2(-n[0]), pitch: (-n[2]).clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5), fov_y: 1.2, speed: 1.0 };
            let plain = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let early = differing(&level_shot(&loaded, camera, &before, &all, &mut caches, SIZE), &plain);
            let late = differing(&level_shot(&loaded, camera, &after, &all, &mut caches, SIZE), &plain);
            println!("  camera at {eye:?}: the albedo cleared before static lighting changes {early} px, after it {late} px");
            best = best.max(early.saturating_sub(late));
        }
        let tenth = (SIZE[0] * SIZE[1] / 10) as usize;
        assert!(best >= tenth, "static lighting does not read the albedo target: clearing it before the pass changed at most {best} px more than clearing it after (want {tenth})");
    }

    /// With the Halo 4 kit and a GPU: `ca_gore_valley`'s patchy fog
    /// (explicit 56) changes the picture from some yaw at the player start:
    /// its sheets stage, and its apply in the sorted transparents from the
    /// frame's visible set. The control: the sheets drawn but the apply's
    /// quad out of the visible set must equal the frame without it (≤ 4 px).
    #[test]
    fn gore_valley_patchy_fog_changes_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use {blam_sim::camera::flying_camera::FlyingCamera, blam_sim::render::render_view::View};
        use blam_render::harness::device;
        use blam_render::render::render_stages::StageDesc;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_patchy_fog_changes_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_gore_valley: {:?}", halo4.stats);
        let patchy = halo4.patchy_fog.as_ref().expect("ca_gore_valley's fog has patchy sheets");
        let is_patchy = |name: &str| name.starts_with("patchy fog");
        let insert = |frame: &mut FrameDesc, stages: Vec<StageDesc>| {
            frame.stages.retain(|s| !is_patchy(s.name));
            let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
            for (k, stage) in stages.into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        };
        let with = |frame: &mut FrameDesc, view: &View| {
            let stages = patchy.stages(*view, None);
            assert_eq!(stages.len(), 1, "the start view draws patchy fog: {:?}", patchy.constants(view, None).map(|c| c.sheet_depths));
            insert(frame, stages);
        };
        let without = |frame: &mut FrameDesc, _: &View| frame.stages.retain(|s| !is_patchy(s.name));
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let unfogged = |i: u32| i != patchy.sorted;
        // At the player start, eye high: the sheets fade by height
        // (`attenuation_data`, full at 0, half at 50 wu here), and the
        // overview's starting camera stands far above the valley, where
        // `evaluate` rightly draws nothing.
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
        let scenario = blam_tags::TagFile::read(tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario")).expect("ca_gore_valley's scenario reads");
        let spawn = scenario.root().field("player starting locations").and_then(|f| f.as_block()).and_then(|b| b.iter().next()).map(|e| e.read_point3d("position")).expect("a player start");
        let start = blam_render::render::render_structure::starting_camera(&loaded.scene.scene);
        let start = FlyingCamera { position: blam_sim::structures::cluster_partitions::engine_point([spawn.x, spawn.y, spawn.z + 0.6]), pitch: -0.05, ..start };
        println!("  player start {spawn:?}");
        let mut best = 0;
        for (k, yaw) in [0.0f32, 1.6, 3.2, 4.8].into_iter().enumerate() {
            const SIZE: [u32; 2] = [640, 360];
            let camera = FlyingCamera { yaw: start.yaw + yaw, ..start };
            let on = level_shot(&loaded, camera, &with, &all, &mut caches, SIZE);
            let off = level_shot(&loaded, camera, &without, &unfogged, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &with, &unfogged, &mut caches, SIZE);
            let (changed, agreed) = (differing(&on, &off), differing(&control, &off));
            println!("  view {k}: patchy fog changes {changed} px; sheets with no apply {agreed} px");
            assert!(agreed <= 4, "the sheets alone changed the picture ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no view saw the patchy fog change the picture (best {best} px)");
    }

    /// The user's f15-2339 camera on `ca_gore_valley` (zone set Initial,
    /// cluster 33), and the yaw and pitch toward each pointer they aimed at
    /// (335 to 338).
    const GORE_VALLEY_USER_EYE: [f32; 3] = [-30.30, -1.16, -2.11];
    const GORE_VALLEY_USER_AIMS: [(f32, f32); 4] = [(2.8533, 0.5441), (3.8692, 0.5254), (2.5786, 0.793), (2.1108, 0.7669)];

    /// `BABOON_TEST_AIM=yaw,pitch`: a test's aim, to iterate on one binary.
    fn test_aim() -> Option<(f32, f32)> {
        let v: Vec<f32> = std::env::var("BABOON_TEST_AIM").ok()?.split(',').filter_map(|n| n.trim().parse().ok()).collect();
        (v.len() == 2).then(|| (v[0], v[1]))
    }

    /// With the Halo 4 kit and a GPU, at the user's camera on
    /// `ca_gore_valley` (the patchy sheets "rotating like crazy" as they
    /// looked up at the sky): a live sweep from the horizon up to each of
    /// the user's aims, at its yaw, leaves the sheets' texture basis where
    /// it was (the 360's `quaternion_to_euler_angles` puts the turn up in
    /// `[1]`, which scrolls the sheets, and the roll in `[2]`, which alone
    /// turns the basis), while the texture scrolls up. Then a sweep
    /// sideways at the horizon keeps it too. The control: each sweep's turn
    /// up, which Halo 3's order (read as `[2]`) turned the basis by, is the
    /// sweep's pitch.
    #[test]
    fn gore_valley_patchy_fog_keeps_its_basis_as_the_camera_looks_up() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::render::render_patchy_fog_halo4::patchy_view;
        use blam_sim::structures::cluster_partitions::engine_point;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_patchy_fog_keeps_its_basis_as_the_camera_looks_up") else { return };
        let patchy = loaded.scene.halo4.as_ref().and_then(|h| h.patchy_fog.as_ref()).expect("ca_gore_valley's fog has patchy sheets");
        let camera = |yaw: f32, pitch: f32| FlyingCamera { position: engine_point(GORE_VALLEY_USER_EYE), yaw, pitch, ..loaded.start_camera() }.view([640, 360]);
        let angle = |b: [f32; 4]| b[1].atan2(b[0]);
        let mut sweeps = Vec::new();
        for &(yaw, pitch) in &GORE_VALLEY_USER_AIMS {
            sweeps.push((0..=20).map(|k| (yaw, pitch * k as f32 / 20.0)).collect::<Vec<_>>());
        }
        sweeps.push((0..=20).map(|k| (2.0 + 2.0 * k as f32 / 20.0, 0.0)).collect());
        for (s, sweep) in sweeps.iter().enumerate() {
            *patchy.state.lock().unwrap() = Default::default();
            let first = patchy.constants(&camera(sweep[0].0, sweep[0].1), None).expect("the user's camera draws patchy fog");
            let mut turned_up = 0.0f32;
            let mut last = first;
            for &(yaw, pitch) in &sweep[1..] {
                let view = camera(yaw, pitch);
                let v = patchy_view(&view);
                let (_, delta) = patchy.state.lock().unwrap().relative_movement(v.eye, v.forward, v.up);
                turned_up += delta[1].abs();
                last = patchy.constants(&view, None).expect("the sweep draws patchy fog");
            }
            let turn = (angle(last.texcoord_basis) - angle(first.texcoord_basis)).abs();
            let pitch = (sweep[sweep.len() - 1].1 - sweep[0].1).abs();
            println!("sweep {s}: basis turned {turn}, turned up {turned_up} (pitch {pitch}); sheet 0 moved {:?}", [last.tex_coord_transform[0][0] - first.tex_coord_transform[0][0], last.tex_coord_transform[0][1] - first.tex_coord_transform[0][1]]);
            assert!(turn < 1e-3, "sweep {s}: the basis turned by {turn}");
            assert!((turned_up - pitch).abs() < 1e-3, "sweep {s}: the control's turn up {turned_up} is not the pitch {pitch}");
            assert_ne!(last.tex_coord_transform[0], first.tex_coord_transform[0], "sweep {s}: the sheets scroll");
        }
    }

    /// With the Halo 4 kit and a GPU, at the user's camera and aim 337 on
    /// `ca_gore_valley` (the fog "doesn't move unless the camera moves"):
    /// with the camera still, a second of the live clock
    /// (`H4PatchyFogLayer::advance`, `c_patchy_fog::frame_advance_all`'s
    /// `dt`) scrolls the wind (−2, 1.1, −0.5 wu/s in `ca_gore_valley_fog`)
    /// through the sheets and changes the picture. The control: the same
    /// evaluation with the clock frozen equals the frame before it.
    #[test]
    fn gore_valley_patchy_fog_scrolls_on_the_live_clock() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use {blam_sim::camera::flying_camera::FlyingCamera, blam_sim::render::render_view::View};
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_patchy_fog_scrolls_on_the_live_clock") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let patchy = loaded.scene.halo4.as_ref().and_then(|h| h.patchy_fog.as_ref()).expect("ca_gore_valley's fog has patchy sheets");
        let (yaw, pitch) = GORE_VALLEY_USER_AIMS[2];
        let camera = FlyingCamera { position: engine_point(GORE_VALLEY_USER_EYE), yaw, pitch, ..loaded.start_camera() };
        const SIZE: [u32; 2] = [640, 360];
        // The state after a first frame at this view, which each shot
        // starts from.
        *patchy.state.lock().unwrap() = Default::default();
        patchy.constants(&camera.view(SIZE), None).expect("the user's camera draws patchy fog");
        let settled = patchy.state.lock().unwrap().clone();
        let is_patchy = |name: &str| name.starts_with("patchy fog");
        let at = |dt: f32| {
            let settled = settled.clone();
            move |frame: &mut FrameDesc, view: &View| {
                *patchy.state.lock().unwrap() = settled.clone();
                *patchy.pending_dt.lock().unwrap() = 0.0;
                patchy.advance(dt);
                frame.stages.retain(|s| !is_patchy(s.name));
                let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
                for (k, stage) in patchy.stages(*view, None).into_iter().enumerate() {
                    frame.stages.insert(at + k, stage);
                }
            }
        };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let before = level_shot(&loaded, camera, &at(0.0), &all, &mut caches, SIZE);
        let frozen = level_shot(&loaded, camera, &at(0.0), &all, &mut caches, SIZE);
        let second = level_shot(&loaded, camera, &at(1.0), &all, &mut caches, SIZE);
        let (moved, still) = (differing(&second, &before), differing(&frozen, &before));
        println!("ca_gore_valley aim 337: a second of wind changes {moved} px; the frozen clock {still} px");
        assert!(still <= 4, "the frozen clock changed the picture ({still} px)");
        assert!(moved >= 2000, "a second of the clock moved only {moved} px of patchy fog");
    }

    /// With the Halo 4 kit and a GPU, at the user's camera and aim 335 on
    /// `ca_gore_valley` (the "lighter rectangle across the top"): the screen
    /// fog's share of the picture (with against without the `screen fog`
    /// stage, patchy fog out of both) changes smoothly down the top third of
    /// the frame: no row's mean steps by more than half the control's
    /// largest step. The control: the apply given the turned matrix
    /// (`H4FogPass::set_turned`), which rebuilt each pixel at its mirrored
    /// row, must add a band that steps by 2 or more (8-bit) between rows
    /// (its share less the unturned one's, down the whole frame), and must
    /// have reached the draw. ZAN-FOG: the sky dome
    /// (`ca_gore_valley_skybox`, opaque, `render flags` bit 0) disables the
    /// atmosphere fog, so the game draws it among the transparents after the
    /// screen fog (`render_object_mesh_parts`, X360 0x82A9EC88): at this aim
    /// the top third is the dome and carries no fog share at all, which is
    /// asserted too; the turned band is measured where the fog still reaches
    /// (the terrain below). The shot's rows are the target's: the
    /// top of the view on the last row (the stages turn y; the PNG writer
    /// turns it back), so the view's top third is the last third of rows.
    /// `BABOON_TEST_AIM=yaw,pitch` overrides the aim.
    #[test]
    fn gore_valley_screen_fog_has_no_band_at_the_top() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use {blam_sim::camera::flying_camera::FlyingCamera, blam_sim::render::render_view::View};
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        const SIZE: [u32; 2] = [640, 360];
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_screen_fog_has_no_band_at_the_top") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let fogless = loaded.scene.halo4.as_ref().and_then(|h| h.patchy_fog.as_ref()).map(|p| p.sorted);
        let keep = |i: u32| Some(i) != fogless;
        let with = |frame: &mut FrameDesc, _: &View| frame.stages.retain(|s| !s.name.starts_with("patchy fog"));
        let without = |frame: &mut FrameDesc, _: &View| frame.stages.retain(|s| !s.name.starts_with("patchy fog") && s.name != "screen fog");
        let (yaw, pitch) = test_aim().unwrap_or(GORE_VALLEY_USER_AIMS[0]);
        let camera = FlyingCamera { position: engine_point(GORE_VALLEY_USER_EYE), yaw, pitch, ..loaded.start_camera() };
        let [w, h] = SIZE.map(|n| n as usize);
        // Each row's mean fog share (the middle half of the columns), by
        // view row (0 at the top), down the whole frame.
        let shares = |caches: &mut ResourceCaches| -> Vec<f32> {
            let a = level_shot(&loaded, camera, &with, &keep, caches, SIZE);
            let b = level_shot(&loaded, camera, &without, &keep, caches, SIZE);
            let luminance = |p: &[u8], k: usize| 0.2126 * f32::from(p[k]) + 0.7152 * f32::from(p[k + 1]) + 0.0722 * f32::from(p[k + 2]);
            let row = |y: usize| (w / 4..3 * w / 4).map(|x| luminance(&a, (y * w + x) * 4) - luminance(&b, (y * w + x) * 4)).sum::<f32>() / (w / 2) as f32;
            let rows: Vec<f32> = (0..h).map(|top| row(h - 1 - top)).collect();
            if std::env::var("BABOON_TEST_DUMP").is_ok() {
                println!("fog share by view row: {:?}", rows.iter().map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>());
            }
            rows
        };
        // The largest step between neighbouring rows of `rows`.
        let largest_step = |rows: &[f32]| -> (f32, usize) { (1..rows.len()).map(|y| ((rows[y] - rows[y - 1]).abs(), y)).fold((0.0, 0), |best, step| if step.0 > best.0 { step } else { best }) };
        let passes = &loaded.scene.halo4.as_ref().and_then(|h| h.fog.as_ref()).expect("ca_gore_valley has screen fog").passes;
        let unturned = shares(&mut caches);
        passes.iter().for_each(|pass| pass.set_turned(true));
        let turned = shares(&mut caches);
        passes.iter().for_each(|pass| pass.set_turned(false));
        let reached: usize = passes.iter().map(|pass| pass.turned_blocks()).sum();
        assert!(reached > 0, "the control's turned matrix never reached a fog block");
        let top = &unturned[..h / 3];
        let (fixed, at) = largest_step(top);
        let sky_fog = top.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let band: Vec<f32> = turned.iter().zip(&unturned).map(|(t, u)| t - u).collect();
        let (control, control_at) = largest_step(&band);
        println!("ca_gore_valley aim ({yaw}, {pitch}): the turned matrix in {reached} blocks; the screen fog's largest row step in the top third {fixed:.2} (row {at}), its largest share there {sky_fog:.2}; the turned band's step {control:.2} (row {control_at})");
        assert!(control >= 2.0, "the turned band steps by only {control:.2}: the test cannot see a band");
        assert!(sky_fog < 0.5, "the screen fog reaches the sky dome: {sky_fog:.2} in the top third");
        assert!(fixed * 2.0 <= control, "the screen fog still steps by {fixed:.2} at row {at} (the control {control:.2})");
    }

    /// With the Halo 4 kit and a GPU, at the user's camera and aims on
    /// `ca_gore_valley` (the sky's "big curved cloud sheets … with hard
    /// edges"): the sky's mist (`ca_gore_mist_distance`, `_distance2`:
    /// `srf_ca_color_warp_vertmask`, alpha blend) multiplies its alpha by the
    /// vertex alpha, the raw `vertex color` red the engine writes into every
    /// vertex type's position w (`h4_vertex_alpha`), 0 along the sheets'
    /// borders. On each border edge of the sky's mist parts (its transparent
    /// parts with painted vertex alphas between 0 and 1: the nebula and the
    /// stars, transparent too, are red 0 throughout and read none; build
    /// 01:51 sampled their borders, 48 of 123 "still showing"), an edge of
    /// one triangle only with both ends at w 0, at its middle's pixel, the
    /// mist's own share of the picture: luminance (patchy fog out of the
    /// frame) less the same without the sorted transparents, where the mist
    /// draws (what lies behind has edges of its own: the planet, the dome's
    /// clouds). A step measured a few pixels either side cannot tell a fade
    /// from a hard edge where the rim's feather is narrower than the gap
    /// (build 01:26: 15 of 21 "steps" with the sheets visibly faded), but
    /// on the edge itself the vertex alpha is 0. The mist's share of the
    /// pixel is taken against a third load with every vertex alpha 0 (the
    /// mist gone, everything else as drawn), so neither the backdrop nor
    /// the sky's other transparents count: against the frame without any
    /// transparents (the earlier comparison) the sky's mountain sheets and
    /// clouds counted as mist, and once the sky's lit parts read its
    /// template's lobes (15:39) the rim's raw share passed the fixed 30.
    /// Where the control's rim shows the mist (share above 30) the fixed
    /// load keeps over half of it at most 1 in 5 times. The control: the
    /// level loaded with every vertex opaque, as the user's build drew it,
    /// must show the mist on its rim at 20 such samples or more.
    #[test]
    fn gore_valley_sky_mist_fades_at_its_rim() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::render::render_structure_halo4::vertex_alpha_control::set_forced;
        use blam_render::render_methods::render_method_submit_halo4::H4_SKINNED_STRIDE;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_tags::math::matrix_math::transform_point;
        use blam_render::render::render_instance::DrawableTags;
        use blam_render::render::render_mesh::PartKind;
        use std::collections::HashMap;
        const SCENARIO: &str = "levels\\multi\\ca_gore_valley\\ca_gore_valley";
        const SIZE: [u32; 2] = [640, 360];
        let luminance = |p: &[u8]| 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
        // The index counts of the sky render model's mist parts (unique
        // among its parts: 1,200 and 1,080).
        let mist_counts: Vec<u32> = {
            let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
            let sky = tags.join("levels/multi/ca_gore_valley/ca_gore_valley_sky/ca_gore_valley_sky.render_model");
            if !sky.is_file() {
                eprintln!("skipping: set BLAM_TEST_H4EK to a Halo 4 kit's tags folder");
                return;
            }
            let tag = blam_tags::TagFile::read(sky).expect("the sky's render model reads");
            let root = tag.root();
            let materials: Vec<String> = root.field("materials").and_then(|f| f.as_block()).map(|b| b.iter().map(|m| m.read_tag_ref_path("render method").unwrap_or_default()).collect()).unwrap_or_default();
            let mut counts = Vec::new();
            if let Some(meshes) = root.field_path("render geometry/meshes").and_then(|f| f.as_block()) {
                for mesh in meshes.iter() {
                    let Some(parts) = mesh.field("parts").and_then(|f| f.as_block()) else { continue };
                    for part in parts.iter() {
                        let material = part.read_int_any("render method index").and_then(|i| materials.get(usize::try_from(i).ok()?));
                        if material.is_some_and(|m| m.contains("ca_gore_mist_distance")) {
                            counts.extend(part.read_int_any("index count").and_then(|c| u32::try_from(c).ok()));
                        }
                    }
                }
            }
            println!("ca_gore_valley sky: mist parts of {:?} indices", counts);
            assert!(!counts.is_empty(), "the sky render model names no mist part");
            counts
        };
        // The border edges (in one triangle only, both ends at w 0 in the
        // fixed load's buffer) of the sky's transparent parts, in the world.
        let borders_of = |loaded: &blam_render::main::main_game::LoadedLevel| -> Vec<[[f32; 3]; 3]> {
            let scene = &loaded.scene.scene;
            let mut out = Vec::new();
            for instance in scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::SKY)) {
                let desc = &scene.meshes[instance.mesh.0 as usize].desc;
                let float = |at: usize| f32::from_le_bytes(desc.vertices[at..at + 4].try_into().unwrap());
                let at = |v: u32| v as usize * H4_SKINNED_STRIDE as usize;
                for part in desc.parts.iter().filter(|p| p.kind == PartKind::Transparent) {
                    let indices = &desc.indices[part.index_start as usize..(part.index_start + part.index_count) as usize];
                    // The mist only: the parts the sky's render model draws
                    // with `ca_gore_mist_distance` / `_distance2`
                    // (`srf_ca_color_warp_vertmask`), by their index counts
                    // (read from the tag, `mist_counts`). The sky's other
                    // transparent parts (nebula and stars additive, planet
                    // and cloud dome alpha blended) are `srf_constant` or
                    // `srf_ca_skybox_3tex`, which read no vertex alpha.
                    let mist = mist_counts.contains(&part.index_count);
                    if std::env::var("BABOON_TEST_DUMP").is_ok() {
                        println!("sky transparent part: material {}, {} indices, mist {mist}", part.material.0, indices.len());
                    }
                    if !mist {
                        continue;
                    }
                    // Each edge's count and its triangle's third vertex.
                    let mut edges: HashMap<(u32, u32), (u32, u32)> = HashMap::new();
                    for t in indices.as_chunks::<3>().0 {
                        for (a, b, c) in [(t[0], t[1], t[2]), (t[1], t[2], t[0]), (t[2], t[0], t[1])] {
                            let entry = edges.entry((a.min(b), a.max(b))).or_insert((0, c));
                            entry.0 += 1;
                        }
                    }
                    for ((a, b), (_, c)) in edges.into_iter().filter(|(_, (n, _))| *n == 1) {
                        // The third vertex inside the sheet (painted above
                        // 0), where the mist shows at its own strength.
                        if float(at(a) + 12) <= 0.0 && float(at(b) + 12) <= 0.0 && float(at(c) + 12) > 0.0 {
                            let p = |v: u32| transform_point(&instance.transform, [float(at(v)), float(at(v) + 4), float(at(v) + 8)]);
                            out.push([p(a), p(b), p(c)]);
                        }
                    }
                }
            }
            out
        };
        let Some(loaded) = load_halo4(SCENARIO, "gore_valley_sky_mist_fades_at_its_rim") else { return };
        let borders = borders_of(&loaded);
        println!("ca_gore_valley sky: {} transparent border edges at vertex alpha 0", borders.len());
        assert!(borders.len() >= 20, "the sky's mist has no border at vertex alpha 0: {} edges", borders.len());
        // Per aim and border edge on screen, the picture's luminance at the
        // edge's middle (patchy fog out of the frame).
        let rims = |loaded: &blam_render::main::main_game::LoadedLevel, label: &str| -> Vec<f32> {
            let gpu = blam_render::harness::device::gpu().expect("a windowless adapter");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let fogless = loaded.scene.halo4.as_ref().and_then(|h| h.patchy_fog.as_ref()).map(|p| p.sorted);
            let keep = |i: u32| Some(i) != fogless;
            let no_patchy = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| !s.name.starts_with("patchy fog"));
            let mut out = Vec::new();
            let aims: Vec<(f32, f32)> = test_aim().map_or(GORE_VALLEY_USER_AIMS.to_vec(), |aim| vec![aim]);
            let dump = std::env::var("BABOON_TEST_DUMP").is_ok();
            for &(yaw, pitch) in &aims {
                let camera = FlyingCamera { position: engine_point(GORE_VALLEY_USER_EYE), yaw, pitch, ..loaded.start_camera() };
                let picture = level_shot(loaded, camera, &no_patchy, &keep, &mut caches, SIZE);
                let view = camera.view(SIZE);
                // The shot's rows are the target's: the top of the view on the
                // last row, so clip y +1 is the last row.
                let screen = |p: [f32; 3]| {
                    let c = view.clip(p);
                    (c[3] > 0.0).then(|| [(c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (1.0 + c[1] / c[3]) * 0.5 * SIZE[1] as f32])
                };
                for [a, b, _] in &borders {
                    let (Some(a), Some(b)) = (screen(*a), screen(*b)) else { continue };
                    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                    if (dx * dx + dy * dy).sqrt() < 2.0 {
                        continue;
                    }
                    let (mx, my) = ((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5);
                    if (0.0..SIZE[0] as f32).contains(&mx) && (0.0..SIZE[1] as f32).contains(&my) {
                        let k = (my as usize * SIZE[0] as usize + mx as usize) * 4;
                        let value = luminance(&picture[k..k + 4]);
                        if dump {
                            println!("mist border ({label}): aim ({yaw}, {pitch}) pixel ({mx:.1}, {my:.1}) target row (view row {:.1}) luminance {value:.1}", SIZE[1] as f32 - 1.0 - my);
                        }
                        out.push(value);
                    }
                }
            }
            out
        };
        // Three loads that differ in the mist's vertex alpha alone (the
        // sky's other transparent parts read none): its own (fixed), all 1
        // (the control, as the user's build drew it) and all 0 (the mist
        // gone: the picture behind it, every other part as drawn).
        let fixed = rims(&loaded, "fixed");
        drop(loaded);
        let load_forced = |w: f32| {
            set_forced(Some(w));
            let loaded = load_halo4(SCENARIO, "gore_valley_sky_mist_fades_at_its_rim");
            set_forced(None);
            loaded.expect("the level loaded once")
        };
        let opaque = rims(&load_forced(1.0), "control");
        let clear = rims(&load_forced(0.0), "clear");
        assert!(fixed.len() == opaque.len() && fixed.len() == clear.len(), "the loads see the same borders");
        // The mist's share of each rim pixel: against the same picture with
        // the mist gone, so the backdrop and the sky's other transparents
        // (lit since the sky reads its template's lobes; behind the old
        // comparison against no transparents at all, which counted them as
        // the mist) drop out. Where the control shows the mist on the rim
        // (share above 30) the fixed load keeps over half of it at most 1
        // in 5 times.
        let share = |v: &[f32], k: usize| (v[k] - clear[k]).abs();
        let hard_in_control: Vec<usize> = (0..opaque.len()).filter(|&k| share(&opaque, k) > 30.0).collect();
        let still_hard = hard_in_control.iter().filter(|&&k| share(&fixed, k) > 0.5 * share(&opaque, k)).count();
        let mean = |v: &[f32], set: &[usize]| set.iter().map(|&k| share(v, k)).sum::<f32>() / set.len().max(1) as f32;
        println!(
            "ca_gore_valley sky mist: {} border samples on screen over the four aims; the control shows the mist on the rim at {} (mean share {:.1}), of which {still_hard} keep over half of it (fixed mean {:.1})",
            fixed.len(),
            hard_in_control.len(),
            mean(&opaque, &hard_in_control),
            mean(&fixed, &hard_in_control)
        );
        assert!(hard_in_control.len() >= 20, "the control shows the mist on its rim at only {} samples: the test cannot see the hard edge", hard_in_control.len());
        assert!(still_hard * 5 <= hard_in_control.len(), "{still_hard} of {} rim samples keep over half the mist's share on its w-0 border", hard_in_control.len());
    }

    /// With the Halo 4 kit and a GPU: `ca_redoubt`'s light shafts, the camera
    /// turned toward their source, change the picture. The control: the
    /// shaft passes run but their result cleared to black must equal the
    /// frame without shafts (≤ 4 px): the shafted add adds the result and
    /// nothing else.
    #[test]
    fn redoubt_light_shafts_change_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use {blam_sim::camera::flying_camera::FlyingCamera, blam_sim::render::render_view::View};
        use blam_render::sky_atm::light_shafts_halo4::bloom_settings_of;
        use blam_render::sky_atm::light_shafts_halo4::shaft_result;
        use blam_render::sky_atm::light_shafts_halo4::shafted_add_shaders;
        use blam_render::sky_atm::light_shafts_halo4::shafted_small_add;
        use blam_render::harness::device;
        use blam_render::render::render_stages::ClearValues;
        use blam_render::render::render_stages::StageDesc;
        use blam_render::render::render_stages::StageKind;
        use blam_render::render::render_stages::TargetSet;
        let Some(loaded) = load_halo4("levels\\multi\\ca_redoubt\\ca_redoubt", "redoubt_light_shafts_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_redoubt: {:?}", halo4.stats);
        let shafts = halo4.light_shafts.as_ref().expect("ca_redoubt has light shafts");
        let bloom = halo4.bloom.as_ref().expect("ca_redoubt blooms");
        let settings = bloom_settings_of(bloom, None);
        let is_shaft = |name: &str| name.starts_with("light shaft");
        let without = |frame: &mut FrameDesc, _: &View| {
            frame.stages.retain(|s| !is_shaft(s.name));
            swap_bloom(&mut frame.stages, bloom.chain(None));
        };
        let place = |frame: &mut FrameDesc, stages: Vec<StageDesc>| {
            without(frame, &View::default());
            shafted_small_add(&mut frame.stages, &settings, shaft_result(shafts.base));
            frame.shaders.extend(shafted_add_shaders(bloom));
            let at = frame.stages.iter().position(|s| is_bloom_stage(s.name) || s.name == "composite").unwrap_or(frame.stages.len());
            for (k, stage) in stages.into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        };
        let with = |frame: &mut FrameDesc, view: &View| {
            let stages = shafts.stages(*view, None);
            assert_eq!(stages.len(), 3, "the shafts run toward their source");
            place(frame, stages);
        };
        let cleared = |frame: &mut FrameDesc, view: &View| {
            let mut stages = shafts.stages(*view, None);
            if let Some(last) = stages.last_mut() {
                *last = StageDesc {
                    name: "light shafts cleared",
                    kind: StageKind::Clear,
                    targets: TargetSet { color: vec![shaft_result(shafts.base)], depth: None, inputs: Vec::new() },
                    clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
                    ..Default::default()
                };
            }
            place(frame, stages);
        };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let start = blam_render::render::render_structure::starting_camera(&loaded.scene.scene);
        const SIZE: [u32; 2] = [640, 360];
        let (source, shaft) = shafts.source(start.view(SIZE).position, None).expect("a shaft source at the start");
        println!("  source {source:?}, shaft {shaft:?}");
        let d = source.direction;
        let mut best = 0;
        for (k, (turn, lift)) in [(0.0f32, 0.2f32), (0.3, 0.2), (-0.3, 0.2), (0.0, 0.45)].into_iter().enumerate() {
            let camera = FlyingCamera { yaw: d[1].atan2(d[0]) + turn, pitch: (d[2].clamp(-1.0, 1.0).asin() - lift).max(-1.2), ..start };
            let on = level_shot(&loaded, camera, &with, &all, &mut caches, SIZE);
            let off = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &cleared, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&on, &off), differing(&control, &off));
            println!("  view {k}: shafts change {changed} px; cleared result {agreed} px");
            assert!(agreed <= 4, "the shafted add changed more than the shafts ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no view toward the source saw the shafts change the picture (best {best} px)");
    }

    /// With the Halo 4 kit: `ca_gore_valley`'s crates and vehicles dress as
    /// object shadows (mirrors, boxes, three more frame targets), and a view
    /// at a caster draws its generate, blurs and apply between the mask's
    /// clear and static lighting. The control: dressed without an assembly
    /// (no samples, no objects) there are none.
    #[test]
    fn gore_valley_dresses_its_object_shadows() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &provider);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = blam_render::render::render_structure::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly), &BaboonH4Host);
        println!("ca_gore_valley object shadows: {} casters, {} drawn, {} mirrors", part.stats.shadow_casters, part.stats.shadow_casters_drawn, part.stats.shadow_mirrors);
        let shadows = part.object_shadows.as_ref().expect("ca_gore_valley's crates and vehicles cast");
        assert!(part.stats.shadow_casters_drawn > 0 && part.stats.shadow_mirrors >= part.stats.shadow_casters_drawn);
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert!(part.frame.targets.iter().any(|t| t.name == "halo4 shadow variance"));
        let caster = &shadows.casters[0];
        let c = caster.sphere.center;
        part.set_frame_view(camera_at([c[0] - 4.0 * caster.sphere.radius - 2.0, c[1], c[2] + 2.0 * caster.sphere.radius + 1.0], c).view([1280, 720]));
        let names: Vec<&str> = part.frame_now().stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
        assert!(at("shadow mask") < at("halo4 shadow generate") && at("halo4 shadow generate") < at("halo4 shadow variance across"));
        assert!(at("halo4 shadow variance down") < at("halo4 shadow apply") && at("halo4 shadow apply") < at("static lighting"));
        let mut bare = blam_render::render::render_structure::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, None, &BaboonH4Host);
        assert!(control.object_shadows.is_none(), "the control: no assembly, no casters");
    }

    /// With the Halo 4 kit and a GPU: cameras framing `ca_gore_valley`'s
    /// casters see their shadows change the picture (the frame against the
    /// frame without the shadow stages). The control: the apply stages with
    /// nothing visible (the generate and blurs kept) must agree with the
    /// frame without them (≤ 4 px): only the apply writes the mask.
    #[test]
    fn gore_valley_object_shadows_change_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::harness::device;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_stages::TargetRef;
        use blam_render::render::render_stages::ClearValues;
        use blam_render::render::render_stages::StageView;
        use blam_render::render::render_lightmap_shadows_halo4::ShadowApplyProbe;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_object_shadows_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_gore_valley: {:?}", halo4.stats);
        let shadows = halo4.object_shadows.as_ref().expect("ca_gore_valley has object shadows");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| !s.name.starts_with("halo4 shadow"));
        let empty = |frame: &mut FrameDesc, view: &blam_sim::render::render_view::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name == "halo4 shadow apply") {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let dark_mask = |frame: &mut FrameDesc, view: &blam_sim::render::render_view::View| {
            without(frame, view);
            // R (the floating sun's) kept at its clear, 1 here: only G and B,
            // what the applies write, are zeroed.
            for stage in frame.stages.iter_mut().filter(|s| s.name == "shadow mask") {
                stage.clear = Some(ClearValues { color: Some([1.0, 0.0, 0.0, 1.0]), depth: None, stencil: None });
            }
        };
        // The frame cut after the mask's clear: the depth the applies read.
        let cut_at_mask = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| {
            if let Some(at) = frame.stages.iter().position(|s| s.name == "shadow mask") {
                frame.stages.truncate(at + 1);
            }
        };
        let applies_lit = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| {
            let applies: Vec<_> = frame
                .stages
                .iter()
                .filter(|s| s.name == "halo4 shadow apply")
                .cloned()
                .map(|mut s| {
                    s.targets.color = vec![TargetRef::Hdr];
                    s
                })
                .collect();
            let at = frame.stages.iter().position(|s| s.name == "static lighting").map_or(frame.stages.len(), |i| i + 1);
            for (k, stage) in applies.into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        };
        // Diagnostic: the blurred moments zeroed after each vertical blur,
        // so every receiver in a box reads an occluder at the light plane
        // and the apply darkens it fully. A change here with none from the
        // real moments puts the fault in the generate or the blurs; none
        // here puts it in the apply or the mask's readers.
        let zero_moments = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| {
            let mut k = 0;
            while k < frame.stages.len() {
                if frame.stages[k].name == "halo4 shadow variance down" {
                    let clear = blam_render::render::render_stages::StageDesc {
                        name: "probe zero moments",
                        kind: blam_render::render::render_stages::StageKind::Clear,
                        targets: blam_render::render::render_stages::TargetSet { color: frame.stages[k].targets.color.clone(), depth: None, inputs: Vec::new() },
                        clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
                        ..blam_render::render::render_stages::StageDesc::default()
                    };
                    frame.stages.insert(k + 1, clear);
                    k += 1;
                }
                k += 1;
            }
        };
        let step = (shadows.casters.len() / 6).max(1);
        let mut best = 0;
        for caster in shadows.casters.iter().step_by(step).take(6) {
            const SIZE: [u32; 2] = [640, 360];
            let (c, r) = (caster.sphere.center, caster.sphere.radius);
            let camera = camera_at([c[0] - 3.0 * r - 1.5, c[1] - 1.0, c[2] + 2.0 * r + 1.0], [c[0], c[1], c[2] - r]);
            let (with, with_stats) = level_shot_with_stats(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let (bare, bare_stats) = level_shot_with_stats(&loaded, camera, &without, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &bare), differing(&control, &bare));
            let seen = shadows.visible(&camera.view(SIZE)).len();
            println!("  caster {} at {c:?} (blob {}, knockout {:.2}, {seen} casters in view): shadows change {changed} px; the empty apply {agreed} px", caster.object, caster.blob, caster.knockout);
            println!("    with: {}\n    without: {}", stats_line(&with_stats), stats_line(&bare_stats));
            // Diagnostics, not gated: whether the lit passes read the mask's
            // G and B at all (the mask cleared with them at 0, no shadow
            // stage, against the bare frame), and whether the applies darken
            // any pixel (each drawn again onto the accumulation after static
            // lighting, the last caster's moments, against the frame with
            // shadows).
            let dark = level_shot(&loaded, camera, &dark_mask, &all, &mut caches, SIZE);
            let applied = level_shot(&loaded, camera, &applies_lit, &all, &mut caches, SIZE);
            println!("    probes: the mask's G and B cleared to 0 change {} px; the applies drawn onto the accumulation change {} px", differing(&dark, &bare), differing(&applied, &with));
            let zeroed = level_shot(&loaded, camera, &zero_moments, &all, &mut caches, SIZE);
            println!("    probe: the moments zeroed change {} px against the bare frame", differing(&zeroed, &bare));
            // Diagnostic: each apply writes the mask's darkest at one
            // checkpoint of its fragment stage; the pixels each changes
            // against the bare frame name the step that drops them.
            let b = &caster.bounds;
            println!("    probe: direction {:?}, box centre {:?}, half lengths {:?}", caster.direction, b.center, b.extents);
            let mut steps = Vec::new();
            for probe in ShadowApplyProbe::CHECKPOINTS {
                shadows.set_probe(probe);
                let probed = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
                steps.push(format!("{probe:?} {}", differing(&probed, &bare)));
            }
            shadows.set_probe(ShadowApplyProbe::Off);
            println!("    probe: apply checkpoints (px against the bare frame): {}", steps.join(", "));
            // Diagnostic: the apply's fragment test replayed on the CPU over
            // the depth the applies read, for every caster this view draws:
            // the pixels with a surface, those whose surface lies in the box
            // (the box's own axes), and those inside the light camera's sides
            // and then its ends (the shader's `c` tests), with the shader's y
            // and with y turned. Receivers in the box with nothing written
            // put the fault on the GPU side; none puts it in the box or the
            // light camera.
            let (depth, _, _) = level_depth_stencil(&loaded, camera, &cut_at_mask, &mut caches, SIZE);
            let view = camera.view(SIZE);
            let mv = |m: &blam_sim::render::render_view::Mat4, v: [f32; 4]| -> [f32; 4] { std::array::from_fn(|r| (0..4).map(|c| m[c][r] * v[c]).sum()) };
            let inverse = blam_render::render::render_lightmap_shadows::invert4(&view.view_projection()).expect("an invertible view");
            for seen in shadows.visible(&view) {
                let light = seen.view.view_projection();
                let sb = &seen.bounds;
                let (mut surfaced, mut boxed, mut sides, mut ends, mut turned) = (0usize, 0usize, 0usize, 0usize, 0usize);
                for y in 0..SIZE[1] as usize {
                    for x in 0..SIZE[0] as usize {
                        let d = depth[y * SIZE[0] as usize + x];
                        if d <= 0.0 {
                            continue;
                        }
                        surfaced += 1;
                        let nx = (x as f32 + 0.5) / SIZE[0] as f32 * 2.0 - 1.0;
                        for (flip, ny) in [(false, (y as f32 + 0.5) / SIZE[1] as f32 * 2.0 - 1.0), (true, 1.0 - (y as f32 + 0.5) / SIZE[1] as f32 * 2.0)] {
                            let h = mv(&inverse, [nx, ny, d, 1.0]);
                            let w = [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
                            let s = mv(&light, [w[0], w[1], w[2], 1.0]);
                            let c = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
                            let inside = c[0].abs() <= 1.0 && c[1].abs() <= 1.0 && (0.0..=1.0).contains(&c[2]);
                            if flip {
                                turned += usize::from(inside);
                                continue;
                            }
                            let r: [f32; 3] = std::array::from_fn(|k| w[k] - sb.center[k]);
                            let along = |axis: [f32; 3], extent: f32| (axis[0] * r[0] + axis[1] * r[1] + axis[2] * r[2]).abs() <= extent;
                            boxed += usize::from(along(sb.forward, sb.extents[0]) && along(sb.left, sb.extents[1]) && along(sb.up, sb.extents[2]));
                            if c[0].abs() <= 1.0 && c[1].abs() <= 1.0 {
                                sides += 1;
                                ends += usize::from(inside);
                            }
                        }
                    }
                }
                println!(
                    "    probe: CPU apply for caster {} (direction {:?}): {surfaced} px with a surface, {boxed} in its box, {sides} inside the light camera's sides, {ends} inside its ends too; with y turned {turned}",
                    seen.object, seen.direction
                );
            }
            assert!(agreed <= 4, "the shadow stages changed the picture with no apply ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw an object shadow change the picture (best {best} px)");
    }

    /// A camera at `at` looking at `target`.
    fn camera_at(at: [f32; 3], target: [f32; 3]) -> blam_sim::camera::flying_camera::FlyingCamera {
        use blam_sim::structures::cluster_partitions::engine_point;
        let d: [f32; 3] = std::array::from_fn(|k| target[k] - at[k]);
        let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
        blam_sim::camera::flying_camera::FlyingCamera { position: engine_point(at), yaw: d[1].atan2(d[0]), pitch: (d[2] / length).clamp(-0.99, 0.99).asin(), fov_y: 1.2, speed: 1.0 }
    }

    /// With the Halo 4 kit: `ca_warhouse` dresses W8's instance imposters
    /// (stage 5) with stage 12's composite, and a view from past every
    /// transition distance draws them after the clear and before the
    /// albedo. The control: the same camera turned away from the level
    /// frames none (the stage is left out).
    #[test]
    fn warhouse_dresses_its_imposters() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_warhouse/ca_warhouse.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&provider, "levels\\multi\\ca_warhouse\\ca_warhouse", None, &CreationOptions::default()).expect("ca_warhouse loads");
        let assembly = halo4_level_assembly(&level, &provider);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = blam_render::render::render_structure::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly), &BaboonH4Host);
        println!("ca_warhouse imposters: {} placed; composite {}", part.stats.imposters, part.stats.single_pass_composite);
        for note in part.notes.iter().filter(|n| n.contains("imposter")).take(10) {
            println!("NOTE {note}");
        }
        let imposters = part.imposters.as_ref().expect("ca_warhouse has instance imposters");
        assert!(part.stats.imposters > 100, "{} imposters", part.stats.imposters);
        assert!(part.stats.single_pass_composite, "stage 12 composites what the imposters stamp");
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        let entries = &imposters.selection.entries;
        let centre: [f32; 3] = std::array::from_fn(|k| entries.iter().map(|e| e.imposter.world_center[k]).sum::<f32>() / entries.len() as f32);
        let farthest = entries.iter().map(|e| e.imposter.transition_distance).fold(0.0f32, f32::max);
        let far = [centre[0] + 2.0 * farthest + 100.0, centre[1], centre[2] + farthest];
        let away = [far[0] + 1.0, far[1], far[2]];
        part.set_frame_view(camera_at(far, centre).view([1280, 720]));
        let names: Vec<&str> = part.frame_now().stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
        assert!(at("clear") < at("instance imposters") && at("instance imposters") < at("albedo"));
        assert!(at("static lighting") < at("single-pass composite"));
        part.set_frame_view(camera_at(far, away).view([1280, 720]));
        assert!(!part.frame_now().stages.iter().any(|s| s.name == "instance imposters"), "the control: facing away, no imposter is framed");
    }

    /// With the Halo 4 kit and a GPU: from past every transition distance,
    /// `ca_warhouse`'s imposters change the picture (the frame against the
    /// frame without their stage). The control: their stage with nothing
    /// visible must agree with the frame without it (≤ 4 px).
    #[test]
    fn warhouse_imposters_change_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::harness::device;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_stages::StageView;
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_imposters_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_warhouse: {:?}", halo4.stats);
        let imposters = halo4.imposters.as_ref().expect("ca_warhouse has instance imposters");
        let entries = &imposters.selection.entries;
        let centre: [f32; 3] = std::array::from_fn(|k| entries.iter().map(|e| e.imposter.world_center[k]).sum::<f32>() / entries.len() as f32);
        let farthest = entries.iter().map(|e| e.imposter.transition_distance).fold(0.0f32, f32::max);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| s.name != "instance imposters");
        let empty = |frame: &mut FrameDesc, view: &blam_sim::render::render_view::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name == "instance imposters") {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let mut best = 0;
        for (k, (dx, dy)) in [(1.0f32, 0.0f32), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)].into_iter().enumerate() {
            const SIZE: [u32; 2] = [640, 360];
            let off = 1.5 * farthest + 50.0;
            let camera = camera_at([centre[0] + dx * off, centre[1] + dy * off, centre[2] + 0.5 * off], centre);
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let bare = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &bare), differing(&control, &bare));
            println!("  view {k}: imposters change {changed} px; the empty stage {agreed} px");
            assert!(agreed <= 4, "an empty imposter stage changed the picture ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no view saw the imposters change the picture (best {best} px)");
    }

    /// With the Halo 4 kit: `ca_rattler`'s forward spot (artistic, not
    /// screen-space: the kit's only Dynamic one, stli instance 783; every
    /// other Dynamic spot in `levels/**` is `Screenspace Light`) re-draws
    /// what it reaches: duplicates on the forward bit, each with an opaque
    /// part whose material built `midnight_spotlight`, every spot counted by
    /// `draws_forward`. The control: the same lights made screen-space give
    /// no forward pass.
    #[test]
    fn rattler_forward_spots_reach_what_they_light() {
        use blam_render::render::render_lights_halo4::forward::FORWARD_SELECT;
        use blam_sim::structures::structure_lighting_info_halo4::H4ForwardSpot;
        use blam_sim::structures::structure_lighting_info_halo4::draws_forward;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/dlc/ca_rattler/ca_rattler.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&provider, "levels\\dlc\\ca_rattler\\ca_rattler", None, &CreationOptions::default()).expect("ca_rattler loads");
        let mut assembly = halo4_level_assembly(&level, &provider);
        let lights: Vec<_> = assembly.bsps.iter().flat_map(|b| b.lights.iter()).collect();
        let forward_count = lights.iter().filter(|l| draws_forward(l)).count();
        let drawn_count = lights.iter().filter(|l| H4ForwardSpot::of(l).is_some()).count();
        println!("ca_rattler: {} Dynamic lights, {forward_count} forward, {drawn_count} with light and reach", lights.len());
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = blam_render::render::render_structure::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly), &BaboonH4Host);
        println!("ca_rattler forward: {} spots drawn, {} duplicates; {} screen-space lights", part.stats.forward_spots, part.stats.forward_duplicates, part.stats.lights);
        assert!(forward_count > 0, "ca_rattler's stli holds one Dynamic artistic spot that is not screen-space");
        let forward = part.forward.as_ref().expect("forward spots dressed");
        assert_eq!(forward.spots.len(), drawn_count, "every forward spot with light and reach kept");
        assert!(part.stats.forward_spots > 0 && part.stats.forward_duplicates > 0);
        for &i in forward.reached.iter().flatten() {
            let instance = &scene.scene.instances[i as usize];
            assert!(instance.tags.intersects(FORWARD_SELECT) && instance.tags.intersects(DrawableTags::RIG));
            let mesh = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            assert!(mesh.parts.iter().any(|p| scene.scene.materials[p.material.0 as usize].passes.pass(SPOTLIGHT, blam_render::render_methods::render_method_submit::VertexKind::World).is_some()));
        }
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        for b in &mut assembly.bsps {
            for light in &mut b.lights {
                light.definition.screenspace = true;
                light.screen_space = true;
            }
        }
        let mut bare = blam_render::render::render_structure::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, Some(&assembly), &BaboonH4Host);
        assert!(control.forward.is_none() && control.stats.forward_duplicates == 0, "the control: every light screen-space");
    }

    /// With the Halo 4 kit and a GPU: from above a `ca_rattler` forward spot
    /// looking along it, the forward stage changes the picture (against the
    /// frame without it) at one of up to six spots (the kit has one). The
    /// control: the stage with nothing visible must agree with the frame
    /// without it (≤ 4 px).
    #[test]
    fn rattler_forward_spots_change_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::harness::device;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_stages::StageView;
        let Some(loaded) = load_halo4("levels\\dlc\\ca_rattler\\ca_rattler", "rattler_forward_spots_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_rattler: {:?}", halo4.stats);
        let forward = halo4.forward.as_ref().expect("ca_rattler has a forward spot");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| s.name != "forward lights");
        let empty = |frame: &mut FrameDesc, view: &blam_sim::render::render_view::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name == "forward lights") {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let lit: Vec<usize> = (0..forward.spots.len()).filter(|&k| !forward.reached[k].is_empty()).collect();
        let step = (lit.len() / 6).max(1);
        let mut best = 0;
        for &k in lit.iter().step_by(step).take(6) {
            const SIZE: [u32; 2] = [640, 360];
            let spot = &forward.spots[k];
            let back = 0.25 * spot.end;
            let at: [f32; 3] = std::array::from_fn(|i| spot.position[i] - spot.forward[i] * back + if i == 2 { 0.5 } else { 0.0 });
            let target: [f32; 3] = std::array::from_fn(|i| spot.position[i] + spot.forward[i] * spot.end * 0.5);
            let camera = camera_at(at, target);
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let bare = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &bare), differing(&control, &bare));
            println!("  spot {k} (stli {}) at {:?}: changes {changed} px; the empty stage {agreed} px", spot.instance, spot.position);
            assert!(agreed <= 4, "an empty forward stage changed the picture ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw a forward spot change the picture (best {best} px)");
    }


    /// A camera outside `part`'s sphere looking at its centre, and one at
    /// the same place turned away.
    fn volume_fog_cameras(part: &blam_render::sky_atm::volume_fog_halo4::H4VolumeFogPart) -> [blam_sim::camera::flying_camera::FlyingCamera; 2] {
        let c = part.sphere.center;
        let back = part.sphere.radius.max(1.0) * 1.6;
        let at = [c[0] - back * 0.8, c[1] - back * 0.6, c[2] + back * 0.15];
        let away: [f32; 3] = std::array::from_fn(|k| 2.0 * at[k] - c[k]);
        [camera_at(at, c), camera_at(at, away)]
    }

    /// With the Halo 4 kit: `ca_rattler` (its vista BSP's
    /// `ca_rattler_volume_fog_01`, the atmosphere's volume fog 0.2) dresses
    /// its volume-fog instances, and a camera framing one draws stage 10's
    /// clear, the part's depth pass, its overlap fix and stencil zero, the
    /// downsample and blur, and the apply, the apply reading surface 58.
    /// The control: the camera turned away frames no part, and draws none.
    #[test]
    fn rattler_dresses_its_volume_fog() {
        let Some(loaded) = load_halo4("levels\\dlc\\ca_rattler\\ca_rattler", "rattler_dresses_its_volume_fog") else { return };
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_rattler: {:?}", halo4.stats);
        for note in halo4.notes.iter().filter(|n| n.contains("volume fog")).take(10) {
            println!("NOTE {note}");
        }
        assert!(halo4.stats.volume_fog_parts > 0, "no volume-fog instance dressed");
        let fog = halo4.volume_fog.as_ref().expect("ca_rattler's volume fog builds");
        assert!(!fog.parts.is_empty());
        let [toward, away] = volume_fog_cameras(&fog.parts[0]);
        let view = toward.view([640, 360]);
        let blended = fog.blended(&view, None);
        println!("  part 0 {:?}; blended {blended:?}", fog.parts[0].sphere);
        assert!(blended.intensity > 0.0, "the start atmosphere has no volume fog");
        let drawn = fog.stages(&view, None);
        let names: Vec<&str> = drawn.volumes.iter().map(|s| s.name).collect();
        println!("  {} parts ({} inside): {names:?}", drawn.parts, drawn.inside);
        assert!(drawn.parts >= 1);
        assert_eq!(names.first(), Some(&"volume fog clear"));
        assert_eq!(names.iter().filter(|n| **n == "volume fog depth").count(), drawn.parts);
        assert_eq!(names.iter().filter(|n| **n == "volume fog overlap fix").count(), drawn.parts);
        assert_eq!(names.iter().filter(|n| **n == "volume fog stencil").count(), drawn.inside);
        assert_eq!(&names[names.len() - 3..], &["volume fog downsample", "volume fog blur across", "volume fog blur down"]);
        // The apply sorts among the transparents (`QueueVolumeFog`): one of
        // its two quads answers the sorted list, at the nearest part's
        // distance; it is no stage of its own.
        use blam_render::render::views::render_player_view_halo4::TRANSPARENT;
        use blam_render::render_methods::render_method_submit::MaterialPasses;
        use blam_render::render_methods::render_method_submit::VertexKind;
        let sorted = fog.sorted.as_ref().expect("the apply's sorted quads");
        let answering = |s: &blam_render::sky_atm::volume_fog_halo4::VolumeFogSorted| [s.tested.pass(TRANSPARENT, VertexKind::World).is_some(), s.untested.pass(TRANSPARENT, VertexKind::World).is_some()];
        assert!(drawn.apply.is_none(), "the apply is sorted, not a stage");
        assert_eq!(answering(sorted).iter().filter(|&&a| a).count(), 1, "one depth mode's quad answers the sorted list");
        let none = fog.stages(&away.view([640, 360]), None);
        assert!(none.volumes.is_empty() && none.apply.is_none(), "the turned camera frames {} parts", none.parts);
        assert_eq!(answering(sorted), [false, false], "the control: the turned camera queues no apply");
        let frame = &halo4.frame;
        assert_eq!(frame.targets.get(fog.base() as usize).map(|t| t.name), Some("volume_fog"));
    }

    /// The eyes the volume-fog gate tries around `part` (centre `c`, radius
    /// `r`), each looking at `c`: above it looking down (`c + r·(−0.5, −0.3,
    /// 1.5)`), and 1.6 r out on `(±0.8, ±0.6, 0.15)` (the first is
    /// [`volume_fog_cameras`]' eye). A canyon part's side eyes can sit in
    /// rock, where every fog face fails the depth test.
    fn volume_fog_eyes(part: &blam_render::sky_atm::volume_fog_halo4::H4VolumeFogPart) -> Vec<(&'static str, [f32; 3])> {
        let c = part.sphere.center;
        let r = part.sphere.radius.max(1.0);
        let at = |scale: f32, d: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| c[k] + scale * r * d[k]) };
        vec![
            ("above", at(1.0, [-0.5, -0.3, 1.5])),
            ("side −x −y", at(1.6, [-0.8, -0.6, 0.15])),
            ("side +x −y", at(1.6, [0.8, -0.6, 0.15])),
            ("side −x +y", at(1.6, [-0.8, 0.6, 0.15])),
            ("side +x +y", at(1.6, [0.8, 0.6, 0.15])),
        ]
    }

    /// With the Halo 4 kit and a GPU: from cameras framing `ca_rattler`'s
    /// volume-fog instances (several eyes per part, one above it looking
    /// down), the volume fog changes the picture. The control, per camera:
    /// stage 10 with no part drawn (clear, downsample, blur) and the apply
    /// kept must equal the frame without volume fog (≤ 4 px): the apply
    /// draws only what the parts laid in surface 57. From the best eye,
    /// surface 57 is read back and its largest R and G printed: both 0 means
    /// the parts' depth pass drew nothing (occluded or no pass), G ≥ R
    /// everywhere that the faces drawn give `R − G ≤ 0` (alpha 0).
    #[test]
    fn rattler_volume_fog_changes_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::render::render_view::View;
        use blam_render::harness::device;
        use blam_render::render::render_stages::StageDesc;
        let Some(loaded) = load_halo4("levels\\dlc\\ca_rattler\\ca_rattler", "rattler_volume_fog_changes_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let fog = halo4.volume_fog.as_ref().expect("ca_rattler's volume fog builds");
        println!("ca_rattler: {} volume-fog parts ({} left out)", fog.parts.len(), halo4.stats.volume_fog_left_out);
        let is_fog = |name: &str| name.starts_with("volume fog");
        let insert = |frame: &mut FrameDesc, volumes: Vec<StageDesc>, apply: Option<StageDesc>| {
            frame.stages.retain(|s| !is_fog(s.name));
            let at = frame.stages.iter().position(|s| s.name == "static lighting").unwrap_or(frame.stages.len());
            for (k, stage) in volumes.into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
            if let Some(apply) = apply {
                let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
                frame.stages.insert(at, apply);
            }
        };
        let with = |frame: &mut FrameDesc, view: &View| {
            let drawn = fog.stages(view, None);
            insert(frame, drawn.volumes, drawn.apply);
        };
        let without = |frame: &mut FrameDesc, _: &View| frame.stages.retain(|s| !is_fog(s.name));
        let no_parts = |frame: &mut FrameDesc, view: &View| {
            let drawn = fog.stages(view, None);
            let kept = drawn.volumes.into_iter().filter(|s| !matches!(s.name, "volume fog stencil" | "volume fog depth" | "volume fog overlap fix")).collect();
            insert(frame, kept, drawn.apply);
        };
        // Only the parts' passes, no fix (what the depth pass alone lays in
        // surface 57).
        let depth_only = |frame: &mut FrameDesc, view: &View| {
            let drawn = fog.stages(view, None);
            let kept = drawn.volumes.into_iter().filter(|s| !matches!(s.name, "volume fog overlap fix")).collect();
            insert(frame, kept, drawn.apply);
        };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        // The apply draws in the sorted transparents from its quads in the
        // visible set: without volume fog, they are left out.
        let sorted = fog.sorted.as_ref().expect("the apply's sorted quads");
        let unfogged = |i: u32| i != sorted.tested_quad && i != sorted.untested_quad;
        const SIZE: [u32; 2] = [640, 360];
        let mut best = (0, None);
        for (k, part) in fog.parts.iter().enumerate().take(4) {
            for (name, eye) in volume_fog_eyes(part) {
                let camera = camera_at(eye, part.sphere.center);
                let view = camera.view(SIZE);
                let framed = fog.stages(&view, None);
                let d = (0..3).map(|i| (eye[i] - part.sphere.center[i]).powi(2)).sum::<f32>().sqrt();
                let (on, stats) = level_shot_with_stats(&loaded, camera, &with, &all, &mut caches, SIZE);
                let (off, off_stats) = level_shot_with_stats(&loaded, camera, &without, &unfogged, &mut caches, SIZE);
                let control = level_shot(&loaded, camera, &no_parts, &all, &mut caches, SIZE);
                let (changed, agreed) = (differing(&on, &off), differing(&control, &off));
                println!(
                    "  part {k} (instance {}) {:?}, eye {name} {eye:?} ({} the sphere, {d:.1} wu): {} parts framed ({} inside); volume fog changes {changed} px; no parts {agreed} px; with: {}; without: {} parts without pass",
                    part.instance,
                    part.sphere,
                    if d <= part.sphere.radius { "inside" } else { "outside" },
                    framed.parts,
                    framed.inside,
                    stats_line(&stats),
                    off_stats.parts_without_pass
                );
                assert!(agreed <= 4, "the apply changed the picture with no part drawn ({agreed} px, part {k} eye {name})");
                if changed >= best.0 || best.1.is_none() {
                    best = (changed, Some(camera));
                }
            }
        }
        if let Some(camera) = best.1 {
            // Surface 57 from the best eye: with the fix, and from the depth
            // pass alone.
            for (label, edit) in [("with the fix", &with as &dyn Fn(&mut FrameDesc, &View)), ("depth pass alone", &depth_only)] {
                let rg = level_frame_target_rg(&loaded, camera, edit, &mut caches, SIZE, fog.base());
                let max_r = rg.iter().map(|t| t[0]).fold(f32::MIN, f32::max);
                let max_g = rg.iter().map(|t| t[1]).fold(f32::MIN, f32::max);
                let lit = rg.iter().filter(|t| t[0] != 0.0 || t[1] != 0.0).count();
                let positive = rg.iter().filter(|t| t[0] - t[1] > 0.0).count();
                println!("  surface 57 from the best eye ({label}): {} texels, {lit} not 0, {positive} with R > G; max R {max_r}, max G {max_g}", rg.len());
            }
        }
        let best = best.0;
        assert!(best >= 200, "no camera saw the volume fog change the picture (best {best} px)");
    }

    /// With the Halo 4 kit (GPU): `ca_canyon`'s shadowed screen-space spots
    /// (G-H4f) draw their maps. From beside a spot, looking into its pool,
    /// the frame with that spot's casters (and no other spot's) differs from
    /// the frame whose maps hold none (cleared to 1: every pixel lit). The
    /// control: the camera turned away changes ≤ 4 px.
    #[test]
    fn canyon_light_shadows_change_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::harness::device;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_stages::StageView;
        use std::sync::atomic::Ordering;
        let Some(loaded) = load_halo4("levels\\multi\\ca_canyon\\ca_canyon", "canyon_light_shadows_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_canyon: {} lights, {} shadowed", halo4.stats.lights, halo4.stats.shadowed_lights);
        for note in halo4.notes.iter().filter(|n| n.starts_with("light")).take(10) {
            println!("NOTE {note}");
        }
        let shadows = halo4.light_shadows.as_ref().expect("ca_canyon has shadowed spots");
        assert!(shadows.lights.iter().any(|l| !l.mirrors.is_empty()), "no shadowed spot reaches a caster");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let none = |_: &mut FrameDesc, _: &blam_sim::render::render_view::View| {};
        let all = |_: u32| true;
        const SIZE: [u32; 2] = [640, 360];
        let mut best = 0;
        for light in shadows.lights.iter().filter(|l| !l.mirrors.is_empty()).take(6) {
            let (p, d) = (light.position, light.forward);
            let r = light.sphere.radius;
            // Beside and behind the light, looking into its pool.
            let side = if d[2].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
            let eye: [f32; 3] = std::array::from_fn(|k| p[k] - d[k] * 0.2 * r + side[k] * 0.3 * r);
            let target: [f32; 3] = std::array::from_fn(|k| p[k] + d[k] * 0.5 * r);
            let away: [f32; 3] = std::array::from_fn(|k| 2.0 * eye[k] - target[k]);
            // "With" draws this light's casters only: the other shadowed
            // spots' maps hold none (cleared to 1, lit), as in "without".
            // So the pair differs by this light's shadow alone, and a turned
            // camera that frames another spot's pool (the first run's
            // control: 1070 px with 3 spots framed, the spot at x ≈ 23.6
            // lighting what the camera turned from x ≈ 10.4 looks at) does
            // not count that spot's shadow against this one.
            let own = light.quad;
            let only_this = move |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| {
                // A generate stage's light is the stage after it
                // (`H4LightShadows::stages`).
                let others: Vec<usize> = frame
                    .stages
                    .windows(2)
                    .enumerate()
                    .filter(|(_, pair)| pair[0].name == "halo4 light shadow generate" && pair[1].view.as_ref().and_then(|v| v.visible.as_ref()).and_then(|v| v.instances.first()).map(|&(q, _)| q) != Some(own))
                    .map(|(i, _)| i)
                    .collect();
                for i in others {
                    let cleared = frame.stages[i].view.as_ref().map(|v| Arc::new(StageView { view: v.view, visible: Some(VisibleSet::default()), viewport: v.viewport }));
                    frame.stages[i].view = cleared;
                }
            };
            let mut pair = |camera: blam_sim::camera::flying_camera::FlyingCamera| {
                shadows.casters_shown.store(true, Ordering::Relaxed);
                let with = level_shot(&loaded, camera, &only_this, &all, &mut caches, SIZE);
                shadows.casters_shown.store(false, Ordering::Relaxed);
                let without = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
                shadows.casters_shown.store(true, Ordering::Relaxed);
                (differing(&with, &without), shadows.visible(&camera.view(SIZE)).len())
            };
            let (changed, seen) = pair(camera_at(eye, target));
            let (control, seen_away) = pair(camera_at(eye, away));
            println!(
                "  shadowed spot at {p:?} facing {d:?} ({} casters): changes {changed} px ({seen} spots framed); turned away {control} px ({seen_away} spots framed)",
                light.mirrors.len()
            );
            assert!(control <= 4, "a light shadow out of view changed the picture ({control} px)");
            best = best.max(changed);
        }
        assert!(best >= 100, "no camera saw a light shadow change the picture (best {best} px)");
    }

    /// With the Halo 4 kit (GPU): `ca_gore_valley`'s objects whose `.model`
    /// keeps its `impo` (G-H4g) draw it past the imposter render distance.
    /// From an eye between that distance and the begin fade (imposter alpha
    /// 1, model alpha 0: the model instance's fade culls it), the frame
    /// differs from the frame without the object imposter stage. The
    /// controls: the stage with nothing visible equals the frame without it
    /// (≤ 4 px), and from inside the imposter distance the same object shows
    /// its model (fade 1) and no imposter.
    #[test]
    fn gore_valley_object_imposters_change_the_picture() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::render::render_objects_halo4::imposters::OBJECT_IMPOSTER_STAGE;
        use blam_render::harness::device;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_visibility::instance_sphere;
        use blam_render::render::render_stages::StageView;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_object_imposters_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_gore_valley: {} objects, {} object imposters, {} cleared", halo4.stats.objects, halo4.stats.object_imposters, halo4.stats.object_imposters_cleared);
        for note in halo4.notes.iter().filter(|n| n.contains("imposter")).take(12) {
            println!("NOTE {note}");
        }
        let imposters = halo4.object_imposters.as_ref().expect("ca_gore_valley has object imposters");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let without = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| s.name != OBJECT_IMPOSTER_STAGE);
        let empty = |frame: &mut FrameDesc, view: &blam_sim::render::render_view::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name == OBJECT_IMPOSTER_STAGE) {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        const SIZE: [u32; 2] = [640, 360];
        let step = (imposters.entries.len() / 6).max(1);
        let mut best = 0;
        for entry in imposters.entries.iter().step_by(step).take(6) {
            let (c, r, lod) = (entry.sphere.center, entry.sphere.radius, entry.lod);
            // The plain case: the default policy, the imposter distance short
            // of the begin fade and wider than the 2 wu band.
            if lod.policy != blam_sim::objects::object_lod_halo4::Halo4ImposterPolicy::Default || lod.begin_fade <= lod.imposter_render + 0.5 || lod.imposter_render < 3.0 {
                continue;
            }
            let dd = lod.imposter_render + 0.25 * (lod.begin_fade - lod.imposter_render);
            let near_dd = (lod.imposter_render - 2.5).max(0.0);
            // LOD distances are world distances (less the radius) times the
            // collection's LOD (the view's field of view, not its place).
            let lod_scale = blam_sim::visibility::visibility_collection::collection_lod_scale(&camera_at([c[0] + 1.0, c[1], c[2]], c).view(SIZE));
            for d in [[-0.55f32, -0.35, 0.76], [0.6, -0.5, 0.62], [-0.3, 0.7, 0.65]] {
                let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                let eye: [f32; 3] = std::array::from_fn(|k| c[k] + d[k] / length * (dd / lod_scale + r));
                let near: [f32; 3] = std::array::from_fn(|k| c[k] + d[k] / length * (near_dd / lod_scale + r));
                let (far_view, near_view) = (camera_at(eye, c).view(SIZE), camera_at(near, c).view(SIZE));
                // The hand-over on the CPU: far, the imposter whole and the
                // model's fade 0; near, the model's fade 1 and no imposter.
                let (model_far, imposter_far) = entry.alphas(&far_view);
                let (model_near, imposter_near) = entry.alphas(&near_view);
                assert!(imposter_far == 1.0 && model_far == 0.0 && model_near == 1.0 && imposter_near == 0.0, "{:?} {:?}", entry.alphas(&far_view), entry.alphas(&near_view));
                let first = entry.model_instances[0];
                let sphere = instance_sphere(&loaded.scene.scene, first).expect("the model instance's sphere");
                let fade = loaded.scene.scene.instances[first as usize].fade;
                assert_eq!((fade.alpha(&far_view, &sphere), fade.alpha(&near_view, &sphere)), (0.0, 1.0), "the model hands over");
                assert!(!imposters.visible(&near_view).iter().any(|(i, _)| *i == entry.scene), "the control: near, no imposter");
                let camera = camera_at(eye, c);
                let (with, stats) = level_shot_with_stats(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
                let bare = level_shot(&loaded, camera, &without, &all, &mut caches, SIZE);
                let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
                let (changed, agreed) = (differing(&with, &bare), differing(&control, &bare));
                println!("  object {} (scene {}) {:?} r {r}, imposter at {} begin {}: eye {eye:?} changes {changed} px; empty stage {agreed} px; {}", entry.object, entry.scene, c, lod.imposter_render, lod.begin_fade, stats_line(&stats));
                assert!(agreed <= 4, "an empty object imposter stage changed the picture ({agreed} px)");
                best = best.max(changed);
            }
        }
        assert!(best >= 50, "no camera saw an object imposter change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-2129 cameras 322 and
    /// 325 on `z11_valhalla` (bsp01 cluster 7, the base entrance): the
    /// shadowed `interior_ambient` spot (stli instance 12, inside its ceiling
    /// housing, pointing along the corridor) leaves the floor decals and the
    /// lower walls behind it unlit. The patch pixels are those the defect's
    /// unturned pixel rows (`lights::pixel_to_relative_world`, H4-LSHAPE)
    /// brighten over the frame without the light; with the turned rows they
    /// match that unlit frame. The control: the unturned rows brighten at
    /// least 200 px at each camera.
    #[test]
    fn valhalla_entrance_spot_leaves_what_is_behind_it_unlit() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        use std::sync::atomic::Ordering;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_entrance_spot_leaves_what_is_behind_it_unlit") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let shadows = halo4.light_shadows.as_ref().expect("z11_valhalla has shadowed spots");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let none = |_: &mut FrameDesc, _: &blam_sim::render::render_view::View| {};
        let unlit = |frame: &mut FrameDesc, _: &blam_sim::render::render_view::View| frame.stages.retain(|s| s.name != "halo4 shadowed light");
        // The user's viewport's aspect (2460 × 1568); the status bar gives
        // the positions, the angles are matched to the screenshots.
        const SIZE: [u32; 2] = [640, 408];
        let luminance = |p: &[u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
        for (name, at, yaw, pitch) in [("322", [83.23f32, 98.92, 4.46], -2.15f32, -0.4f32), ("325", [83.22, 98.97, 4.46], -2.0, -0.5)] {
            let camera = FlyingCamera { position: engine_point(at), yaw, pitch, fov_y: 0.0, speed: 1.0 };
            let bare = level_shot(&loaded, camera, &unlit, &all, &mut caches, SIZE);
            shadows.unturned.store(true, Ordering::Relaxed);
            let control = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
            shadows.unturned.store(false, Ordering::Relaxed);
            let fixed = level_shot(&loaded, camera, &none, &all, &mut caches, SIZE);
            let (bare, control, fixed) = (bare.as_chunks::<4>().0, control.as_chunks::<4>().0, fixed.as_chunks::<4>().0);
            let patch: Vec<usize> = (0..bare.len()).filter(|&i| luminance(&control[i]) > luminance(&bare[i]) + 24).collect();
            let lit = patch.iter().filter(|&&i| (0..3).any(|c| fixed[i][c].abs_diff(bare[i][c]) > 8)).count();
            let elsewhere = (0..bare.len()).filter(|&i| luminance(&fixed[i]) > luminance(&bare[i]) + 24).count();
            println!("  camera {name}: the unturned rows brighten {} px; turned, {lit} of them differ from the unlit frame by more than 8; the light brightens {elsewhere} px in all", patch.len());
            assert!(patch.len() >= 200, "the control: the unturned rows must brighten the patches at camera {name} ({} px)", patch.len());
            assert!(lit * 50 <= patch.len(), "camera {name}: {lit} of {} patch pixels still lit", patch.len());
        }
    }

    /// H4-WARTHOG, the user's case (f15-2129): at camera 74.19, 101.09, 4.58
    /// above the parked storm warthog, its maps go up as their stored blocks
    /// at the game's 2048 across, so the cage pillar's shading carries the
    /// normal and colour maps' own detail: its local variation (the mean
    /// step between neighbouring pixels) is above the 1024-capped decode's,
    /// the control, drawn by the same frame with the blocks switched off
    /// (this thread's `BLOCKS_OFF`; the frames differ, so the switch held).
    /// The view's texture memory goes down with them (BC blocks against
    /// RGBA8).
    #[test]
    fn valhalla_warthog_metal_draws_its_full_size_maps() {
        use blam_sim::bitmaps::bitmap_stored::BLOCKS_OFF;
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::harness::device;
        use blam_render::render::render::FRAME_PART_OFF;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_warthog_metal_draws_its_full_size_maps") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        const SIZE: [u32; 2] = [1280, 816];
        let camera = blam_sim::camera::flying_camera::FlyingCamera { position: blam_sim::structures::cluster_partitions::engine_point([74.19, 101.09, 4.58]), yaw: -1.9, pitch: -0.9, ..loaded.start_camera() };
        // The control also bypasses FRAME-PERF's per-material `bound` memo:
        // kept, it hands the control the blocks the first shot bound (build
        // 02:01: the pillar 11.275 in both; with `BABOON_FRAME_OFF=bound`,
        // 11.275 against 6.600).
        let shot = |off: bool| {
            BLOCKS_OFF.with(|cell| cell.set(off));
            FRAME_PART_OFF.set(off.then_some("bound"));
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let ldr = level_shot(&loaded, camera, &|_, _| {}, &|_| true, &mut caches, SIZE);
            FRAME_PART_OFF.set(None);
            BLOCKS_OFF.with(|cell| cell.set(false));
            (ldr, caches.textures.store.bytes())
        };
        let (blocks, blocks_bytes) = shot(false);
        let (capped, capped_bytes) = shot(true);
        // The pillar right of the windscreen, in upright rows (the frame
        // reads back upside down).
        let (x0, x1, y0, y1) = (1135usize, 1180usize, 100usize, 230usize);
        let luma = |ldr: &[u8], x: usize, y: usize| {
            let at = ((SIZE[1] as usize - 1 - y) * SIZE[0] as usize + x) * 4;
            0.2126 * f32::from(ldr[at]) + 0.7152 * f32::from(ldr[at + 1]) + 0.0722 * f32::from(ldr[at + 2])
        };
        let variation = |ldr: &[u8]| {
            let mut sum = 0.0;
            let mut count = 0.0;
            for y in y0..y1 {
                for x in x0..x1 {
                    let here = luma(ldr, x, y);
                    sum += (luma(ldr, x + 1, y) - here).abs() + (luma(ldr, x, y + 1) - here).abs();
                    count += 2.0;
                }
            }
            sum / count
        };
        let (full, half) = (variation(&blocks), variation(&capped));
        println!("pillar variation: stored blocks {full:.3}, capped decode {half:.3}; texture bytes {blocks_bytes} against {capped_bytes}");
        assert!(differing(&blocks, &capped) > 1000, "the control draws the capped decodes");
        // The requirement is the game's texel density: the maps bound at the
        // bitmap's own 2048 across (checked texel for texel by
        // `the_warthog_normal_map_uploads_as_its_stored_blocks`) put twice
        // the texels under the pillar's pixels, so its detail can only rise;
        // no margin is tuned to a run.
        assert!(full > half, "the full-size maps carry more detail on the pillar ({full:.3} against {half:.3})");
        assert!(blocks_bytes < capped_bytes, "the view's textures take less memory as blocks ({blocks_bytes} against {capped_bytes})");
    }

    /// H4-WARTHOG: a level's CPU texture memory, measured. Valhalla loaded
    /// and drawn at the user's camera holds decoded texels only where a CPU
    /// reader asked for them: the bytes resident are below the bytes its
    /// decodes declare, which the eager decode held whole (the control,
    /// counted by the same census). The census is the load's own
    /// (`TexelCensus::counting`: the texels made on this thread while it is
    /// open), so tests loading and dropping levels alongside move none of it.
    #[test]
    fn valhalla_keeps_no_capped_copies_of_its_maps() {
        use blam_sim::bitmaps::bitmap_texels::TexelCensus;
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::harness::device;
        let (census, loaded) = TexelCensus::counting(|| {
            let loaded = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_keeps_no_capped_copies_of_its_maps")?;
            let gpu = device::gpu().expect("a windowless adapter");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let camera = blam_sim::camera::flying_camera::FlyingCamera {
                position: blam_sim::structures::cluster_partitions::engine_point([74.19, 101.09, 4.58]),
                yaw: -1.9,
                pitch: -0.9,
                ..loaded.start_camera()
            };
            level_shot(&loaded, camera, &|_, _| {}, &|_| true, &mut caches, [1280, 816]);
            Some(loaded)
        });
        let Some(loaded) = loaded else { return };
        let (resident, declared) = census.read();
        println!("valhalla: {:.1} MiB of decoded texels resident, {:.1} MiB declared (the eager decode's)", resident as f64 / 1048576.0, declared as f64 / 1048576.0);
        assert!(declared > 0, "the control: the level's maps declare their decodes");
        assert!(resident < declared, "only what CPU readers asked for is decoded ({resident} of {declared} bytes)");
        drop(loaded);
    }

    /// With the Halo 4 kit and a GPU: Valhalla's materials bind no texture
    /// of another shape than their passes declare as an error. Its launch
    /// pad streams (`launchpad_tech_streams_02/03.particle`,
    /// `particle_scrolling_with_alpha_map`) give the 4-layer Palettized
    /// Texture Array `light_streaks_02` to the 2D `basemap`; the game binds
    /// the array's one TEXTURE2DARRAY view there and the `texture2D` reads
    /// its slice 0, so the preview binds layer 0 as a 2D view and notes it
    /// (`BindNote::as_the_game`), naming the bitmap and the binding. It was
    /// `error: stage transparents: texture <blocks …>\Linear #0 is a
    /// D2Array(4) texture; ...`. The control: the note is there, so the
    /// streams were drawn and the binding was made.
    #[test]
    fn valhalla_binds_no_texture_of_another_shape_as_an_error() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::harness::device;
        let Some(loaded) = load_halo4("levels\\multi\\z11_valhalla\\z11_valhalla", "valhalla_binds_no_texture_of_another_shape_as_an_error") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let camera = blam_sim::camera::flying_camera::FlyingCamera {
            position: blam_sim::structures::cluster_partitions::engine_point([74.19, 101.09, 4.58]),
            yaw: -1.9,
            pitch: -0.9,
            ..loaded.start_camera()
        };
        let (_, stats) = level_shot_with_stats(&loaded, camera, &|_, _| {}, &|_| true, &mut caches, [1280, 816]);
        println!("notes: {:?}", stats.notes);
        let shapes: Vec<&String> = stats.errors.iter().filter(|e| e.contains(" texture; its binding samples a ")).collect();
        assert!(shapes.is_empty(), "no texture of another shape than its binding, as an error: {shapes:?}");
        assert!(
            stats.notes.iter().any(|n| n.contains("fx\\bitmaps\\3d\\glows\\light_streaks_02 #0") && n.contains("basemap") && n.contains("D2Array(4)") && n.contains("layer 0")),
            "the control: the streams' array is bound as its layer 0, noted with its bitmap and binding: {:?}",
            stats.notes
        );
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-2339 camera on
    /// `z11_valhalla` (`BABOON_RIM_CAMERA` overrides it): the waterfall's
    /// drawn coverage follows its vertex alpha. The falls' instances alone
    /// (only the clear and the transparents stage run) are drawn over black
    /// and over white; under `alpha_blend` the two differ by `(1 − α)`, so
    /// `α ≈ 1 − (white − black)`, with each blend rounded to the HDR
    /// attachment's precision. At every pixel a rim
    /// triangle (one with a raw-alpha-0 vertex) covers where its
    /// interpolated vertex alpha is under 0.05, the drawn α is at most 0.15
    /// at nine pixels in ten (an overlapping layer of the sheet may cover a
    /// few). The control: loaded with every vertex opaque (`set_opaque`), α
    /// passes 0.3 at 20 of those pixels or more. On build 02:10: 17155 px,
    /// none over 0.15; the control's 14588 over 0.3. It supersedes
    /// `valhalla_waterfall_fades_at_its_rim`, retired: that test sampled
    /// three points a rim triangle against the frame without the falls, and
    /// the opaque sheet differs from what lies under it by over 10% at too
    /// few of them (its control saw the lip at 2 pixels).
    #[test]
    fn valhalla_waterfall_coverage_follows_its_vertex_alpha() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::render::render_structure_halo4::vertex_alpha_control::set_opaque;
        use blam_render::harness::device;
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::render::render_structure::InstanceOrigin;
        use blam_tags::math::matrix_math::transform_point;
        use blam_render::render::render::run_frame;
        const SCENARIO: &str = "levels\\multi\\z11_valhalla\\z11_valhalla";
        const SIZE: [u32; 2] = [738, 473];
        let aim: Vec<f32> = std::env::var("BABOON_RIM_CAMERA").map_or_else(|_| vec![89.66, 95.24, 8.0, 0.33, -0.78], |v| v.split(',').map(|n| n.trim().parse().expect("BABOON_RIM_CAMERA: x,y,z,yaw,pitch")).collect());
        // Per load: the drawn α at each near-zero pixel of the rim triangles.
        let coverage = |loaded: &blam_render::main::main_game::LoadedLevel| -> Vec<f32> {
            let gpu = device::gpu().expect("a windowless adapter");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let camera = blam_sim::camera::flying_camera::FlyingCamera { position: engine_point([aim[0], aim[1], aim[2]]), yaw: aim[3], pitch: aim[4], ..loaded.start_camera() };
            let view = camera.view(SIZE);
            // The falls' instances and their rim triangles in the world, each
            // corner with its raw vertex alpha.
            let scene = &loaded.scene;
            let mut ids = Vec::new();
            let mut triangles: Vec<[([f32; 3], f32); 3]> = Vec::new();
            for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Instance { bsp, index } = *origin else { continue };
                let Some(loaded_bsp) = loaded.level.bsps.iter().find(|b| b.index == bsp) else { continue };
                let structure = &loaded_bsp.structure;
                let Some(mesh) = structure.instances.get(usize::from(index)).and_then(|instance| instance.definition).and_then(|d| structure.definitions.get(usize::from(d))).and_then(|d| d.mesh) else { continue };
                let Some(level_mesh) = loaded_bsp.geometry.meshes.get(usize::from(mesh)) else { continue };
                let falls_material = |material| structure.materials.get(usize::from(material)).is_some_and(|m| m.path.ends_with("valhalla_water_falls"));
                if !level_mesh.parts.iter().any(|part| falls_material(part.material_index)) {
                    continue;
                }
                ids.push(i as u32);
                let transform = scene.scene.instances[i].transform;
                for part in level_mesh.parts.iter().filter(|part| falls_material(part.material_index)) {
                    let start = part.index_start as usize;
                    let end = (start + part.index_count as usize).min(level_mesh.indices.len());
                    for triangle in level_mesh.indices.get(start..end).unwrap_or(&[]).as_chunks::<3>().0 {
                        let Some(corners) = triangle.iter().map(|&v| level_mesh.vertices.get(v as usize)).collect::<Option<Vec<_>>>() else { continue };
                        if !corners.iter().any(|v| v.vert_color.i <= 0.0) {
                            continue;
                        }
                        triangles.push(std::array::from_fn(|k| (transform_point(&transform, [corners[k].position.x, corners[k].position.y, corners[k].position.z]), corners[k].vert_color.i.clamp(0.0, 1.0))));
                    }
                }
            }
            assert!(!ids.is_empty(), "z11_valhalla places no waterfall instance");
            // The falls alone over `background`, as the HDR target holds it
            // (rows stored with the view's top last).
            let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut walk).visible;
            visible.instances.retain(|(i, _)| ids.contains(i));
            let mut over = |background: f64| -> Vec<f32> {
                let mut frame = loaded.scene.frame(DebugColour::Game);
                // Resolve the level's HDR before dropping static lighting.
                let targets = SceneTargets::for_frame(gpu, SIZE, &frame);
                let expected = if gpu.packed_hdr_targets() { wgpu::TextureFormat::Rg11b10Ufloat } else { wgpu::TextureFormat::Rgba16Float };
                assert_eq!(targets.hdr.texture.format(), expected, "the waterfall blends into the level's HDR format");
                frame.stages.retain(|stage| stage.name == "clear" || stage.name == "transparents");
                // The level's "clear" clears the albedo and normal targets;
                // the HDR target is cleared by "static lighting" (dropped
                // here). Left as it was, the HDR held no background: white −
                // black read 0 and every pixel "full coverage" (02:01).
                for stage in frame.stages.iter_mut().filter(|stage| stage.name == "clear") {
                    stage.targets.color = vec![blam_render::render::render_stages::TargetRef::Hdr];
                    if let Some(clear) = stage.clear.as_mut() {
                        clear.color = Some([background, background, background, 1.0]);
                    }
                }
                for _ in 0..12 {
                    let stats = submit_level_frame(gpu, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, &mut caches, &view, encoder, &targets));
                    if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                        break;
                    }
                    caches.pipelines.wait_idle();
                }
                read_back_hdr(gpu, &targets.hdr).as_chunks::<4>().0.iter().map(|t| half_to_f32(t[1])).collect()
            };
            let (black, white) = (over(0.0), over(1.0));
            // The background took: most of the picture (no falls) reads white
            // − black = 1.
            let bare = (0..black.len()).filter(|&k| (white[k] - black[k] - 1.0).abs() < 0.01).count();
            assert!(bare * 2 >= black.len(), "only {bare} of {} pixels show the background: the clear did not reach the HDR target", black.len());
            // Every pixel centre a rim triangle covers with an interpolated
            // vertex alpha under 0.05.
            let screen = |p: [f32; 3]| -> Option<[f32; 2]> {
                let c = view.clip(p);
                (c[3] > 0.0).then(|| [(c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (1.0 + c[1] / c[3]) * 0.5 * SIZE[1] as f32])
            };
            let mut drawn = Vec::new();
            let mut covered: Vec<(usize, usize)> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for triangle in &triangles {
                let Some(points) = triangle.iter().map(|(p, _)| screen(*p)).collect::<Option<Vec<_>>>() else { continue };
                let [a, b, c] = [points[0], points[1], points[2]];
                let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
                if area.abs() < 1e-6 {
                    continue;
                }
                let lo = |k: usize| points.iter().map(|p| p[k]).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let hi = |k: usize, most: u32| (points.iter().map(|p| p[k]).fold(f32::MIN, f32::max).ceil() as i64).clamp(0, i64::from(most) - 1) as usize;
                for y in lo(1)..=hi(1, SIZE[1]) {
                    for x in lo(0)..=hi(0, SIZE[0]) {
                        let p = [x as f32 + 0.5, y as f32 + 0.5];
                        let w0 = ((b[0] - p[0]) * (c[1] - p[1]) - (c[0] - p[0]) * (b[1] - p[1])) / area;
                        let w1 = ((c[0] - p[0]) * (a[1] - p[1]) - (a[0] - p[0]) * (c[1] - p[1])) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                            continue;
                        }
                        let alpha = w0 * triangle[0].1 + w1 * triangle[1].1 + w2 * triangle[2].1;
                        let k = y * SIZE[0] as usize + x;
                        covered.push((x, y));
                        if alpha < 0.05 && seen.insert(k) {
                            drawn.push((1.0 - (white[k] - black[k])).clamp(0.0, 1.0));
                        }
                    }
                }
            }
            // Row order: the buffers hold the view's top on the last row, so
            // the rim triangles' own pixels (`1 + y`) show the falls more
            // often than their mirror images do; read top-down, it inverts.
            let shows = |k: usize| white[k] - black[k] < 0.99;
            let width = SIZE[0] as usize;
            let here = covered.iter().filter(|&&(x, y)| shows(y * width + x)).count();
            let mirrored = covered.iter().filter(|&&(x, y)| shows((SIZE[1] as usize - 1 - y) * width + x)).count();
            assert!(here > mirrored, "the falls show at {here} of their projected pixels but {mirrored} of the mirrored ones: the row order is flipped");
            drawn
        };
        let Some(loaded) = load_halo4(SCENARIO, "valhalla_waterfall_coverage_follows_its_vertex_alpha") else { return };
        let fixed = coverage(&loaded);
        drop(loaded);
        set_opaque(true);
        let control = load_halo4(SCENARIO, "valhalla_waterfall_coverage_follows_its_vertex_alpha");
        set_opaque(false);
        let opaque = coverage(&control.expect("the level loaded once"));
        let solid = |drawn: &[f32], at: f32| drawn.iter().filter(|&&a| a > at).count();
        println!(
            "z11_valhalla falls rim, near-zero vertex alpha: {} px drawn, {} over 0.15, {} over 0.3; control: {} px, {} over 0.3",
            fixed.len(),
            solid(&fixed, 0.15),
            solid(&fixed, 0.3),
            opaque.len(),
            solid(&opaque, 0.3)
        );
        assert!(solid(&opaque, 0.3) >= 20, "the control covers only {} near-zero rim pixels: the test cannot see the lip", solid(&opaque, 0.3));
        assert!(solid(&fixed, 0.15) * 10 <= fixed.len(), "{} of {} near-zero rim pixels drawn over 0.15", solid(&fixed, 0.15), fixed.len());
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-0056 camera on
    /// `z11_valhalla` (bsp01 cluster 6, (142.05, 89.55, 11.11), facing the
    /// falls at about (150, 95, 10); yaw and pitch were not given): the
    /// view's fog lifts the waterfall's column (every pixel its instances
    /// change by more than 1%) against the hazed cliff behind it. The falls
    /// (`valhalla_water_falls`, `single_pass_per_pixel` / `_per_vertex`, alpha
    /// blend) and the particle sheets fog themselves in their VS with what
    /// `render_transparents` submitted (`H4ViewAtmosphere`), the inscatter
    /// times `vs_material_blend_constant.y` (1 under `alpha_blend`:
    /// `set_alpha_blend_mode`, M `0x1408576D0`; on build 01:26 it was unset,
    /// 0, and the fog only darkened the column: 0.847 of the cliff against
    /// the control's 0.902). Over the screen-fogged rock `B_f = B·ext + I`
    /// the sheet draws `α(L·ext + I) + (1 − α)·B_f`, `α(I − L(1 − ext))`
    /// above the unfogged sheet. The control: the same view with the
    /// atmosphere off for the transparents (the user's build) must show the
    /// dark column (its mean luminance under 95% of the cliff's) — the test
    /// sees the defect. With the Fog layer hidden the transparents draw as
    /// the control does.
    #[test]
    fn valhalla_waterfall_takes_the_views_fog() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::render::views::render_player_view_halo4::atmosphere_control::set_off;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_structure::InstanceOrigin;
        const SCENARIO: &str = "levels\\multi\\z11_valhalla\\z11_valhalla";
        const SIZE: [u32; 2] = [738, 473];
        let luminance = |t: &[f32; 4]| 0.2126 * t[0] + 0.7152 * t[1] + 0.0722 * t[2];
        let Some(loaded) = load_halo4(SCENARIO, "valhalla_waterfall_takes_the_views_fog") else { return };
        // The falls' scene instances: BSP instances whose mesh draws
        // `valhalla_water_falls`.
        let scene = &loaded.scene;
        let ids: Vec<u32> = scene
            .origins
            .iter()
            .enumerate()
            .filter_map(|(i, origin)| {
                let InstanceOrigin::Instance { bsp, index } = *origin else { return None };
                let loaded_bsp = loaded.level.bsps.iter().find(|b| b.index == bsp)?;
                let structure = &loaded_bsp.structure;
                let mesh = structure.instances.get(usize::from(index))?.definition.and_then(|d| structure.definitions.get(usize::from(d)))?.mesh?;
                let level_mesh = loaded_bsp.geometry.meshes.get(usize::from(mesh))?;
                level_mesh.parts.iter().any(|part| structure.materials.get(usize::from(part.material_index)).is_some_and(|m| m.path.ends_with("valhalla_water_falls"))).then_some(i as u32)
            })
            .collect();
        assert!(!ids.is_empty(), "z11_valhalla places no waterfall instance");
        let gpu = blam_render::harness::device::gpu().expect("a windowless adapter");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let camera = blam_sim::camera::flying_camera::FlyingCamera { position: engine_point([142.05, 89.55, 11.11]), yaw: 0.6, pitch: -0.05, ..loaded.start_camera() };
        // Per path: the column's pixels and its mean luminance with and
        // without the falls.
        let exposure = loaded.scene.halo4.as_ref().expect("a Halo 4 level").lighting.exposure.clone();
        let mut measure = |off: bool, hidden: bool| -> (Vec<usize>, f32, f32) {
            set_off(off);
            exposure.set_fog_hidden(hidden);
            let with = level_hdr_kept(&loaded, camera, &|_| true, &mut caches, SIZE);
            let without = level_hdr_kept(&loaded, camera, &|i| !ids.contains(&i), &mut caches, SIZE);
            set_off(false);
            exposure.set_fog_hidden(false);
            let column: Vec<usize> = (0..with.len()).filter(|&k| (luminance(&with[k]) - luminance(&without[k])).abs() > 0.01 * luminance(&without[k]).max(1e-4)).collect();
            let mean = |picture: &[[f32; 4]]| column.iter().map(|&k| luminance(&picture[k])).sum::<f32>() / column.len().max(1) as f32;
            let (a, b) = (mean(&with), mean(&without));
            (column, a, b)
        };
        let (column, fixed_with, fixed_without) = measure(false, false);
        let (control_column, control_with, control_without) = measure(true, false);
        let (hidden_column, hidden_with, _) = measure(false, true);
        println!(
            "z11_valhalla falls at the user's camera: {} px; fogged: column {fixed_with:.5} against the cliff {fixed_without:.5} ({:.3}); control ({} px): column {control_with:.5} against {control_without:.5} ({:.3}); Fog hidden ({} px): column {hidden_with:.5}",
            column.len(),
            fixed_with / fixed_without.max(1e-9),
            control_column.len(),
            control_with / control_without.max(1e-9),
            hidden_column.len()
        );
        assert!(column.len() >= 500, "the falls cover only {} px: not the user's view of them", column.len());
        assert!(control_with < 0.95 * control_without, "the control's column is not dark ({control_with:.5} against {control_without:.5}): the test cannot see the defect");
        assert!(
            fixed_with / fixed_without.max(1e-9) > control_with / control_without.max(1e-9),
            "the view's fog does not lift the column against the cliff ({fixed_with:.5} / {fixed_without:.5}, unfogged {control_with:.5} / {control_without:.5})"
        );
        assert!(fixed_with > control_with, "the view's fog does not lift the column ({fixed_with:.5}, unfogged {control_with:.5})");
        assert!((hidden_with - control_with).abs() <= 1e-3 * control_with, "with the Fog layer hidden the falls keep fog ({hidden_with:.5}, unfogged {control_with:.5})");
    }

    /// With the Halo 4 kit and a GPU, at the user's f15-2339 camera on
    /// `m020` (zone set Initial, `01_crater` cluster 0, the burning wreck):
    /// the rock blend overlays (`mp_scurve_rock_blend`,
    /// `srf_blinn_vertalpha_height`, alpha blend) sit 1 cm above the crater's
    /// ground and debris and show only where their raw `vertex color` red
    /// passes the colour map's height mask (`out_alpha = saturate((vertex
    /// alpha - (1 - height)) / threshold_softness)`). The overlays darken
    /// (luminance against the frame without their instances, by more than
    /// 10%) at most half the pixels the control's do. The control: the level
    /// loaded with every vertex opaque, as the user's build drew it (the flat
    /// dark shards), must change the picture at 50 of their vertices' pixels
    /// or more (with build 00:40: 12,839 px darkened against 39,886).
    #[test]
    fn m020_rock_blend_overlays_cut_by_vertex_alpha() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::render::render_structure_halo4::vertex_alpha_control::set_opaque;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_structure::InstanceOrigin;
        use blam_tags::math::matrix_math::transform_point;
        const SCENARIO: &str = "environments\\solo\\m020\\m020";
        const SIZE: [u32; 2] = [737, 472];
        let luminance = |t: &[f32; 4]| 0.2126 * t[0] + 0.7152 * t[1] + 0.0722 * t[2];
        // The overlays' scene instances and, per instance, its vertices with
        // raw red 0 in the world.
        let overlays = |loaded: &blam_render::main::main_game::LoadedLevel| -> Vec<(u32, Vec<[f32; 3]>)> {
            let scene = &loaded.scene;
            let mut found = Vec::new();
            for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Instance { bsp, index } = *origin else { continue };
                let Some(loaded_bsp) = loaded.level.bsps.iter().find(|b| b.index == bsp) else { continue };
                let structure = &loaded_bsp.structure;
                let Some(mesh) = structure.instances.get(usize::from(index)).and_then(|instance| instance.definition).and_then(|d| structure.definitions.get(usize::from(d))).and_then(|d| d.mesh) else { continue };
                let Some(level_mesh) = loaded_bsp.geometry.meshes.get(usize::from(mesh)) else { continue };
                let is_blend = level_mesh.parts.iter().any(|part| structure.materials.get(usize::from(part.material_index)).is_some_and(|m| m.path.ends_with("mp_scurve_rock_blend")));
                if !is_blend {
                    continue;
                }
                let transform = scene.scene.instances[i].transform;
                let cut = level_mesh.vertices.iter().filter(|v| v.vert_color.i <= 0.0).map(|v| transform_point(&transform, [v.position.x, v.position.y, v.position.z])).collect();
                found.push((i as u32, cut));
            }
            found
        };
        // At each cut vertex's pixel, the overlays' change: |with − without|
        // over without; and the pixels they darken by more than 10%.
        let cut_changes = |loaded: &blam_render::main::main_game::LoadedLevel| -> (usize, Vec<f32>) {
            let gpu = blam_render::harness::device::gpu().expect("a windowless adapter");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let camera = blam_sim::camera::flying_camera::FlyingCamera { position: engine_point([50.96, -11.55, 28.91]), yaw: -0.93, pitch: -0.5, ..loaded.start_camera() };
            let found = overlays(loaded);
            assert!(!found.is_empty(), "m020 places no rock blend overlay");
            let ids: Vec<u32> = found.iter().map(|(i, _)| *i).collect();
            let with = level_hdr_kept(loaded, camera, &|_| true, &mut caches, SIZE);
            let without = level_hdr_kept(loaded, camera, &|i| !ids.contains(&i), &mut caches, SIZE);
            let change = |k: usize| (luminance(&with[k]) - luminance(&without[k])).abs() / luminance(&without[k]).max(1e-3);
            let darkened = (0..with.len()).filter(|&k| luminance(&with[k]) < 0.9 * luminance(&without[k])).count();
            let view = camera.view(SIZE);
            let mut changes = Vec::new();
            for (_, cut) in &found {
                for &p in cut {
                    let c = view.clip(p);
                    if c[3] <= 0.0 {
                        continue;
                    }
                    // `level_hdr_kept`'s rows are the target's: the view's top on the last row.
                    let (x, y) = ((c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (1.0 + c[1] / c[3]) * 0.5 * SIZE[1] as f32);
                    if !(0.0..SIZE[0] as f32).contains(&x) || !(0.0..SIZE[1] as f32).contains(&y) {
                        continue;
                    }
                    changes.push(change(y as usize * SIZE[0] as usize + x as usize));
                }
            }
            (darkened, changes)
        };
        let Some(loaded) = load_halo4(SCENARIO, "m020_rock_blend_overlays_cut_by_vertex_alpha") else { return };
        let (darkened, fixed) = cut_changes(&loaded);
        drop(loaded);
        set_opaque(true);
        let control = load_halo4(SCENARIO, "m020_rock_blend_overlays_cut_by_vertex_alpha");
        set_opaque(false);
        let (control_darkened, opaque) = cut_changes(&control.expect("the level loaded once"));
        assert_eq!(fixed.len(), opaque.len(), "both loads see the same cut vertices");
        // The cut pixels where the old path draws the shard.
        let shard: Vec<usize> = (0..opaque.len()).filter(|&k| opaque[k] > 0.1).collect();
        let kept = shard.iter().filter(|&&k| fixed[k] > 0.1).count();
        println!(
            "m020 rock blend: {darkened} px darkened by over 10% ({control_darkened} opaque); {} cut vertices in view, the control's shard at {}, of which {kept} still drawn",
            fixed.len(),
            shard.len()
        );
        assert!(shard.len() >= 50, "the control draws the shards at only {} cut pixels: the test cannot see them", shard.len());
        // Two gates: the overlays' cover, and the cut vertices' own pixels
        // (read at the target's rows: build 01:51, 23 of the control's 248
        // still drawn; the mirrored rows read before gave 198 of 552).
        assert!(darkened * 2 <= control_darkened, "the overlays still darken {darkened} px of the control's {control_darkened}: not cut by their vertex alpha");
        assert!(kept * 5 <= shard.len(), "{kept} of {} cut pixels still draw the shard", shard.len());
    }

    /// With the Halo 4 kit: `ca_gore_valley`'s bloom curve reads its colour
    /// grading lookup's alpha (`gore_16_color_grading`, 16³; its alpha is
    /// the graded colour's Rec. 601 luma) through the stage's constants, as
    /// 159's graded packed-HDR technique 9 and its RGBA variant. The
    /// control, the level dressed without an assembly, has no bloom.
    #[test]
    fn gore_valley_bloom_curve_reads_its_grading_lookup() {
        use blam_render::render::render_stages::StageKind;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &provider);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo4, definitions_root, kit_root: None };
        let mut scene = blam_render::render::render_structure::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly), &BaboonH4Host);
        let curve = part.frame.stages.iter().find(|s| s.name == "halo4 bloom curve").expect("the bloom curve");
        let StageKind::FullScreenByHdr { rgba, packed, constants: Some(constants), .. } = &curve.kind else {
            panic!("both HDR bloom curves read the grading lookup: {:?}", curve.kind);
        };
        assert_ne!(rgba, packed, "technique 159/9 uses a distinct packed HDR shader");
        assert!([rgba, packed].iter().all(|&&id| part.frame.shaders.iter().any(|shader| shader.id() == id)), "both curve shaders are registered with the level");
        // The camera can now bind two LUTs. After the settings row and
        // two three-row slot descriptors, slot 0 starts at texel zero.
        assert_eq!(constants[0][3], 1.0, "one successfully bound grading lookup");
        assert_eq!(constants[1], [16.0, 16.0, 16.0, 0.0]);
        assert_eq!(constants[2], [15.0 / 16.0, 15.0 / 16.0, 15.0 / 16.0, 1.0]);
        let words: Vec<u32> = constants[7..].iter().flatten().map(|&w| w as u32).collect();
        let alpha = |k: usize| ((words[k / 3] >> ((k % 3) * 8)) & 255) as u8;
        // The kit's texels (x fastest): black 0, white 254, (5, 10, 3) 143.
        assert_eq!((alpha(0), alpha(4095), alpha(5 + 10 * 16 + 3 * 256)), (0, 254, 143), "{} constants rows", constants.len());
        let mut bare = blam_render::render::render_structure::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, None, &BaboonH4Host);
        assert!(!control.frame.stages.iter().any(|s| s.name == "halo4 bloom curve"), "control: no camera fx, no bloom");
    }

    /// H4-EXPOSURE: settle `loaded`'s exposure at `camera` (`Halo4Part::
    /// settle_exposure` over drawn frames and their exposure surface), with
    /// the shot at the fixed hold and the settled one written to
    /// `BABOON_H4_EXPOSURE_OUT` when set. The settled stops.
    fn settle_at(loaded: &blam_render::main::main_game::LoadedLevel, caches: &mut blam_render::cache::ResourceCaches, name: &str, camera: blam_sim::camera::flying_camera::FlyingCamera) -> f32 {
        use blam_render::render::camera_fx_settings::read_exposure;
        use blam_render::harness::device;
        let gpu = device::gpu().expect("a windowless adapter");
        let part = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let size = [640, 360];
        let all = |_: u32| true;
        if let Ok(mut meter) = part.exposure_meter.lock() {
            *meter = None;
        }
        let held = level_shot(loaded, camera, &|_, _| {}, &all, caches, size);
        let held_stops = part.lighting.exposure.stops();
        let settled = part
            .settle_exposure(|e| {
                let (targets, frame, _) = render_level_shot(loaded, camera, &|_, _| {}, &all, caches, size);
                let measured = read_exposure(gpu, caches, &frame, &targets);
                println!("  {name}: drawn at {e:.3} stops, the surface reads {measured:?}");
                measured
            })
            .expect("an auto level settles");
        let shot = level_shot(loaded, camera, &|_, _| {}, &all, caches, size);
        println!("{name}: held {held_stops:.3} stops, settled {settled:.3}, view {:.3}", part.lighting.exposure.stops());
        if let Some(dir) = std::env::var("BABOON_H4_EXPOSURE_OUT").ok().map(std::path::PathBuf::from) {
            let _ = std::fs::create_dir_all(&dir);
            for (tag, pixels) in [("held", held), ("settled", shot)] {
                if let Some(picture) = image::RgbaImage::from_raw(size[0], size[1], pixels) {
                    let _ = picture.save(dir.join(format!("{name}_{tag}.png")));
                }
            }
        }
        settled
    }

    /// H4-EXPOSURE (`games::halo4::exposure`), with the Halo 4 kit and a
    /// GPU. `ca_gore_valley`'s camera fx (`ca_gore_valley.camera_fx_settings`:
    /// auto, `[−0.5, 1.25]`, brightness stored 0.5 under `fixed2!`, so
    /// 0.5 − 7.9657841 stops after Halo 4's postprocess; `maximum change`
    /// 0.5, relative) settles a dark interior (the military side's spawn
    /// room) brighter than the fixed hold (the starting target clamped: 0)
    /// and inside its clamp. The control: the starting camera's sunlit snow
    /// stays at the minimum.
    #[test]
    fn gore_valley_auto_exposure_settles_by_the_light() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_auto_exposure_settles_by_the_light") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let part = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        let fx = part.camera_fx.as_ref().expect("an assembled level has its camera fx");
        let values = fx.values(None);
        let rule = fx.exposure_rule(None);
        println!("ca_gore_valley exposure {:?}, sensitivity {}, rule {rule:?}", values.exposure, values.exposure_sensitivity);
        assert!(values.exposure.auto && part.exposure_stages.is_some(), "an auto level with its exposure surface");
        assert!((values.exposure.brightness - (0.5 - 7.965_784)).abs() < 1e-4, "Halo 4's postprocess: the stored brightness less 7.9657841, not log2 of it");
        assert_eq!(rule, blam_sim::render::camera_fx_settings_halo4::H4ExposureRule { max_change: 0.5, relative: true });
        let (lo, hi) = (values.exposure.min, values.exposure.max);
        let fixed = values.stops();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let dark = settle_at(&loaded, &mut caches, "gore_valley_interior", FlyingCamera { position: engine_point([-20.0, 19.0, -1.0]), yaw: std::f32::consts::PI, pitch: 0.0, fov_y: 1.0, speed: 1.0 });
        let bright = settle_at(&loaded, &mut caches, "gore_valley_snow", FlyingCamera { position: engine_point([-29.86, -2.83, -2.1]), yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 });
        assert!(dark > fixed + 0.1 && dark <= hi + 1e-4, "the interior settles brighter than the fixed {fixed} and inside [{lo}, {hi}]: {dark}");
        assert!((bright - lo).abs() < 1e-3, "control: the sunlit snow holds the minimum {lo}: {bright}");
    }

    /// H4-EXPOSURE through H2AMP, with the H2AMP kit and a GPU:
    /// `ca_zanzibar`'s camera fx (`post_fx\zanzibar_default_camera`: auto,
    /// `[0, 1.5]`, `maximum change` 0.1, relative) settles the base's dark
    /// interior room brighter than the fixed hold (0) and inside its clamp;
    /// the control, the starting camera on the sunlit beach, holds the
    /// minimum 0.
    #[test]
    fn zanzibar_auto_exposure_settles_by_the_light() {
        use blam_render::main::main_game::LevelRequest;
        use blam_render::main::main_game::load_level;
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::harness::device;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let Some(gpu) = device::gpu_for("zanzibar_auto_exposure_settles_by_the_light") else { return };
        let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_zanzibar\\ca_zanzibar".to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_zanzibar loads");
        let part = loaded.scene.halo4.as_ref().expect("Halo 4 frame");
        let fx = part.camera_fx.as_ref().expect("camera fx");
        let values = fx.values(None);
        println!("ca_zanzibar exposure {:?}, rule {:?}", values.exposure, fx.exposure_rule(None));
        assert!(values.exposure.auto && part.exposure_stages.is_some(), "an auto level with its exposure surface");
        let (lo, hi) = (values.exposure.min, values.exposure.max);
        let fixed = values.stops();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let dark = settle_at(&loaded, &mut caches, "zanzibar_interior", FlyingCamera { position: engine_point([25.0, 0.0, 2.0]), yaw: std::f32::consts::PI, pitch: 0.0, fov_y: 1.0, speed: 1.0 });
        let start = loaded.start_camera();
        let bright = settle_at(&loaded, &mut caches, "zanzibar_beach", start);
        assert!(dark > fixed + 0.1 && dark <= hi + 1e-4, "the interior settles brighter than the fixed {fixed} and inside [{lo}, {hi}]: {dark}");
        assert!((bright - lo).abs() < 1e-3, "control: the sunlit beach holds the minimum {lo}: {bright}");
    }
}
