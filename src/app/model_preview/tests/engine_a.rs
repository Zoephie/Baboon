//! Kit tests that moved back from blam-render: they load objects through the
//! object view's own load (`next::harness::object_shot`, `object_goldens`,
//! `load_model_preview`), which is Baboon's.

// moved from blam-render render/render_lens_flares.rs
/// The flare gate: the Warthog (its running headlights) and the Sentinel
/// constructor (its eye light's flare), each flare's scale forced on. The
/// share is FL-CORE's CPU count (`count_patch`) of the depth the object
/// frame drew, fixed into the draw; the GPU resolve has FL-CORE's own GPU
/// test, and the host runs it ([`Halo3ObjectFlares::frame_pass`]).
///
/// The constructor is looked at from in front (yaw −1). Its `eyelight`
/// flare (`fx\eyelight\eyelight`) has a falloff angle of 60° and a cutoff
/// of 120° about its marker's forward, which is the body's +x (the marker
/// turns 15° about y, undoing `root_body`'s rest turn). The shots' usual
/// yaw (0.6, pitch 0.25) puts the eye at (−0.55, −0.80, 0.25) of the
/// way out, 123° off that forward: past the cutoff, so
/// `lens_flare_evaluate_parameters`' cone (Ares `render_lens_flares.cpp`
/// 831-866; `Gen3FlareAt::parameters` here and in the GL) leaves it no
/// brightness, and neither picture drew it (switch failures 5: the off
/// control matched 100%). From yaw −1 the eye is 35° off (51° turned by
/// the control's 0.3), inside the falloff.
#[cfg(all(test, target_os = "macos"))]
mod halo3_object_flares_gate {
    use crate::app::model_preview::tests::engine_d::sprite_gate::Attached;
    use crate::app::model_preview::tests::engine_d::sprite_gate::SpriteCase;
    use crate::app::model_preview::tests::engine_d::sprite_gate::run_sprite_cases;
    use std::sync::Arc;
    use blam_render::render::render_lens_flares::*;
    use blam_render::render::render::ModelGpuFrame;
    use blam_render::render::render_stages::FrameDesc;
    use blam_sim::render::render_view::View;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use blam_render::rasterizer::rasterizer_occlusion_queries::count_patch;
    use blam_render::rasterizer::rasterizer_readback::read_back_depth;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_tags::game::GameId;

    fn flare_scales(frame: &ModelGpuFrame) -> Vec<String> {
        frame.preview.gen3.flares.iter().flat_map(|at| at.scale_names().map(str::to_owned)).filter(|name| !name.is_empty()).collect()
    }

    fn attach(built: &mut blam_render::render::views::object_view::Halo3ObjectScene, frame: &ModelGpuFrame) -> Result<Attached, String> {
        let flares = Arc::new(Halo3ObjectFlares::attach(frame, &mut built.scene).ok_or_else(|| "the object has no flares".to_owned())?);
        let mut notes = flares.notes.clone();
        notes.push(format!("{} flares", frame.preview.gen3.flares.len()));
        let (baked, staged, counted, fixed) = (Arc::clone(&flares), Arc::clone(&flares), Arc::clone(&flares), Arc::clone(&flares));
        Ok(Attached {
            instances: flares.visible(),
            bake: Box::new(move |frame: &ModelGpuFrame| baked.bake(frame, SHOT_SIZE)),
            stages: Box::new(move |desc: &mut FrameDesc| staged.add_flare_stage(desc)),
            off_stages: None,
            drawn: Box::new(move || counted.counts().0),
            between: Some(Box::new(move |gpu: &Gpu, targets: &SceneTargets, view: &View| {
                let depth = read_back_depth(gpu, &targets.depth);
                let size = targets.size;
                let at = |texel: [i32; 2]| depth.get(texel[1] as usize * size[0] as usize + texel[0] as usize).copied().unwrap_or(0.0);
                let shares = fixed.patches().iter().map(|patch| count_patch(at, size, patch, view.depth).and_then(|counts| counts.share())).collect();
                fixed.fix_shares(shares);
            })),
            notes,
        })
    }

    #[test]
    fn halo3_object_flares_match_the_gl_preview() {
        run_sprite_cases(
            "halo3_object_flares_match_the_gl_preview",
            GameId::Halo3,
            &[
                SpriteCase { model: "objects\\vehicles\\warthog\\warthog", kind: "vehicle", keep: &["gen3.flares"], force: flare_scales, time: 0.0, yaw: 0.6, aim: None },
                SpriteCase {
                    model: "objects\\levels\\multi\\s3d_edge\\sentinel_edge\\sentinel_constructor_edge",
                    kind: "creature",
                    keep: &["gen3.flares"],
                    force: flare_scales,
                    time: 0.0,
                    // In front, inside its flare's cone (the gate's doc).
                    yaw: -1.0,
                    aim: None,
                },
            ],
            &attach,
        );
    }
}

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
/// The post gates (macOS, the GL oracle). Neither stage can be dropped
/// from the GL preview on its own, so each compares our frame with and
/// without the stage: the pixels the stage changes here must match the GL
/// picture (the feature on) where they changed (and the frame without it
/// must not), the whole picture at 98 % of drawn pixels, the turned camera
/// must fail. Our frames are the features' own (`ReachObjectFeatures`, whose
/// post this is), with the post left out for the control: S4-SCREEN found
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
        /// The features' post left out (the control).
        Without,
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
            Post::Without => features.post = None,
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
        let desc = features.frame(composite, frame.background);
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
        let visible = features.visible();
        let view = View::of_orbit(&shown.camera, SHOT_SIZE);
        let (pixels, stats) = draw(gpu, &mut caches, &desc, &built.scene, &visible, &view, None);
        Ok((pixels, stats, notes))
    }

    /// [`drawn_match`] over the pixels `gl` or `wgpu` draws or `also` draws
    /// (the GL picture without camo: full camo on a flat backdrop shows the
    /// backdrop, so the object's outline joins the pixels compared).
    fn drawn_match_over(gl: &[u8], wgpu: &[u8], also: &[u8], background: [u8; 3]) -> f64 {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0usize, 0usize);
        for ((a, b), c) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()).zip(also.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) || drawn(c) {
                union += 1;
                matched += usize::from(matches(a, b));
            }
        }
        matched as f64 / union.max(1) as f64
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

    /// The camo's bloom source: full camo with the bloom on (the spartans,
    /// the warthog), over the light theme's bright backdrop. Without the
    /// source the bloom takes the backdrop the camo lets through and blooms
    /// round the object (`halo_3_camo_with_bloom_only_adds_light`, the GL
    /// preview's own test of it, runs the light theme for that); over the
    /// dark theme's the backdrop is below the bloom's curve and the stage
    /// changed nothing (`switch-failures-4`). The full camo shows only the
    /// backdrop, so the drawn match runs over the object's outline as well
    /// (the GL picture without camo), and the camera is proven on the object
    /// without camo (ours without camo against GL's; turned, that must
    /// fail), as `reach_object_camo_matches_the_gl_preview` does.
    #[test]
    fn reach_object_camo_bloom_source_matches_the_gl_preview() {
        let name = "reach_object_camo_bloom_source_matches_the_gl_preview";
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let cases = [("objects\\characters\\spartans\\spartans", "biped"), ("objects\\vehicles\\human\\warthog\\warthog", "vehicle")];
        let mut on_options = options();
        on_options.dropped.push(GEN3_SCREEN_EFFECTS.to_owned());
        on_options.bloom = true;
        on_options.light_theme = true;
        let mut off_options = on_options.clone();
        on_options.camo = true;
        off_options.camo = false;
        let camo = ObjectFeatureSwitches { bloom: true, camo: true, ..ObjectFeatureSwitches::default() };
        let plain = ObjectFeatureSwitches { bloom: true, ..ObjectFeatureSwitches::default() };
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for (model, kind) in cases {
            let shot = shot(model, kind);
            let frame = shot_frame(&source, &shot, &on_options).frame;
            let frame_off = shot_frame(&source, &shot, &off_options).frame;
            let (with, stats, notes) = match ours(&source, gpu, &frame, camo, Post::Plain, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let Ok((without, _, _)) = ours(&source, gpu, &frame, camo, Post::Without, false) else { continue };
            let Ok((uncamo, _, _)) = ours(&source, gpu, &frame_off, plain, Post::Plain, false) else { continue };
            let (golden_on, golden_off) = (golden_pixels("reach_object_camo_bloom_source", &shot, &on_options, &with), golden_pixels("reach_object_camo_bloom_source", &shot, &off_options, &uncamo));
            let (gl_on, gl_off) = (&golden_on, &golden_off);
            let Ok((uncamo_turned, _, _)) = ours(&source, gpu, &frame_off, plain, Post::Plain, true) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match_over(gl_on, &with, gl_off, background);
            let off_drawn = drawn_match(gl_off, &uncamo, background);
            eprintln!("NOTE {name} {model}: without camo {:.2}% of drawn pixels match the GL picture without it", 100.0 * off_drawn);
            if off_drawn < DRAWN_MATCH {
                failures.push(format!("{model}: without camo {:.2}% of drawn pixels match, under {:.0}%", 100.0 * off_drawn, 100.0 * DRAWN_MATCH));
            }
            let turned = drawn_match(gl_off, &uncamo_turned, background);
            gated += usize::from(judge(&mut failures, name, model, &stats, drawn, turned, stage_pixels(&with, &without, gl_on), &notes));
        }
        if gated == 0 {
            failures.push(format!("{name}: no kit object shows the stage: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The screen effect whose blurring definition the blur gate lays over
    /// its object (`flash`: horizontal and vertical blur 10, 10 units, half a
    /// second; `harness/frame_cost.rs`'s `frame_cost_blur_space` takes the
    /// same). No Reach kit object blurs at rest: the only four blurring
    /// `area_screen_effect`s hang off a damage transition
    /// (`generator_x_large`), the health pickup's (a biped's) and two
    /// cinematics, and the Forge orbs the round-4 gate tried blur nothing
    /// (every `horizontal blur` and `vertical blur` 0: `switch-failures-4`).
    const BLUR_SCREEN_EFFECT: &str = "fx\\fx_library\\explosions\\reach_test_explosion_large\\reach_test_explosion_large";

    /// The blur: the warthog under [`BLUR_SCREEN_EFFECT`]'s blurring
    /// definition (both sides through `ShotOptions::screen_effect`) at 0.2 s,
    /// inside its life and past Reach's strict delay.
    #[test]
    fn reach_object_blur_matches_the_gl_preview() {
        let mut options = options();
        options.screen_effect = Some(BLUR_SCREEN_EFFECT.to_owned());
        options.time = 0.2;
        let switches = ObjectFeatureSwitches { screen: true, ..ObjectFeatureSwitches::default() };
        post_gate("reach_object_blur_matches_the_gl_preview", &[("objects\\vehicles\\human\\warthog\\warthog", "vehicle")], &options, switches, Post::Plain, Post::Without);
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
/// The kit checks: the GPU's twin agrees with the GL preview's draws, and
/// the gate against the GL picture.
#[cfg(all(test, any(target_os = "macos", windows)))]
mod halo4_object_flares_kit {
    use blam_render::render::views::object_view_halo4::{H4ObjectFeatures, H4ObjectScene};
    use crate::app::model_preview::tests::engine_d::picture::*;
    use std::sync::Arc;
    use blam_render::render::render_lens_flares_halo4::*;
    use blam_render::render::render::ModelGpuFrame;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::views::render_object_view::FramePass;
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
    use blam_sim::effects::lens_flares_halo4::H4FlareView;
    use blam_sim::render::render_view::camera_view_frame;
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use blam_render::harness::device;
    use blam_render::render::views::render_object_view::{ObjectDraw, draw_with_frame};
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render::FrameStats;
    use blam_tags::game::GameId;
    use blam_tags::tag_file_backends::TagSource;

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

    /// The object frame as the host's `H4Draw` draws it, its flares
    /// attached by the frame itself (the hookup in notes-of-h4.md) and their
    /// resolve encoded where `frame_passes` asks.
    struct FlaredDraw {
        built: H4ObjectScene,
    }

    impl ObjectDraw for FlaredDraw {
        fn name(&self) -> &'static str {
            "Halo 4 with flares"
        }
        fn scene(&self) -> &Scene {
            &self.built.scene
        }
        fn visible(&self) -> VisibleSet {
            self.built.visible()
        }
        fn register(&self, cache: &mut ShaderCache) {
            self.built.register(cache);
        }
        fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
            self.built.bake(frame, size);
        }
        fn frame_desc(&self, frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
            self.built.frame_desc(frame.background)
        }
        fn frame_passes(&self, frame: &ModelGpuFrame, _size: [u32; 2]) -> Vec<(usize, Arc<dyn FramePass>)> {
            self.built.frame_passes(frame.background)
        }
        fn notes(&self) -> &[String] {
            &self.built.notes
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    /// `frame`'s object frame, its flares on when `flared`, as the host
    /// draws it; redrawn while pipelines build.
    fn picture(source: &TagSource, gpu: &'static blam_render::rasterizer::rasterizer::Gpu, frame: &ModelGpuFrame, flared: bool) -> Result<(Vec<u8>, FrameStats, Vec<String>), String> {
        let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), source);
        let features = H4ObjectFeatures { flares: flared && H4ObjectFeatures::of(frame).flares, ..H4ObjectFeatures::of(frame) };
        let built = object_scene(source, frame, &mut shaders, features)?;
        let draw = Arc::new(FlaredDraw { built });
        let shared: Arc<dyn ObjectDraw> = draw.clone();
        let mut caches = caches(gpu);
        shared.register(&mut caches.shaders);
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let mut last = None;
        for _ in 0..8 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("flare gate") });
            let stats = draw_with_frame(gpu, std::slice::from_ref(&shared), frame, &mut caches, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            let settled = stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((read_back_rgba8(gpu, &targets.ldr), stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let (pixels, stats) = last.expect("at least one round");
        let mut notes = draw.built.notes.clone();
        if let Some(flares) = &draw.built.flares {
            notes.push(format!("{} patches, {} of {} reflections draw", flares.patches().len(), flares.materials.iter().filter(|material| material.draws()).count(), flares.materials.len()));
        }
        Ok((pixels, stats, notes))
    }

    /// The gate (switch3.md): the GL picture with the object's flares
    /// against this one (≥98% of drawn pixels within 1.5/255); controls: the
    /// flares left out must disagree on a candidate, the camera turned 0.3
    /// rad must not match, and the flares must change at least 100 pixels.
    #[test]
    fn halo4_object_flares_match_the_gl_preview() {
        const NAME: &str = "halo4_object_flares_match_the_gl_preview";
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("{NAME}: kit skipped (no Halo 4 kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(NAME) else { return };
        let mut failures = Vec::new();
        let mut shown = 0;
        for (model, kind, yaw, variant) in CANDIDATES {
            let shot = shot(model, kind, yaw);
            let options = options(variant);
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            if let Some(name) = variant
                && !loaded.data.variants.iter().any(|known| known.name == name)
            {
                failures.push(format!("{model}: no variant {name}"));
                continue;
            }
            if frame.preview.h4.flares.is_empty() {
                eprintln!("NOTE {NAME} {model}: no flares: skipped");
                continue;
            }
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let (ours, stats, notes) = match picture(&source, gpu, frame, true) {
                Ok(made) => made,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let gl = golden_pixels(NAME, &shot, &options, &ours);
            for note in &notes {
                eprintln!("NOTE {NAME} {model}: {note}");
            }
            eprintln!("NOTE {NAME} {model}: {} draws, {} failed, errors {:?}", stats.draws, stats.pipelines_failed, stats.errors);
            let off = picture(&source, gpu, frame, false).map(|(pixels, ..)| pixels);
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            let turned = picture(&source, gpu, &turned, true).map(|(pixels, ..)| pixels);
            let (union, drawn) = drawn_match(&gl, &ours, background);
            let off_drawn = off.as_deref().map_or(1.0, |pixels| drawn_match(&gl, pixels, background).1);
            let turned_drawn = turned.as_deref().map_or(1.0, |pixels| drawn_match(&gl, pixels, background).1);
            let flare_pixels = off.as_deref().map_or(Vec::new(), |pixels| changed(&ours, pixels));
            eprintln!(
                "NOTE {NAME} {model}: drawn match {:.2}% of {union}; flares off {:.2}%; turned {:.2}%; the flares change {} pixels, {:.2}% match there",
                100.0 * drawn,
                100.0 * off_drawn,
                100.0 * turned_drawn,
                flare_pixels.len(),
                100.0 * match_over(&gl, &ours, &flare_pixels)
            );
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match with the flares, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned_drawn));
            }
            if off.is_err() || turned.is_err() {
                failures.push(format!("{model}: a control did not build"));
            }
            if off_drawn < DRAWN_MATCH && flare_pixels.len() >= FEWEST_FEATURE_PIXELS {
                shown += 1;
            } else {
                eprintln!("NOTE {NAME} {model}: without the flares the picture still matches, or they change too little: it shows too little here");
            }
        }
        if shown == 0 {
            failures.push("no candidate shows the flares: the off control never disagreed".to_owned());
        }
        assert!(failures.is_empty(), "{NAME}: {}", failures.join("\n"));
    }
}

// moved from blam-render render/render_lens_flares_reach/object.rs (it runs Reach's sprite gate, Baboon's)
/// The flare gate (macOS, the GL oracle): the GL preview's flares against
/// these, resolved by FL-CORE between the cheap particles and the flares.
#[cfg(all(test, target_os = "macos"))]
mod reach_object_flares_gate {
    use blam_render::gpu_particle::light_volume_gpu_reach::SpriteKinds;
    use crate::app::model_preview::tests::engine_d::reach_sprite_gate::Case;
    use crate::app::model_preview::tests::engine_d::reach_sprite_gate::Ours;
    use crate::app::model_preview::tests::engine_d::reach_sprite_gate::gate;
    use blam_sim::models::model_features::paths::GEN3_FLARES;
    use blam_render::render::views::object_view_reach::features::ObjectFeatureSwitches;

    /// The warthog's brake lights (`brakelights` forced on, its lens flares),
    /// a steady blue flare's effect scenery, and Beaver Creek's sun flare.
    /// Controls: the camera turned, and the object without its flares.
    #[test]
    fn reach_object_flares_match_the_gl_preview() {
        let cases = [
            Case { model: "objects\\vehicles\\human\\warthog\\warthog", kind: "vehicle", forced: &[("brakelights", 1.0)], time: None, framed: None },
            Case { model: "fx\\fx_library\\ambient\\lens_flares\\light_steady\\light_steady_blue_sm", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: None },
            Case { model: "levels\\dlc\\cex_beaver_creek\\fx\\sun_flare", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: None },
        ];
        gate("reach_object_flares_match_the_gl_preview", GEN3_FLARES, &cases, |turned| Ours { switches: ObjectFeatureSwitches::default(), sprites: SpriteKinds::NONE, flares: true, post: false, turned });
    }
}
