//! Halo 4's object frame is blam-render's (`render::views::object_view_halo4`);
//! Baboon keeps its gate against the GL preview, which reads through
//! Baboon's kit harness.

/// The gate: Halo 4 objects drawn by the GL preview and by this frame from
/// the same loaded frame and camera, in the plain look (the object's Halo 4
/// lights, cheap lights, flares, tracers, particles, gen3 effects and screen
/// effects dropped from both; no
/// bloom, shadow or camo), compared pixel by pixel as B-5's and R-B's gates
/// compare: a pixel matches when every channel is within one 8-bit step;
/// over the pixels either picture draws at least [`DRAWN_MATCH`] must match.
/// The control, which must fail it, is the frame from a camera turned 0.3
/// radians.
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use blam_render::render::views::object_view_halo4::*;
    #[allow(unused_imports)]
    use blam_render::gpu_particle::light_volume_gpu_halo4::H4LightVolume as _;
    #[allow(unused_imports)]
    use std::collections::HashMap;
    #[allow(unused_imports)]
    use std::sync::Arc;
    #[allow(unused_imports)]
    use blam_tags::bitmap::SubresourceOrder;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo4::H4BloomChain;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo4::H4BloomSettings;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo4::bloom_result;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo4::bloom_targets;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::ALBEDO_DECAL;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::FRINGE;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::H4_SKINNED_STRIDE;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::H4Material;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::H4ObjectValues;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::LIT;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::h4_skinned_layout;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo4::tangent_sign;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo4::H4BloomCurve;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo4::OBJECT_BLOOM;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo4::h4_object_bloom_chain;
    #[allow(unused_imports)]
    use blam_render::render::render_objects_halo4::active_camo::{H4ObjectCamo, H4ObjectLevel, camo_globals, camo_target};
    #[allow(unused_imports)]
    use blam_render::gpu_particle::particle_block_halo4::H4ObjectParticles;
    #[allow(unused_imports)]
    use blam_render::gpu_particle::particle_block_halo4::object_particle_stage;
    #[allow(unused_imports)]
    use blam_render::render::render_lens_flares_halo4::{FLARE_STAGE, H4ObjectFlares, add_flares};
    #[allow(unused_imports)]
    use blam_render::render::render_holograms_halo4::{H4ObjectHolograms, hologram_targets};
    #[allow(unused_imports)]
    use blam_render::render::render_lights_halo4::screen::object_view::H4ObjectLights;
    #[allow(unused_imports)]
    use blam_render::render::render_lights_halo4::screen::object_view::lights_stage;
    #[allow(unused_imports)]
    use blam_render::render::render_lightmap_shadows_halo4::H4SelfShadow;
    #[allow(unused_imports)]
    use blam_render::render::render_lightmap_shadows_halo4::SHADOWED_LIGHTMAP_SCALE;
    #[allow(unused_imports)]
    use blam_render::render::render_lightmap_shadows_halo4::self_shadow_targets;
    #[allow(unused_imports)]
    use blam_render::render::render_objects_halo4::shield_impact::{H4ObjectShield, shield_stage, shows_shield};
    #[allow(unused_imports)]
    use blam_render::effects::tracers_halo4::H4ObjectStrips;
    #[allow(unused_imports)]
    use blam_render::effects::tracers_halo4::H4ObjectTrails;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    #[allow(unused_imports)]
    use blam_sim::bitmaps::bitmap_images::Image;
    #[allow(unused_imports)]
    use blam_sim::models::models::RenderModelVertex;
    #[allow(unused_imports)]
    use blam_render::render::render::ModelGpuFrame;
    #[allow(unused_imports)]
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    #[allow(unused_imports)]
    use blam_render::rasterizer::hlsl_constant_mapping_gen3::HALF_LENS;
    #[allow(unused_imports)]
    use blam_render::rasterizer::hlsl_constant_mapping_gen3::camera_to_world;
    #[allow(unused_imports)]
    use blam_render::rasterizer::hlsl_constant_mapping_gen3::view_projection;
    #[allow(unused_imports)]
    use blam_sim::render_methods::render_method_types::Gen3Value;
    #[allow(unused_imports)]
    use blam_render::render::color_grading_halo4::h4_grading_scale_offset;
    #[allow(unused_imports)]
    use blam_sim::render::camera_fx_settings_halo4::H4_DARK_MULTIPLIER;
    #[allow(unused_imports)]
    use blam_sim::render::camera_fx_settings_halo4::H4_FILMIC_CURVE;
    #[allow(unused_imports)]
    use blam_sim::render::camera_fx_settings_halo4::h4_filmic_params;
    #[allow(unused_imports)]
    use blam_render::render::lighting_interface_halo4::h4_frame_values;
    #[allow(unused_imports)]
    use blam_render::rasterizer::hlsl_constant_mapping_halo4::h4_hologram_node;
    #[allow(unused_imports)]
    use blam_sim::tag_files::tag_loader::TagLoader;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
    #[allow(unused_imports)]
    use blam_render::objects::cloth::ClothPatch;
    #[allow(unused_imports)]
    use blam_render::cache::texture_cache::OwnedTexture;
    #[allow(unused_imports)]
    use blam_render::cache::texture_cache::TextureKey;
    #[allow(unused_imports)]
    use blam_render::cache::texture_cache::TextureSource;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::DepthConvention;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo2::screen_instance;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_vertex_definitions::screen_quad_layout;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo2::screen_quad;
    #[allow(unused_imports)]
    use blam_render::render::views::object_view::composite_state;
    #[allow(unused_imports)]
    use blam_render::render::views::object_view::halo3_object_frame;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_reach::NodeMaps;
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_reach::split_by_node_maps;
    #[allow(unused_imports)]
    use blam_render::render::views::render_object_view::FramePass;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_sampler_state_cache::Filter;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_sampler_state_cache::SamplerState;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_states::ShaderId;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_textures::TextureKind;
    #[allow(unused_imports)]
    use blam_tags::math::real_math::Aabb;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::DrawContext;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::DrawableTags;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::EntryName;
    #[allow(unused_imports)]
    use blam_sim::visibility::visibility_collection::FadeRange;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::Instance;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::InstanceLighting;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialId;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialPasses;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshEntry;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshId;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshPart;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::PartKind;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::PassRef;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::PickId;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::SortPoint;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::VertexKind;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetRef;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::ClearValues;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::DrawOrder;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::PassFilter;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::Select;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageKind;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetSet;
    #[allow(unused_imports)]
    use blam_shade::interface::{
        Attribute, SamplerBinding, TextureBinding, TextureKind as InterfaceTextureKind, UniformBlock, ValueType, WgpuInterface, sampler_binding,
        texture_binding,
    };
    #[allow(unused_imports)]
    use blam_tags::tag_file_backends::TagSource;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::gates::compare;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_tags::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;

    const OBJECTS: [(&str, &str); 2] =
        [("objects\\characters\\storm_masterchief\\storm_masterchief", "biped"), ("objects\\vehicles\\human\\storm_warthog\\storm_warthog", "vehicle")];

    /// What the plain look leaves out of both pictures.
    const PLAIN_DROPPED: [&str; 10] =
        ["h4.lights", "h4.cheap_lights", "h4.flares", "h4.tracers", "particles", "gen3.cheap_emitters", "gen3.flares", "gen3.light_volumes", "gen3.strips", "gen3.screen_effects"];

    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, usize) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0, 0);
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                if a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE) {
                    matched += 1;
                }
            }
        }
        (union, matched)
    }

    /// The pixels where `a` and `b` differ past the tolerance in a channel.
    fn changed(a: &[u8], b: &[u8]) -> Vec<usize> {
        let tolerance = TOLERANCE * 255.0;
        (0..a.len().min(b.len()) / 4).filter(|&at| a[at * 4..at * 4 + 4].iter().zip(&b[at * 4..at * 4 + 4]).any(|(x, y)| f32::from(x.abs_diff(*y)) > tolerance)).collect()
    }

    /// Over `pixels`: the share where `ours` is within the tolerance of
    /// `gl`, and the mean signed difference (ours − GL, 8-bit steps) per
    /// channel over the rest.
    fn match_over(gl: &[u8], ours: &[u8], pixels: &[usize]) -> (f64, [f64; 4]) {
        let missed = changed(gl, ours);
        let missed: std::collections::HashSet<usize> = missed.into_iter().collect();
        let mut sums = [0.0f64; 4];
        let mut misses = 0usize;
        for &at in pixels {
            if missed.contains(&at) {
                misses += 1;
                for (channel, sum) in sums.iter_mut().enumerate() {
                    *sum += f64::from(ours[at * 4 + channel]) - f64::from(gl[at * 4 + channel]);
                }
            }
        }
        let share = if pixels.is_empty() { 1.0 } else { 1.0 - misses as f64 / pixels.len() as f64 };
        (share, sums.map(|sum| sum / misses.max(1) as f64))
    }

    /// The fewest pixels a feature's own stages must change for its
    /// own-stages control to say anything.
    const FEWEST_FEATURE_PIXELS: usize = 100;

    /// Per object material, how many drawn pixels differ where removing that
    /// material changes the wgpu picture (what to look at first).
    #[allow(clippy::too_many_arguments)]
    fn breakdown(model: &str, built: &H4ObjectScene, frame: &ModelGpuFrame, gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, view: &View, gl: &[u8], ours: &[u8]) {
        let tolerance = (TOLERANCE * 255.0).floor() as u8;
        let differs = |at: usize| gl[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).any(|(x, y)| x.abs_diff(*y) > tolerance);
        let mut counted = vec![false; ours.len() / 4];
        for material in 0..built.materials.len() as u32 {
            let desc_mesh = &built.scene.meshes[0].desc;
            let parts = desc_mesh.parts.iter().filter(|part| part.material.0 != material).cloned().collect();
            let mut materials: Vec<MaterialEntry> = built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect();
            materials.push(MaterialEntry { passes: built.composite.clone() });
            let scene = Scene {
                meshes: vec![MeshEntry { desc: MeshDesc { parts, ..desc_mesh.clone() } }, MeshEntry { desc: built.scene.meshes[1].desc.clone() }],
                instances: built.scene.instances.clone(),
                objects: Vec::new(),
                materials,
                constants: Default::default(),
                bounds: built.scene.bounds,
                moving: Default::default(),
            };
            let (missing, _) = draw_scene(gpu, caches, desc, &scene, &built.visible(), view);
            let mut owned_differing = 0;
            for (at, seen) in counted.iter_mut().enumerate() {
                if !*seen && ours[at * 4..at * 4 + 4] != missing[at * 4..at * 4 + 4] {
                    *seen = true;
                    if differs(at) {
                        owned_differing += 1;
                    }
                }
            }
            if owned_differing > 0 {
                let (index, material) = &built.materials[material as usize];
                let path = frame.preview.materials.get(*index).map_or("?", |known| known.shader_path.as_str());
                eprintln!("NOTE {model}:   {owned_differing} differing pixels: {path} {:?}", material.entries());
            }
        }
    }

    #[test]
    fn halo4_objects_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_objects_match_the_gl_preview: kit skipped (no Halo 4 kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("halo4_objects_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        for (model, kind) in OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::Halo4);
            options.dropped = PLAIN_DROPPED.map(str::to_owned).to_vec();
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
            let grading = frame.preview.h4.color_grading.as_ref().and_then(|(image, ..)| match &**image {
                Image::Volume { width, height, depth, .. } => Some([*width, *height, *depth]),
                _ => None,
            });
            let settings = H4CompositeSettings::new(&Gen3ScreenSettings::default(), grading);
            let built = match h4_object_scene(&source, frame, &mut shaders, DepthConvention::GlFixup, &settings) {
                Ok(built) => built,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            for note in &built.notes {
                eprintln!("NOTE {model}: {note}");
            }
            eprintln!("NOTE {model}: {} materials, {} parts, grading {grading:?}", built.materials.len(), built.scene.meshes[0].desc.parts.len());
            built.bake(frame, SHOT_SIZE);
            let background = frame.background;
            let view = View::of_orbit(&frame.camera, SHOT_SIZE);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            built.register(&mut caches.shaders);
            let desc = h4_object_frame(background);
            let visible = built.visible();
            let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &visible, &view);
            let gl = golden_pixels("halo4_objects", &shot, &options, &ours);
            eprintln!(
                "NOTE {model}: {} draws, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
                stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
            );
            let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
            let whole = compare(&gl, &ours, TOLERANCE);
            let (union, matched) = drawn_match(&gl, &ours, background_bytes);
            let drawn = matched as f64 / union.max(1) as f64;
            eprintln!(
                "NOTE {model}: {} of {} pixels within {TOLERANCE}, largest {:.4}; drawn: {matched} of {union} ({:.2}%)",
                whole.pixels - whole.differing,
                whole.pixels,
                whole.max,
                100.0 * drawn
            );
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            built.bake(&turned, SHOT_SIZE);
            let (control, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &visible, &View::of_orbit(&turned.camera, SHOT_SIZE));
            built.bake(frame, SHOT_SIZE);
            let (control_union, control_matched) = drawn_match(&gl, &control, background_bytes);
            let control_drawn = control_matched as f64 / control_union.max(1) as f64;
            eprintln!("NOTE {model}: control (turned 0.3 rad) drawn match {:.2}%", 100.0 * control_drawn);
            if stats.draws > 0 && drawn < DRAWN_MATCH {
                breakdown(model, &built, frame, gpu, &mut caches, &desc, &view, &gl, &ours);
            }
            if stats.draws == 0 {
                failures.push(format!("{model}: the wgpu picture drew nothing"));
                continue;
            }
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if union < 1000 {
                failures.push(format!("{model}: only {union} pixels drawn"));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if control_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control_drawn));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The composite's settings for `frame`'s lookup, as the plain gate's.
    fn composite_settings(frame: &ModelGpuFrame) -> H4CompositeSettings {
        let grading = frame.preview.h4.color_grading.as_ref().and_then(|(image, ..)| match &**image {
            Image::Volume { width, height, depth, .. } => Some([*width, *height, *depth]),
            _ => None,
        });
        H4CompositeSettings::new(&Gen3ScreenSettings::default(), grading)
    }

    /// One feature's gate (SW-H4): over `candidates`, the GL preview's
    /// picture with the feature on against this frame's with it on (it must
    /// match as the plain gate's does), with it off (the control: it must
    /// not, on at least one candidate, or no candidate shows the feature)
    /// and from a camera turned 0.3 radians (it must not match). A
    /// candidate the feature is not on for (`holds`) is skipped and said.
    struct FeatureGate {
        name: &'static str,
        candidates: &'static [(&'static str, &'static str)],
        /// The shot's options with the feature on, given the kit and the
        /// shot (a gate that frames its candidate reads it first).
        on: fn(&TagSource, &Shot, &mut ShotOptions),
        off: fn(H4ObjectFeatures) -> H4ObjectFeatures,
        holds: fn(&H4ObjectFeatures) -> bool,
        /// The feature's own stages: a second control draws the feature-on
        /// frame without them, and it too must disagree, or the matching
        /// picture does not show the feature (a feature that only shows what
        /// lies behind it, the camo, would match by drawing nothing).
        /// Empty: no such control.
        own_stages: &'static [&'static str],
    }

    /// One picture of this frame: its pixels, stats, and the scene's notes
    /// with how many light slots drew; the stages named in `without` left
    /// out. With the frame's grid shown, the GL preview's ground grid is
    /// drawn first, as `begin_drawing` lays it in the scene target before
    /// the game's passes, and the composite is laid over it rather than over
    /// a fresh clear (`premultiplied_over`).
    ///
    /// The grid's depth stays (S2-H4): the GL preview's gen3 targets are
    /// made on the scene's depth (`Gen3Targets::new`) and its gen3 passes
    /// clear no depth (`Gen3State::albedo`: "the depth it shares with the
    /// scene is kept"), so the grid's lines hide what lies behind them, and
    /// the composite's coverage test (`drawn = scene_depth < 1`, the depth
    /// copied from the lit target, `object_depth`) counts the lines as drawn:
    /// it lays the graded accumulation there (the lookup's black) at alpha
    /// 1 over them. At the switch round the albedo stage cleared the depth,
    /// so the lines stayed grey here and every drawn pixel differed (0.00%
    /// with and without the camo's stages).
    fn feature_picture(
        source: &TagSource,
        gpu: &Gpu,
        caches: &mut ResourceCaches,
        frame: &ModelGpuFrame,
        features: H4ObjectFeatures,
        without: &[&str],
    ) -> Result<(Vec<u8>, FrameStats, Vec<String>), String> {
        use blam_render::render::render_plain_object::PLAIN_GRID;
        use blam_render::render::render_plain_object::clear_stage;
        use blam_render::render::render_plain_object::grid_stage;
        use blam_render::render::render_plain_object::plain_object_scene;
        let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), source);
        let settings = composite_settings(frame);
        let built = h4_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, &settings, features)?;
        built.register(&mut caches.shaders);
        built.bake(frame, SHOT_SIZE);
        let mut desc = built.frame_desc(frame.background);
        let mut scene = Scene {
            meshes: built.scene.meshes.clone(),
            instances: built.scene.instances.clone(),
            objects: Vec::new(),
            materials: built.scene.materials.iter().map(|entry| MaterialEntry { passes: Arc::clone(&entry.passes) }).collect(),
            constants: Default::default(),
            bounds: built.scene.bounds,
            moving: Default::default(),
        };
        let mut visible = built.visible();
        if frame.show_grid {
            let plain = plain_object_scene(frame);
            plain.bake(frame);
            let base = scene.instances.len() as u32;
            plain.merge_into(&mut scene, &mut visible);
            // The grid alone of the plain scene.
            visible.instances.retain(|&(at, _)| at < base || scene.instances[at as usize].tags == PLAIN_GRID);
            if let Some(composite) = desc.stages.iter_mut().find(|stage| stage.name == "composite") {
                composite.clear = None;
            }
            // The albedo keeps clearing its own targets, not the depth.
            if let Some(albedo) = desc.stages.iter_mut().find(|stage| stage.name == "albedo")
                && let Some(clear) = albedo.clear.as_mut()
            {
                clear.depth = None;
                clear.stencil = None;
            }
            desc.stages.splice(0..0, [clear_stage(frame.background), grid_stage()]);
        }
        desc.stages.retain(|stage| !without.contains(&stage.name));
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let (pixels, stats) = draw_scene(gpu, caches, &desc, &scene, &visible, &view);
        let mut notes = built.notes.clone();
        if let Some(lights) = &built.lights {
            notes.push(format!("{} of {} light slots drew", lights.slots.iter().filter(|slot| slot.light().is_some()).count(), lights.slots.len()));
        }
        notes.push(format!("{} stages: {:?}", desc.stages.len(), desc.stages.iter().map(|stage| stage.name).collect::<Vec<_>>()));
        Ok((pixels, stats, notes))
    }

    fn run_feature_gate(gate: &FeatureGate) {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("{}: kit skipped (no Halo 4 kit)", gate.name);
            return;
        };
        let Some(gpu) = device::gpu_for(gate.name) else {
            return;
        };
        let mut failures = Vec::new();
        let mut shown = 0;
        for &(model, kind) in gate.candidates {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::Halo4);
            options.dropped = PLAIN_DROPPED.map(str::to_owned).to_vec();
            (gate.on)(&source, &shot, &mut options);
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let features = H4ObjectFeatures::of(frame);
            if !(gate.holds)(&features) {
                eprintln!("NOTE {}: {model}: the feature is not on for it ({features:?}): skipped", gate.name);
                continue;
            }
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let (ours, stats, notes) = match feature_picture(&source, gpu, &mut caches, frame, features, &[]) {
                Ok(picture) => picture,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let gl = golden_pixels(gate.name, &shot, &options, &ours);
            let share = |pixels: &[u8]| {
                let (union, matched) = drawn_match(&gl, pixels, background);
                (union, matched as f64 / union.max(1) as f64)
            };
            for note in &notes {
                eprintln!("NOTE {} {model}: {note}", gate.name);
            }
            eprintln!(
                "NOTE {} {model}: {} draws, {} waiting, {} failed, {} without pass, {} missing textures, errors {:?}",
                gate.name, stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.missing_textures, stats.errors
            );
            let off = feature_picture(&source, gpu, &mut caches, frame, (gate.off)(features), &[]).map(|(pixels, ..)| pixels);
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            let turned = feature_picture(&source, gpu, &mut caches, &turned, features, &[]).map(|(pixels, ..)| pixels);
            // The feature-on frame without the feature's own stages.
            let bare = (!gate.own_stages.is_empty()).then(|| feature_picture(&source, gpu, &mut caches, frame, features, gate.own_stages).map(|(pixels, ..)| pixels));
            let (union, drawn) = share(&ours);
            let off_drawn = off.as_deref().map_or(1.0, |pixels| share(pixels).1);
            let turned_drawn = turned.as_deref().map_or(1.0, |pixels| share(pixels).1);
            // The own-stages control over the pixels those stages change:
            // there the picture without them must not match GL (S2-H4: over
            // the whole picture a grid behind a small object matches anyway).
            let bare_drawn = bare.as_ref().map(|bare| {
                bare.as_deref().map_or((0, 1.0, 1.0), |pixels| {
                    let own = changed(&ours, pixels);
                    (own.len(), match_over(&gl, pixels, &own).0, match_over(&gl, &ours, &own).0)
                })
            });
            eprintln!(
                "NOTE {} {model}: drawn match {:.2}% of {union}; feature off {:.2}%; turned 0.3 rad {:.2}%; without its own stages {}",
                gate.name,
                100.0 * drawn,
                100.0 * off_drawn,
                100.0 * turned_drawn,
                bare_drawn.map_or_else(
                    || "(no such control)".to_owned(),
                    |(count, bare, ours)| format!("they change {count} pixels: there {:.2}% match without them, {:.2}% with", 100.0 * bare, 100.0 * ours)
                )
            );
            // Where the mismatches lie: on the pixels the feature changes
            // (ours on against ours off) or elsewhere, and which way.
            if let Ok(off_pixels) = &off {
                let feature = changed(&ours, off_pixels);
                let in_feature: std::collections::HashSet<usize> = feature.iter().copied().collect();
                let drawn_px = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
                let rest: Vec<usize> = (0..ours.len() / 4).filter(|at| !in_feature.contains(at) && (drawn_px(&gl[at * 4..at * 4 + 4]) || drawn_px(&ours[at * 4..at * 4 + 4]))).collect();
                let (on_feature, feature_mean) = match_over(&gl, &ours, &feature);
                let (on_rest, rest_mean) = match_over(&gl, &ours, &rest);
                eprintln!(
                    "NOTE {} {model}: the feature changes {} pixels, {:.2}% match there (misses ours−GL {:.2?} steps); {} other drawn pixels, {:.2}% match (misses {:.2?})",
                    gate.name,
                    feature.len(),
                    100.0 * on_feature,
                    feature_mean,
                    rest.len(),
                    100.0 * on_rest,
                    rest_mean
                );
            }
            if stats.draws == 0 {
                failures.push(format!("{model}: the wgpu picture drew nothing"));
                continue;
            }
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if union < 1000 {
                failures.push(format!("{model}: only {union} pixels drawn"));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match with the feature on, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * turned_drawn));
            }
            if off.is_err() || turned.is_err() || bare.as_ref().is_some_and(Result::is_err) {
                failures.push(format!("{model}: a control did not build"));
            }
            if let Some((count, share, _)) = bare_drawn
                && (count < FEWEST_FEATURE_PIXELS || share >= DRAWN_MATCH)
            {
                failures.push(format!(
                    "{model}: the feature's own stages {:?} change {count} pixels, where the picture without them matches {:.2}%: the gate cannot see the feature",
                    gate.own_stages,
                    100.0 * share
                ));
            }
            if off_drawn < DRAWN_MATCH {
                shown += 1;
            } else {
                eprintln!("NOTE {} {model}: with the feature off the picture still matches: it shows too little here", gate.name);
            }
        }
        if shown == 0 {
            failures.push("no candidate shows the feature: its off control never disagreed".to_owned());
        }
        assert!(failures.is_empty(), "{}: {}", gate.name, failures.join("\n"));
    }

    /// H2AMP's storm_masterchief, variant `spartan_iv` (the user's report).
    /// Its `h2a_spartan_var1_decals` material (`decals\base`, alpha blend)
    /// was refused, and its 5 visible batches were left out. They now draw as
    /// [`ALBEDO_DECAL`] in the albedo decals stage
    /// (`c_object_renderer::render_albedo_decals`). The notes no longer
    /// refuse the decal or leave batches out.
    ///
    /// The control is the same frame without [`ALBEDO_DECAL_STAGE`]. The
    /// decals must change some pixels, all on the object except one-pixel
    /// cracks between its meshes that a decal bridges (see the check).
    ///
    /// `H2AOBJ_OUT=<folder>` writes both pictures there.
    #[test]
    fn h2amp_object_decals_draw_in_the_albedo_decals_stage() {
        const NAME: &str = "h2amp_object_decals_draw_in_the_albedo_decals_stage";
        let Some(source) = kit_source(GameId::Halo2Amp) else { return };
        let Some(gpu) = device::gpu_for(NAME) else { return };
        let shot = Shot {
            model: "objects\\characters\\storm_masterchief\\storm_masterchief".to_owned(),
            shaders: true,
            lights: true,
            yaw: 0.0,
            pitch: 0.1,
            kind: Some("biped".to_owned()),
        };
        let mut options = ShotOptions::new(GameId::Halo2Amp);
        options.variant = Some("spartan_iv".to_owned());
        options.dropped = PLAIN_DROPPED.map(str::to_owned).to_vec();
        let loaded = shot_frame(&source, &shot, &options);
        let frame = &loaded.frame;
        let features = H4ObjectFeatures::of(frame);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let (ours, stats, notes) = feature_picture(&source, gpu, &mut caches, frame, features, &[]).expect("the scene builds");
        let (bare, ..) = feature_picture(&source, gpu, &mut caches, frame, features, &[ALBEDO_DECAL_STAGE]).expect("the control builds");
        for note in &notes {
            eprintln!("NOTE {NAME}: {note}");
        }
        if let Some(folder) = std::env::var_os("H2AOBJ_OUT").map(std::path::PathBuf::from) {
            let _ = std::fs::create_dir_all(&folder);
            crate::app::model_preview::next::harness::object_shot::save_png(&folder.join("decals.png"), &ours, SHOT_SIZE);
            crate::app::model_preview::next::harness::object_shot::save_png(&folder.join("no_decals.png"), &bare, SHOT_SIZE);
        }
        assert!(stats.pipelines_failed == 0 && stats.errors.is_empty(), "{} pipelines failed: {:?}", stats.pipelines_failed, stats.errors);
        assert!(!notes.iter().any(|note| note.contains("a decal draws into the albedo target")), "the decal is still refused: {notes:?}");
        assert!(!notes.iter().any(|note| note.contains("have no Halo 4 material")), "batches are still left out: {notes:?}");
        let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
        let drawn = |pixels: &[u8], at: usize| pixels[at * 4..at * 4 + 3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let own = changed(&ours, &bare);
        eprintln!("NOTE {NAME}: the decals change {} pixels", own.len());
        assert!(own.len() >= 100, "the decals change only {} pixels", own.len());
        // A decal mesh can bridge a one-pixel crack between armour meshes
        // (binary 14:55: (478, 196), background inside armour on all sides).
        // The game draws it there too: depth passes over the cleared far
        // plane, and stencil mode 29 tests only bit 7, which the background
        // lacks as well. So a changed pixel off the object must be such a
        // crack, mostly surrounded by object, and such pixels must be rare.
        let width = SHOT_SIZE[0] as usize;
        let enclosed = |at: usize| {
            let (x, y) = ((at % width) as i64, (at / width) as i64);
            let around = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];
            around
                .iter()
                .filter(|(dx, dy)| {
                    let (nx, ny) = (x + dx, y + dy);
                    nx >= 0 && ny >= 0 && (nx as usize) < width && ((ny as usize) * width + nx as usize) * 4 < bare.len() && drawn(&bare, (ny as usize) * width + nx as usize)
                })
                .count()
                >= 6
        };
        let off: Vec<usize> = own.iter().copied().filter(|&at| !drawn(&bare, at)).collect();
        eprintln!("NOTE {NAME}: {} of them off the object: {:?}", off.len(), off.iter().map(|at| (at % width, at / width)).collect::<Vec<_>>());
        assert!(off.iter().all(|&at| enclosed(at)), "a decal pixel lies off the object, outside any crack");
        assert!(off.len() * 100 <= own.len(), "{} of {} decal pixels lie off the object", off.len(), own.len());
    }

    /// The self shadow (`H2_SHOT_SHADOW`): a biped (normal test), a weapon
    /// (the blob), a vehicle.
    #[test]
    fn halo4_object_self_shadow_matches_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_self_shadow_matches_the_gl_preview",
            candidates: &[
                ("objects\\characters\\storm_masterchief\\storm_masterchief", "biped"),
                ("objects\\weapons\\rifle\\storm_assault_rifle\\storm_assault_rifle", "weapon"),
                ("objects\\vehicles\\human\\storm_warthog\\storm_warthog", "vehicle"),
            ],
            on: |_, _, options| options.shadow = true,
            off: |features| H4ObjectFeatures { self_shadow: false, ..features },
            holds: |features| features.self_shadow,
            own_stages: &[],
        });
    }

    /// The bloom (`H2_SHOT_BLOOM`), its curve graded by the lookup.
    #[test]
    fn halo4_object_bloom_matches_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_bloom_matches_the_gl_preview",
            candidates: &[("objects\\characters\\storm_masterchief\\storm_masterchief", "biped"), ("objects\\vehicles\\human\\storm_warthog\\storm_warthog", "vehicle")],
            on: |_, _, options| options.bloom = true,
            off: |features| H4ObjectFeatures { bloom: false, ..features },
            holds: |features| features.bloom,
            own_stages: &[],
        });
    }

    /// The object's own lights, with the plain look's other drops: the
    /// forge's white light (a physically correct point, lit from the first
    /// frame: `h4::lights`' kit test) and red light, and two objects whose
    /// lights sit off their surfaces. At the switch round both forge lights
    /// changed no pixel in either picture (white: its one slot drew, the
    /// feature-off picture matched GL 100%; red: its light is off at rest),
    /// so no candidate showed the feature: the gun rack (its `cheaplight`
    /// marker's `crate_h_gunrack_sidelight` light and its `interior_light`
    /// marker's cheap light, attached by `crate_h_gun_rack_1.crate`) and the
    /// large generator (`fx_core_light`'s `core_light`) are added.
    #[test]
    fn halo4_object_lights_match_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_lights_match_the_gl_preview",
            candidates: &[
                ("objects\\levels\\forge\\ff_light_white\\ff_light_white", "crate"),
                ("objects\\levels\\forge\\ff_light_red\\ff_light_red", "crate"),
                ("objects\\gear\\human\\military\\crate_h_gun_rack_1\\crate_h_gun_rack_1", "crate"),
                ("objects\\props\\human\\unsc\\generator_x_large\\generator_x_large", "machine"),
            ],
            on: |_, _, options| options.dropped.retain(|name| name != "h4.lights" && name != "h4.cheap_lights"),
            off: |features| H4ObjectFeatures { lights: false, ..features },
            holds: |features| features.lights,
            own_stages: &[],
        });
    }

    /// Full camo (`H2_SHOT_CAMO`): the kit's camo at full is fully
    /// transparent, so the object draws only as camo over the picture
    /// behind it, the nearest part alone (the depth stage). Over the flat
    /// background that picture is the background (switch round: 0 pixels
    /// drawn in GL and here), so the ground grid is drawn behind it in both
    /// (`H2_SHOT_GRID`): the camo bends the grid's lines. The feature-off
    /// control draws the object lit; the second control leaves the camo's
    /// stages out (the object hidden, the grid straight) and must disagree
    /// too.
    #[test]
    fn halo4_object_camo_matches_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_camo_matches_the_gl_preview",
            candidates: &[("objects\\characters\\storm_masterchief\\storm_masterchief", "biped"), ("objects\\characters\\storm_elite_ai\\storm_elite_ai", "biped")],
            on: |_, _, options| {
                options.camo = true;
                options.grid = true;
            },
            off: |features| H4ObjectFeatures { camo: false, ..features },
            holds: |features| features.camo,
            own_stages: &["halo4 camo copy", "halo4 camo depth", "halo4 camo"],
        });
    }

    /// The shield impact at half damage (`current_shield_damage` forced to
    /// 0.5: `h4::shield`'s kit test shows both bipeds' shields there).
    #[test]
    fn halo4_object_shield_matches_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_shield_matches_the_gl_preview",
            candidates: &[("objects\\characters\\storm_masterchief\\storm_masterchief", "biped"), ("objects\\characters\\storm_elite_ai\\storm_elite_ai", "biped")],
            on: |_, _, options| options.forced.push((blam_sim::objects::damage_reach::SHIELD_DAMAGE.to_owned(), 0.5)),
            off: |features| H4ObjectFeatures { shield: false, ..features },
            holds: |features| features.shield,
            own_stages: &[],
        });
    }

    /// The object's light volumes and point-to-point tracers (S2-H4), with
    /// the plain look's other drops, at one second: the mounted plasma
    /// turret's tripod light volume (`tripod_light_volume.effect` at its
    /// `fx_light_volume` marker; `h4::effects::light_volumes`' kit test
    /// draws that volume at rest) and the pawn's hard-light tracer
    /// (`pawn_tracer.effect`, the biped's attachment; skipped, said, if it
    /// trails).
    #[test]
    fn halo4_object_strips_match_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_strips_match_the_gl_preview",
            candidates: &[
                ("objects\\vehicles\\covenant\\turrets\\plasma_turret\\plasma_turret_mounted", "vehicle"),
                ("objects\\characters\\storm_pawn\\storm_pawn", "biped"),
            ],
            on: |_, _, options| {
                options.dropped.retain(|name| name != "gen3.light_volumes" && name != "h4.tracers");
                options.time = 1.0;
            },
            off: |features| H4ObjectFeatures { strips: false, ..features },
            holds: |features| features.strips,
            own_stages: &[],
        });
    }

    /// The holograms (S4-H4): Cortana's biped (its scenery hangs a missing
    /// effect, `objects\characters\cortana\fx\cortana_active`), in the
    /// plain look (the GL preview always draws holograms; `holds` skips one
    /// whose materials do not draw as holograms, and says so). Her four
    /// materials' shaders carry `material_shader_flags` `is_hologram`
    /// (`xsrf_cortana_default`, `_eyes`) and `is_blended_hologram`
    /// (`xsrf_cortana_hair_blend`), so `RenderHolograms` draws all of her,
    /// the hair in the blend pass too. F5-H4RE: the round-4 candidates
    /// (`objects\cinematics\hologram_{pelican,knight,halo_ring}`) are
    /// `srf_halogram`, whose kit `flags` are 0: the game draws them as
    /// ordinary opaque materials, and so did both previews (`holds` skipped
    /// all three). The kit's hologram shaders are the six named in
    /// `notes-f5-h4re.md`; Cortana is the one object drawn by them alone.
    /// The feature-off control leaves the holograms out; the second control drops the
    /// combine, so the composite adds nothing, and must disagree too.
    #[test]
    fn halo4_object_holograms_match_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_holograms_match_the_gl_preview",
            candidates: &[("objects\\characters\\storm_cortana\\storm_cortana", "biped")],
            on: |_, _, _| {},
            off: |features| H4ObjectFeatures { holograms: false, ..features },
            holds: |features| features.holograms,
            own_stages: &[blam_render::render::render_holograms_halo4::COMBINE_STAGE],
        });
    }

    /// The object's particles: FX-4's gated smoke (`effects::halo4_material`'s
    /// object gate), at 2 s, framed as that gate frames it (8 units out from
    /// a focus two units up), with the plain look's other drops. FX-4's
    /// reported sparks are not a candidate: at 2 s neither picture draws a
    /// particle of them (switch round: 3 systems, 0 slots, 0 particles, 0
    /// pixels in GL and here), which FX-4's gate reports and does not gate.
    #[test]
    fn halo4_object_particles_match_the_gl_preview() {
        run_feature_gate(&FeatureGate {
            name: "halo4_object_particles_match_the_gl_preview",
            candidates: &[("fx\\reach\\fx_library\\ambient\\smoke\\smoke_light_large\\smoke_light_large", "effect_scenery")],
            on: |source, shot, options| {
                use blam_sim::camera::orbiting_camera::PERSPECTIVE_FOV_Y;
                use blam_sim::camera::orbiting_camera::model_center_radius as preview_center_radius;
                options.dropped.retain(|name| name != "particles");
                options.time = 2.0;
                let probe = shot_frame(source, shot, options);
                let (_, radius) = preview_center_radius(&probe.frame.preview);
                let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
                options.scale = Some(fit / 8.0);
                options.focus = Some([0.0, 0.0, 2.0]);
            },
            off: |features| H4ObjectFeatures { particles: false, ..features },
            holds: |features| features.particles,
            own_stages: &[],
        });
    }
}
