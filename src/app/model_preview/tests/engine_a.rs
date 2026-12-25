//! Kit tests that moved back from blam-render: they load objects through the
//! object view's own load (`next::harness::object_shot`, `object_goldens`,
//! `load_model_preview`), which is Baboon's.

// moved from blam-render render/screen_postprocess.rs
/// The Halo 3/ODST screen shader gate (macOS, the GL oracle). ODST's only
/// objects whose effects carry a `shader_screen` at rest are its player
/// bipeds (`odst_recon`'s `vision_mode` effect, attachment 1): its
/// definitions `vision_duration` (VISR, `flashlight_intensity`),
/// `vision_noise` (`fx\screen_fx\screen_shaders\vision_mode`, the same
/// input), `odst_damage_stamina` and `odst_damage_health`
/// (`vision_mode_damage` / `_health`, by those functions, ranged by
/// `flashlight_intensity`). VISR's outline is not on the object frame, so
/// the case keeps the flashlight off and forces `odst_damage_stamina` to 1:
/// `vision_mode_damage` draws with no VISR. Halo 3's definitions name no
/// shader (nothing to gate). The pixels our stages change must match the GL
/// picture where they changed, and the frame without them must not; the
/// whole picture at 98 % of drawn pixels; the turned camera must fail.
#[cfg(all(test, target_os = "macos"))]
mod halo3_screen_shader_gate {
    use blam_render::render::views::object_view::features::Halo3ObjectFeatures;
    use blam_render::render::views::object_view::features::halo3_featured_object_frame;
    use blam_render::render::views::object_view::features::halo3_frame_lights;
    use blam_render::render::views::object_view::halo3_object_scene_with;
    use blam_render::render::screen_postprocess::Halo3ScreenEffects;
    use blam_render::render::screen_postprocess::add_screen_stages;
    use blam_render::render::screen_postprocess::*;
    use blam_render::render::render::ModelGpuFrame;
    use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Shaders;
    use blam_sim::render::render_view::DepthConvention;
    use blam_tags::tag_file_backends::TagSource;
    use blam_sim::models::model_features::paths::{ANTENNAS, GEN3_CHEAP_EMITTERS, GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_STRIPS, H3_LIGHTS, PARTICLES};
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_render::render_methods::render_method_submit::Halo3MaterialExtras;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::device;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_tags::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;
    const STAGE_PIXELS: usize = 200;

    fn matches(a: &[u8], b: &[u8]) -> bool {
        a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE)
    }

    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> f64 {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0usize, 0usize);
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                matched += usize::from(matches(a, b));
            }
        }
        matched as f64 / union.max(1) as f64
    }

    /// The object of `frame` through the featured frame as the host draws
    /// it (the screen sampled, its composite settings, the blur), with the
    /// screen shaders when `shaders` (turned 0.3 rad when asked): the
    /// picture, the stats and notes.
    fn ours(source: &TagSource, gpu: &Gpu, frame: &ModelGpuFrame, shaders_on: bool, turned: bool) -> Result<(Vec<u8>, FrameStats, Vec<String>), String> {
        let mut shaders = Halo3Shaders::new(&crate::app::model_preview::load::render_host::render_host(), source);
        let mut built = halo3_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, Halo3MaterialExtras::FEATURED)?;
        let attached = if shaders_on { Halo3ScreenShaders::attach(source, &mut shaders, &mut built.scene, frame, DepthConvention::GlFixup) } else { None };
        let mut notes: Vec<String> = attached.iter().flat_map(|own| own.shaders.notes.iter().cloned()).collect();
        let screen = Halo3ScreenEffects::with_shaders(attached);
        let mut shown = frame.clone();
        if turned {
            shown.camera.yaw += 0.3;
        }
        let lights = halo3_frame_lights(&shown);
        screen.sample(&shown);
        screen.bake_shaders(&shown, SHOT_SIZE);
        built.bake_lit(&shown, SHOT_SIZE, &lights);
        notes.push(format!("frame-end screen shaders undrawn: {}", screen.screen_shaders()));
        let features = Halo3ObjectFeatures { particles: false, ..Halo3ObjectFeatures::of(&built, &shown, lights.len()) };
        let mut desc = halo3_featured_object_frame(&features, &screen.composite_settings(), shown.background, SHOT_SIZE);
        screen.add_shader_stages(&mut desc);
        add_screen_stages(&mut desc, screen.blur());
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let mut visible: VisibleSet = built.visible();
        visible.instances.extend(screen.shader_instances());
        let view = View::of_orbit(&shown.camera, SHOT_SIZE);
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &desc, &built.scene, &visible, &mut caches, &view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let (pixels, stats) = last.expect("at least one round");
        Ok((pixels, stats, notes))
    }

    #[test]
    fn odst_object_screen_shaders_match_the_gl_preview() {
        let name = "odst_object_screen_shaders_match_the_gl_preview";
        let Some(source) = kit_source(GameId::Halo3Odst) else {
            eprintln!("{name}: kit skipped (no ODST kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let cases = [("objects\\characters\\odst_recon\\odst_recon", "biped")];
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for (model, kind) in cases {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::Halo3Odst);
            options.no_prt = true;
            options.dropped = [PARTICLES, ANTENNAS, GEN3_CHEAP_EMITTERS, GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_STRIPS, H3_LIGHTS].map(str::to_owned).into();
            options.forced = vec![("odst_damage_stamina".to_owned(), 1.0), ("flashlight_intensity".to_owned(), 0.0)];
            let frame = shot_frame(&source, &shot, &options).frame;
            let (with, stats, notes) = match ours(&source, gpu, &frame, true, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let gl = golden_pixels("odst_object_screen_shaders", &shot, &options, &with);
            let Ok((without, _, _)) = ours(&source, gpu, &frame, false, false) else { continue };
            let Ok((turned, _, _)) = ours(&source, gpu, &frame, true, true) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(&gl, &with, background);
            let turned = drawn_match(&gl, &turned, background);
            let (mut changed, mut on_matched, mut off_matched) = (0usize, 0usize, 0usize);
            for ((a, b), g) in with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0.iter()).zip(gl.as_chunks::<4>().0.iter()) {
                if !matches(a, b) {
                    changed += 1;
                    on_matched += usize::from(matches(a, g));
                    off_matched += usize::from(matches(b, g));
                }
            }
            eprintln!(
                "NOTE {name} {model}: {} draws, {} failed, errors {:?}; drawn match {:.2}%; stage pixels {changed}: with matches GL at {on_matched}, without at {off_matched}; turned {:.2}%; {}",
                stats.draws,
                stats.pipelines_failed,
                stats.errors,
                100.0 * drawn,
                100.0 * turned,
                notes.join("; ")
            );
            if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} draws, {} pipelines failed: {:?}", stats.draws, stats.pipelines_failed, stats.errors));
            }
            if !notes.iter().any(|note| note.ends_with("undrawn: 0")) {
                failures.push(format!("{model}: a frame-end screen shader was left undrawn ({})", notes.join("; ")));
            }
            if changed < STAGE_PIXELS {
                eprintln!("NOTE {name} {model}: the screen shaders change only {changed} pixels here: not shown by this object");
                continue;
            }
            gated += 1;
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned));
            }
            if on_matched * 2 < changed {
                failures.push(format!("{model}: with the screen shaders only {on_matched} of the {changed} pixels they change match GL"));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{model}: without the screen shaders {off_matched} of the {changed} pixels they change still match GL: the gate cannot see them"));
            }
        }
        if gated == 0 {
            failures.push(format!("{name}: no kit object shows a screen shader: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

// moved from blam-render render/screen_postprocess_reach/object_post.rs
/// The post gate (macOS, the GL oracle). The stage cannot be dropped
/// from the GL preview on its own, so the gate compares our frame with and
/// without the stage: the pixels the stage changes here must match the GL
/// picture (the feature on) where they changed (and the frame without it
/// must not), the whole picture at 98 % of drawn pixels, the turned camera
/// must fail. Our frames are the features' own (`ReachObjectFeatures`, whose
/// post this is), without the screen shaders for the control: S4-SCREEN found
/// the round-4 gates building a second post over the features' one, so
/// "with" and "without" both drew the features' (`switch-failures-4`).
#[cfg(all(test, target_os = "macos"))]
mod reach_object_post_gate {
    use blam_render::render::screen_postprocess_reach::ReachScreenShaders;
    use crate::app::model_preview::tests::engine_d::reach_sprite_gate::DRAWN_MATCH;
    use crate::app::model_preview::tests::engine_d::reach_sprite_gate::FEATURE_PIXELS;
    use crate::app::model_preview::tests::engine_d::reach_sprite_gate::LEFT_OUT;
    use crate::app::model_preview::tests::engine_d::reach_sprite_gate::draw;
    use crate::app::model_preview::tests::engine_d::reach_sprite_gate::drawn_match;
    use crate::app::model_preview::tests::engine_d::reach_sprite_gate::matches;
    use blam_sim::models::model_features::paths::GEN3_SCREEN_EFFECTS;
    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_sim::render::render_view::DepthConvention;
    use blam_render::render::views::object_view_reach::features::ObjectFeatureSwitches;
    use blam_render::render::views::object_view_reach::features::ReachObjectFeatures;
    use blam_render::render::views::object_view_reach::ReachCompositeSettings;
    use blam_render::render::views::object_view_reach::reach_object_scene;
    use blam_render::rasterizer::rasterizer_shader_definitions_reach::ReachShaders;
    use blam_render::rasterizer::Gpu;
    use blam_render::harness::device;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::render::render::FrameStats;
    use blam_tags::game::GameId;
    use blam_tags::tag_file_backends::TagSource;

    /// What the post of one of our pictures carries.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Post {
        /// The features' post as it builds, no screen shaders.
        Plain,
        /// The features' post with the frame-end screen shaders.
        WithShaders,
    }

    /// The object of `frame` drawn by the Reach features with `switches`
    /// and `post` (turned 0.3 rad when asked): the picture, the stats, and
    /// notes (the post's, the screen shaders left undrawn).
    fn ours(source: &TagSource, gpu: &Gpu, frame: &ModelGpuFrame, switches: ObjectFeatureSwitches, post: Post, turned: bool) -> Result<(Vec<u8>, FrameStats, Vec<String>), String> {
        let mut shaders = ReachShaders::new(&crate::app::model_preview::load::render_host::render_host(), source);
        let mut built = reach_object_scene(source, frame, &mut shaders, DepthConvention::GlFixup)?;
        let mut features = ReachObjectFeatures::build(&mut built, frame, switches);
        match post {
            Post::Plain => {}
            Post::WithShaders => {
                let attached = ReachScreenShaders::attach(source, &mut shaders, &mut built.scene, frame, DepthConvention::GlFixup);
                if let Some(own) = features.post.as_mut() {
                    own.set_screen_shaders(attached);
                }
            }
        }
        let settings = Gen3ScreenSettings::default();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let composite = caches.shaders.register(features.composite_stage(&ReachCompositeSettings::from_screen(&settings)));
        let mut shown = frame.clone();
        if turned {
            shown.camera.yaw += 0.3;
        }
        features.bake(&built, &shown, SHOT_SIZE, &settings);
        let mut notes = Vec::new();
        if let Some(own) = &features.post {
            // The size the host bakes at (the features' own bake used the
            // unsized default; the screen shaders' globals take it here).
            own.bake_at(&shown, SHOT_SIZE);
            notes.extend(own.notes.iter().cloned());
            notes.push(format!("frame-end screen shaders undrawn: {}", own.frame_end_shaders()));
        }
        // After the bake, as the host makes it: the frame copies the picture
        // only for the screen shaders the bake placed.
        let desc = features.frame(composite, frame.background);
        let visible = features.visible();
        let view = View::of_orbit(&shown.camera, SHOT_SIZE);
        let (pixels, stats) = draw(gpu, &mut caches, &desc, &built.scene, &visible, &view, None);
        Ok((pixels, stats, notes))
    }

    /// The pixels where `with` and `without` differ, and how many of them
    /// match `gl` with the stage and without it.
    fn stage_pixels(with: &[u8], without: &[u8], gl: &[u8]) -> (usize, usize, usize) {
        let (mut changed, mut on_matched, mut off_matched) = (0usize, 0usize, 0usize);
        for ((a, b), g) in with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0.iter()).zip(gl.as_chunks::<4>().0.iter()) {
            if !matches(a, b) {
                changed += 1;
                on_matched += usize::from(matches(a, g));
                off_matched += usize::from(matches(b, g));
            }
        }
        (changed, on_matched, off_matched)
    }

    /// Where `ours` misses `gl`, over every pixel: the misses on colour, the
    /// misses on alpha alone, and the colour misses' mean step (ours − GL)
    /// per channel (F5-H4RE: the screen shaders' gate said only how many
    /// missed, not whether the coverage or the colour differs).
    fn misses(gl: &[u8], ours: &[u8]) -> (usize, usize, [f64; 3]) {
        let (mut colour, mut alpha_only, mut sum) = (0usize, 0usize, [0f64; 3]);
        for (theirs, own) in gl.as_chunks::<4>().0.iter().zip(ours.as_chunks::<4>().0.iter()) {
            if matches(theirs, own) {
                continue;
            }
            if matches(&theirs[..3], &own[..3]) {
                alpha_only += 1;
                continue;
            }
            colour += 1;
            for ((total, mine), other) in sum.iter_mut().zip(&own[..3]).zip(&theirs[..3]) {
                *total += f64::from(*mine) - f64::from(*other);
            }
        }
        (colour, alpha_only, sum.map(|total| total / colour.max(1) as f64))
    }

    /// The checks every post gate makes of one case; whether it gated.
    #[allow(clippy::too_many_arguments)]
    fn judge(failures: &mut Vec<String>, name: &str, model: &str, stats: &FrameStats, drawn: f64, turned: f64, (changed, on_matched, off_matched): (usize, usize, usize), notes: &[String]) -> bool {
        eprintln!(
            "NOTE {name} {model}: {} draws, {} failed, errors {:?}; drawn match {:.2}%; stage pixels {changed}: with matches GL at {on_matched}, without at {off_matched}; turned {:.2}%; {}",
            stats.draws,
            stats.pipelines_failed,
            stats.errors,
            100.0 * drawn,
            100.0 * turned,
            notes.join("; ")
        );
        if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
            failures.push(format!("{model}: {} draws, {} pipelines failed: {:?}", stats.draws, stats.pipelines_failed, stats.errors));
        }
        if changed < FEATURE_PIXELS {
            eprintln!("NOTE {name} {model}: the stage changes only {changed} pixels here: not shown by this object");
            return false;
        }
        if drawn < DRAWN_MATCH {
            failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
        }
        if turned >= DRAWN_MATCH {
            failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned));
        }
        if on_matched * 2 < changed {
            failures.push(format!("{model}: with the stage only {on_matched} of the {changed} pixels it changes match GL"));
        }
        if off_matched * 2 >= changed {
            failures.push(format!("{model}: without the stage {off_matched} of the {changed} pixels it changes still match GL: the gate cannot see it"));
        }
        true
    }

    fn shot(model: &str, kind: &str) -> Shot {
        Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) }
    }

    /// Every sprite-gate feature left out but the screen effects.
    fn options() -> ShotOptions {
        let mut options = ShotOptions::new(GameId::HaloReach);
        options.no_prt = true;
        options.dropped = LEFT_OUT.iter().filter(|path| **path != GEN3_SCREEN_EFFECTS).map(|path| (*path).to_owned()).collect();
        options
    }

    /// `cases` (model, kind) shot by GL with `options` and drawn by ours
    /// with `switches` and `with` against `without` (the stage's control).
    fn post_gate(name: &str, cases: &[(&str, &str)], options: &ShotOptions, switches: ObjectFeatureSwitches, with: Post, without: Post) {
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for (model, kind) in cases {
            let shot = shot(model, kind);
            let frame = shot_frame(&source, &shot, options).frame;
            let (on, stats, notes) = match ours(&source, gpu, &frame, switches, with, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let gl = golden_pixels(name, &shot, options, &on);
            let Ok((off, _, _)) = ours(&source, gpu, &frame, switches, without, false) else { continue };
            let Ok((turned, _, _)) = ours(&source, gpu, &frame, switches, with, true) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(&gl, &on, background);
            let turned = drawn_match(&gl, &turned, background);
            let (colour, alpha_only, mean) = misses(&gl, &on);
            eprintln!("NOTE {name} {model}: misses: {colour} on colour (mean ours−GL {mean:.2?} steps), {alpha_only} on alpha alone");
            if with == Post::WithShaders && !notes.iter().any(|note| note.ends_with("undrawn: 0")) {
                failures.push(format!("{model}: a frame-end screen shader was left undrawn ({})", notes.join("; ")));
            }
            gated += usize::from(judge(&mut failures, name, model, &stats, drawn, turned, stage_pixels(&on, &off, &gl), &notes));
        }
        if gated == 0 {
            failures.push(format!("{name}: no kit object shows the stage: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The frame-end screen shaders (S4-SCREEN): the Forge orbs whose
    /// effects carry a `shader_screen` (`olde_timey`: the picture through
    /// `base_map`'s screen extern, scratches `detail_map_a`, tint and add;
    /// `eerie`: clouds and a warp), with their effects' composite settings
    /// on both sides. Control: the post without the screen shaders.
    #[test]
    fn reach_object_screen_shaders_match_the_gl_preview() {
        let cases = [("objects\\levels\\shared\\screen_fx_orb\\fx\\olde_timey", "crate"), ("objects\\levels\\shared\\screen_fx_orb\\fx\\eerie", "crate")];
        let switches = ObjectFeatureSwitches { screen: true, ..ObjectFeatureSwitches::default() };
        post_gate("reach_object_screen_shaders_match_the_gl_preview", &cases, &options(), switches, Post::WithShaders, Post::Plain);
    }
}

// moved from blam-render render/render_lens_flares_halo4.rs
/// The kit check: the GPU's twin agrees with the GL preview's draws.
#[cfg(all(test, any(target_os = "macos", windows)))]
mod halo4_object_flares_kit {
    use crate::app::model_preview::tests::engine_d::picture::*;
    use blam_render::render::render_lens_flares_halo4::*;
    use blam_sim::effects::lens_flares_halo4::H4FlareView;
    use blam_sim::render::render_view::camera_view_frame;
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use blam_tags::game::GameId;

    /// The Jackal (its sniper eye: `h4::flares`' kit test) and the forge's
    /// white light, each with the yaw it is shot from.
    ///
    /// The Jackal is seen from in front (S4-H4): its eye flares face the
    /// way it does (+x, the marker's forward) and go out past their 25°
    /// cone (`H4FlareAt::draws`, `cutoff`). At the shared yaw of 0.6 the eye
    /// sits at (−sin 0.6, −cos 0.6), behind its left shoulder, so neither
    /// picture drew a flare (switch-failures-4: 0 patches, 0 of 25
    /// reflections, the flares changed 0 pixels, flares off matched as
    /// well as on). Yaw −π/2 puts the eye on +x (`eye_position`: view
    /// (0, −d, 0) unrotated); 0.15 off it keeps the turned control (0.3 rad
    /// more) a different picture.
    ///
    /// Each candidate names the model variant it is shot in (F5-H4RE). The
    /// Jackal's `fx_sniper_eye` markers (all four flares' and the glow's
    /// marker) are the `armor_pieces` region's `sniper` and `sniper_0x`
    /// permutations' alone (`marker groups[16]`: region 1, permutations 1,
    /// 16 to 19), and `object_get_markers_by_string_id` finds only the shown
    /// permutations' markers (`FeatureShown`), so under the default variant
    /// `minor` the game makes no sniper eye flare, and neither preview drew
    /// one (switch-failures-5: 0 patches, 0 of 25 reflections, after the
    /// yaw fix). The model's `sniper` variant shows permutation 1.
    const CANDIDATES: [(&str, &str, f32, Option<&str>); 2] = [
        ("objects\\characters\\storm_jackal\\storm_jackal", "biped", -std::f32::consts::FRAC_PI_2 + 0.15, Some("sniper")),
        ("objects\\levels\\forge\\ff_light_white\\ff_light_white", "crate", 0.6, None),
    ];

    fn options(variant: Option<&str>) -> ShotOptions {
        let mut options = ShotOptions::new(GameId::Halo4);
        options.dropped = PLAIN_DROPPED.iter().filter(|name| **name != "h4.flares").map(|name| (*name).to_owned()).collect();
        options.variant = variant.map(str::to_owned);
        options
    }

    fn shot(model: &str, kind: &str, yaw: f32) -> Shot {
        Shot { model: model.to_owned(), shaders: true, lights: true, yaw, pitch: 0.1, kind: Some(kind.to_owned()) }
    }

    /// The GPU's twin (`occluded` of the opacity-1 draws) is the GL
    /// preview's `draws` at every visibility, on every flare of the
    /// candidates (the control: at the least visibility both are empty).
    #[test]
    fn the_occlusion_twin_is_the_gl_previews_draws() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("the_occlusion_twin_is_the_gl_previews_draws: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut compared = 0;
        let mut failures = Vec::new();
        for (model, kind, yaw, variant) in CANDIDATES {
            let loaded = shot_frame(&source, &shot(model, kind, yaw), &options(variant));
            let frame = &loaded.frame;
            let camera = &frame.camera;
            let eyes = camera_view_frame(camera);
            let projector = |point: [f32; 3]| project(camera, eyes.eye, eyes.forward, point);
            let view = H4FlareView { eye: eyes.eye, forward: eyes.forward, right: eyes.right, up: eyes.up, viewport: SHOT_SIZE.map(|side| side as f32), project: &projector };
            let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
            eprintln!("NOTE {model}: {} flares", frame.preview.h4.flares.len());
            for (index, at) in frame.preview.h4.flares.iter().enumerate() {
                let values = frame.function_values_of_object(at.object);
                let colors = frame.change_colors_of_object(at.object);
                let base = at.reflection_draws(values, &colors, bones, &view, frame.time);
                for visibility in [0.04, 0.06, 0.2, 0.4, 1.0] {
                    let theirs = at.draws(values, &colors, bones, &view, frame.time, visibility);
                    let ours = occluded(&base, at.occlusion_rule(), visibility);
                    compared += 1;
                    let close = |a: &[f32; 4], b: &[f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-5 * x.abs().max(y.abs()).max(1.0));
                    let same = theirs.len() == ours.len()
                        && theirs.iter().zip(&ours).all(|(a, b)| {
                            a.image == b.image && a.mirror == b.mirror && a.flip == b.flip && close(&a.center_rotation, &b.center_rotation) && close(&a.scale, &b.scale) && close(&a.modulation, &b.modulation) && close(&a.tint, &b.tint) && close(&a.origin_bounds, &b.origin_bounds)
                        });
                    if !same {
                        failures.push(format!("{model} flare {index} at {visibility}: GL {theirs:?}, ours {ours:?}"));
                    }
                }
            }
        }
        eprintln!("NOTE {compared} flare visibilities compared");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
