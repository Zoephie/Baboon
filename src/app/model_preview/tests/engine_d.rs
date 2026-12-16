//! Kit tests that moved back from blam-render: they load objects through the
//! object view's own load (`next::harness::object_shot`, `object_goldens`,
//! `load_model_preview`), which is Baboon's.


// moved from blam-render effects/tracers_halo4/object_tracers.rs
/// A picture of the object frame with features attached by the OF-H4 files
/// (their gates: the frame's own gate helpers are private to its module).
#[cfg(all(test, any(target_os = "macos", windows)))]
pub(in crate::app::model_preview) mod picture {
    use blam_render::render::views::object_view_halo4::H4CompositeSettings;
    use blam_render::render::views::object_view_halo4::H4ObjectFeatures;
    use blam_render::render::views::object_view_halo4::H4ObjectScene;
    use blam_render::render::views::object_view_halo4::h4_object_scene_with;
    use blam_render::effects::tracers_halo4::object_tracers::*;
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::render::render_view::DepthConvention;
    use blam_render::render::render_scene::Scene;
    use blam_sim::bitmaps::bitmap_images::Image;
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render_stages::StageDesc;
    use blam_render::render::render::run_frame;
    use blam_tags::tag_file_backends::TagSource;

    pub const TOLERANCE: f32 = 1.5 / 255.0;
    pub const DRAWN_MATCH: f64 = 0.98;
    pub const FEWEST_FEATURE_PIXELS: usize = 100;

    /// What the plain look leaves out of both pictures (the object frame
    /// gate's `PLAIN_DROPPED`).
    pub const PLAIN_DROPPED: [&str; 10] =
        ["h4.lights", "h4.cheap_lights", "h4.flares", "h4.tracers", "particles", "gen3.cheap_emitters", "gen3.flares", "gen3.light_volumes", "gen3.strips", "gen3.screen_effects"];

    /// `scene` drawn from `view`, redrawn while pipelines build.
    pub fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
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

    /// The pixels where `a` and `b` differ past the tolerance in a channel.
    pub fn changed(a: &[u8], b: &[u8]) -> Vec<usize> {
        let tolerance = TOLERANCE * 255.0;
        (0..a.len().min(b.len()) / 4).filter(|&at| a[at * 4..at * 4 + 4].iter().zip(&b[at * 4..at * 4 + 4]).any(|(x, y)| f32::from(x.abs_diff(*y)) > tolerance)).collect()
    }

    /// The share of `pixels` where `ours` is within the tolerance of `theirs`.
    pub fn match_over(theirs: &[u8], ours: &[u8], pixels: &[usize]) -> f64 {
        if pixels.is_empty() {
            return 1.0;
        }
        let tolerance = TOLERANCE * 255.0;
        let matched = pixels.iter().filter(|&&at| theirs[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).all(|(x, y)| f32::from(x.abs_diff(*y)) <= tolerance)).count();
        matched as f64 / pixels.len() as f64
    }

    /// Over the pixels either picture draws (off `background`): how many,
    /// and the share within the tolerance (the frame gate's `drawn_match`).
    pub fn drawn_match(theirs: &[u8], ours: &[u8], background: [u8; 3]) -> (usize, f64) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let pixels: Vec<usize> = (0..theirs.len().min(ours.len()) / 4).filter(|&at| drawn(&theirs[at * 4..at * 4 + 4]) || drawn(&ours[at * 4..at * 4 + 4])).collect();
        (pixels.len(), match_over(theirs, ours, &pixels))
    }

    /// The composite's settings for `frame`'s lookup, as the frame gate's.
    pub fn composite_settings(frame: &ModelGpuFrame) -> H4CompositeSettings {
        let grading = frame.preview.h4.color_grading.as_ref().and_then(|(image, ..)| match &**image {
            Image::Volume { width, height, depth, .. } => Some([*width, *height, *depth]),
            _ => None,
        });
        H4CompositeSettings::new(&Gen3ScreenSettings::default(), grading)
    }

    /// The object scene for `frame` drawing `features`.
    pub fn object_scene(source: &TagSource, frame: &ModelGpuFrame, shaders: &mut H4Shaders, features: H4ObjectFeatures) -> Result<H4ObjectScene, String> {
        h4_object_scene_with(source, frame, shaders, DepthConvention::GlFixup, &composite_settings(frame), features)
    }

    /// `new` inserted after the stage named `after` (at the end when none).
    pub fn insert_after(stages: &mut Vec<StageDesc>, after: &str, new: Vec<StageDesc>) {
        let at = stages.iter().position(|stage| stage.name == after).map_or(stages.len(), |at| at + 1);
        stages.splice(at..at, new);
    }

    /// A fresh cache set for `gpu`.
    pub fn caches(gpu: &Gpu) -> ResourceCaches {
        ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX })
    }
}

// moved from blam-render effects/tracers_halo4/object_tracers.rs
/// The GPU check of the trails (no GL oracle: the GL shot harness poses a
/// shot once, so a GL trail never moves; notes-of-h4.md): the pawn's
/// trailing tracers, its pose carried a unit a second toward its rest place
/// over a second at 60 Hz, drawn with the 128-profile mesh and with GL's own
/// count (the twin): they must match where the trail draws. Controls: the
/// trail changes at least 100 pixels against the frame without it (it must
/// disagree with the bare frame), and the same pose held still draws no
/// trail.
#[cfg(all(test, any(target_os = "macos", windows)))]
pub(in crate::app::model_preview) mod tracers_kit {
    use blam_render::gpu_particle::particle_block_halo4::object::object_particle_stage;
    use blam_render::render::views::object_view_halo4::H4ObjectFeatures;
    use super::picture::*;
    use blam_render::effects::tracers_halo4::object_tracers::*;
    use std::sync::Arc;
    use blam_render::gpu_particle::tracer_gpu_halo4::H4TracerDraws as _;
    use blam_render::gpu_particle::tracer_gpu_halo4::H4TracerFieldDraw as _;
    use blam_render::gpu_particle::tracer_gpu_halo4::H4TracerMaterial as _;
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::render::render_view::DepthConvention;
    use blam_render::render::render_scene::Scene;
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use blam_sim::render::render_view::View;
    use blam_render::harness::device;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_tags::game::GameId;

    /// `frame`'s pose carried by `by` (each node's translation).
    fn carried(frame: &ModelGpuFrame, by: [f32; 3]) -> Arc<Vec<[f32; 4]>> {
        let mut rows: Vec<[f32; 4]> = match &frame.bones {
            Some(bones) => bones.to_vec(),
            None => (0..frame.preview.nodes.len().max(1)).flat_map(|_| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]).collect(),
        };
        for node in rows.chunks_mut(3) {
            for (row, offset) in node.iter_mut().zip(by) {
                row[3] += offset;
            }
        }
        Arc::new(rows)
    }

    #[test]
    fn halo4_trailing_tracers_draw_behind_a_moving_object() {
        const NAME: &str = "halo4_trailing_tracers_draw_behind_a_moving_object";
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("{NAME}: kit skipped (no Halo 4 kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(NAME) else { return };
        let shot = Shot { model: "objects\\characters\\storm_pawn\\storm_pawn".to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("biped".to_owned()) };
        let mut options = ShotOptions::new(GameId::Halo4);
        options.dropped = PLAIN_DROPPED.iter().filter(|name| **name != "h4.tracers").map(|name| (*name).to_owned()).collect();
        let loaded = shot_frame(&source, &shot, &options);
        let rest = loaded.frame;
        let trailing = rest.preview.h4.tracers.iter().filter(|at| at.trails()).count();
        eprintln!("NOTE {NAME}: {} tracers, {trailing} trailing", rest.preview.h4.tracers.len());
        if trailing == 0 {
            eprintln!("NOTE {NAME}: the pawn has no trailing tracer: skipped");
            return;
        }
        let mut shaders = H4Shaders::new(&source);
        let mut built = object_scene(&source, &rest, &mut shaders, H4ObjectFeatures::PLAIN).expect("the pawn's scene");
        let mut notes = Vec::new();
        let moving = H4ObjectTrails::attach(&rest, &mut built.scene, &mut shaders, DepthConvention::GlFixup, &mut notes).expect("its trails attach");
        let still = H4ObjectTrails::attach(&rest, &mut built.scene, &mut shaders, DepthConvention::GlFixup, &mut notes).expect("its trails attach");
        // A second at 60 Hz, the pose a unit a second short of its rest place.
        let mut frame = rest.clone();
        for step in 0..=60 {
            let time = step as f32 / 60.0;
            frame.time = time;
            frame.bones = Some(carried(&rest, [0.0, time - 1.0, 0.0]));
            moving.bake(&frame, SHOT_SIZE);
            let mut held = rest.clone();
            held.time = time;
            still.bake(&held, SHOT_SIZE);
        }
        built.bake(&frame, SHOT_SIZE);
        let twin = H4ObjectTrails::attach_with(&frame, &mut built.scene, &mut shaders, DepthConvention::GlFixup, moving.sim(), TrailLayout::Exact, &mut notes);
        if let Some(twin) = &twin {
            twin.bake(&frame, SHOT_SIZE);
        }
        for note in &notes {
            eprintln!("NOTE {NAME}: {note}");
        }
        let mut caches = caches(gpu);
        built.register(&mut caches.shaders);
        moving.register(&mut caches.shaders);
        let mut desc = built.frame_desc(frame.background);
        insert_after(&mut desc.stages, "fringe", vec![object_particle_stage()]);
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let with = |extra: Vec<(u32, f32)>| {
            let mut visible: VisibleSet = built.visible();
            visible.instances.extend(extra);
            visible
        };
        let (bare, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &with(Vec::new()), &view);
        let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &with(moving.instances()), &view);
        eprintln!("NOTE {NAME}: {} draws, {} failed, errors {:?}; {} of {} trails draw", stats.draws, stats.pipelines_failed, stats.errors, moving.instances().len(), moving.materials.len());
        let mut failures = Vec::new();
        if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
            failures.push(format!("{} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
        }
        let trail = changed(&bare, &ours);
        eprintln!("NOTE {NAME}: the trail changes {} pixels", trail.len());
        if trail.len() < FEWEST_FEATURE_PIXELS {
            failures.push(format!("the moving trail changes {} pixels against the bare frame, under {FEWEST_FEATURE_PIXELS}", trail.len()));
        }
        // The control: held still, no trail draws (GL's `Render` skips it).
        if !still.instances().is_empty() {
            failures.push(format!("{} trails draw with the object at rest", still.instances().len()));
        }
        match &twin {
            Some(twin) => {
                twin.register(&mut caches.shaders);
                let (exact, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &with(twin.instances()), &view);
                let both: Vec<usize> = {
                    let mut pixels = trail;
                    pixels.extend(changed(&bare, &exact));
                    pixels.sort_unstable();
                    pixels.dedup();
                    pixels
                };
                let share = match_over(&exact, &ours, &both);
                let bare_share = match_over(&exact, &bare, &both);
                eprintln!("NOTE {NAME}: over {} trail pixels the 128-profile mesh matches GL's count {:.2}%, the bare frame {:.2}%", both.len(), 100.0 * share, 100.0 * bare_share);
                if share < DRAWN_MATCH {
                    failures.push(format!("the 128-profile mesh matches GL's own count on {:.2}% of the trail's pixels, under {:.0}%", 100.0 * share, 100.0 * DRAWN_MATCH));
                }
                if bare_share >= DRAWN_MATCH {
                    failures.push(format!("the bare frame matches the twin on {:.2}% of the trail's pixels: the check cannot see the trail", 100.0 * bare_share));
                }
            }
            None => failures.push("the twin with GL's own count did not attach: no trail draws at the end".to_owned()),
        }
        assert!(failures.is_empty(), "{NAME}: {}", failures.join("\n"));
    }
}

// moved from blam-render gpu_particle/light_volume_gpu.rs
/// The OF-H3 sprite gates' runner: a kit object drawn by the GL preview with
/// only the features a case keeps, and by Halo 3's featured object frame
/// with the case's feature attached ([`Attached`]); ≥98% of drawn pixels
/// within 1.5/255, with the camera turned 0.3 rad and the feature's stages
/// left out as controls (both must disagree).
#[cfg(all(test, target_os = "macos"))]
pub(in crate::app::model_preview) mod sprite_gate {
    use super::super::engine_b::features_gate::DRAWN_MATCH;
    use super::super::engine_b::features_gate::TOLERANCE;
    use blam_render::render::views::object_view::features::Halo3ObjectFeatures;
    use blam_render::render::views::object_view::features::halo3_featured_object_frame;
    use blam_render::render::views::object_view::features::halo3_frame_lights;
    use blam_render::render::views::object_view::CompositeSettings;
    use blam_render::render::views::object_view::Halo3ObjectScene;
    use blam_render::render::views::object_view::halo3_object_scene_with;
    use blam_sim::models::model_features::paths::H3_LIGHTS;
    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_sim::render::render_view::DepthConvention;
    use blam_render::render_methods::render_method_submit::Halo3MaterialExtras;
    use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Shaders;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_tags::game::GameId;
    use blam_tags::tag_file_backends::TagSource;

    /// A case's change to the frame's stages.
    pub type StagesFn = Box<dyn Fn(&mut FrameDesc)>;
    /// A step between the object's draw and the feature's.
    pub type BetweenFn = Box<dyn Fn(&Gpu, &SceneTargets, &View)>;
    /// Where a case looks: a focus and a zoom, from the frame.
    pub type AimFn = fn(&ModelGpuFrame) -> Option<([f32; 3], f32)>;

    /// Every sprite feature the GL preview draws, of which a case keeps some.
    pub const SPRITES: [&str; 7] = ["particles", "antennas", "gen3.cheap_emitters", "gen3.flares", "gen3.light_volumes", "gen3.strips", "gen3.screen_effects"];

    /// What a case's feature put in the scene, and how it draws.
    pub struct Attached {
        /// Its scene instances, drawn whole.
        pub instances: Vec<(u32, f32)>,
        /// Its per-frame work (after the object's own bake).
        pub bake: Box<dyn Fn(&ModelGpuFrame)>,
        /// Its stages and targets into the object's frame.
        pub stages: StagesFn,
        /// The off control's stages (none: the object's frame alone).
        pub off_stages: Option<StagesFn>,
        /// How many of its things drew at the last bake (0 fails the case).
        pub drawn: Box<dyn Fn() -> usize>,
        /// A step between the object's draw and the feature's (the flares'
        /// CPU count of the drawn depth), given the targets of the draw.
        pub between: Option<BetweenFn>,
        pub notes: Vec<String>,
    }

    /// One object and what it keeps.
    pub struct SpriteCase {
        pub model: &'static str,
        pub kind: &'static str,
        /// The sprite features the GL picture keeps ([`SPRITES`]' names).
        pub keep: &'static [&'static str],
        /// The functions to force to 1 in both pictures (an effect's scale,
        /// which a still at rest leaves off), read off the loaded frame.
        pub force: fn(&ModelGpuFrame) -> Vec<String>,
        /// The shot's time.
        pub time: f32,
        /// The camera's yaw about the object (0.6, the shots' usual, looks
        /// from behind its left; −π/2 is head on, 0 its right side). A
        /// feature that faces one way (a flare's cone) is looked at from
        /// where the game shows it.
        pub yaw: f32,
        /// Where both pictures look, read off the loaded frame (with the
        /// case's functions forced): the point
        /// orbited (the model's space) and the zoom (times the fit); none
        /// fits the whole object. A feature too small to see in the
        /// object's fit (Halo 3's leaves) is looked at where it is.
        pub aim: Option<AimFn>,
    }

    /// The case's GL picture and the feature-on, feature-off and turned
    /// wgpu pictures compared.
    pub struct SpriteOutcome {
        pub union: usize,
        pub drawn: f64,
        pub off: f64,
        pub turned: f64,
        pub things: usize,
        /// Pixels the feature's stages change in the wgpu picture (on
        /// against off, beyond the tolerance).
        pub changed: usize,
        /// Drawn pixels that miss the GL picture, and their box
        /// (`[x0, y0, x1, y1]`, in rows as read back).
        pub misses: (usize, Option<[usize; 4]>),
        pub stats: FrameStats,
        pub notes: Vec<String>,
    }

    /// `scene` drawn by `desc` from `view` with `visible`, redrawn until a
    /// frame draws with nothing waiting and nothing pending; the LDR
    /// picture, the stats and the targets it drew into.
    pub fn draw_visible(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats, SceneTargets) {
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
        let (ldr, stats) = last.expect("at least one round");
        (ldr, stats, targets)
    }

    /// How many pixels either picture draws, and the share of those that match.
    pub fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, f64) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0usize, 0usize);
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                if a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE) {
                    matched += 1;
                }
            }
        }
        (union, matched as f64 / union.max(1) as f64)
    }

    /// Whether two pixels agree within the gates' tolerance.
    fn agrees(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(y)) / 255.0 <= TOLERANCE)
    }

    /// How many pixels of `a` and `b` disagree.
    fn disagreeing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| !agrees(**x, **y)).count()
    }

    /// The drawn pixels (either picture off the background) where `wgpu`
    /// misses `gl`: how many, and their box, in rows as read back.
    fn missed_box(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, Option<[usize; 4]>) {
        let drawn = |pixel: &[u8; 4]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let width = SHOT_SIZE[0] as usize;
        let mut count = 0;
        let mut bounds: Option<[usize; 4]> = None;
        for (index, (a, b)) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()).enumerate() {
            if (drawn(a) || drawn(b)) && !agrees(*a, *b) {
                count += 1;
                let (x, y) = (index % width, index / width);
                bounds = Some(bounds.map_or([x, y, x, y], |[x0, y0, x1, y1]| [x0.min(x), y0.min(y), x1.max(x), y1.max(y)]));
            }
        }
        (count, bounds)
    }

    /// One case (struct doc).
    pub fn compare_sprites(
        gpu: &Gpu,
        source: &TagSource,
        game: GameId,
        case: &SpriteCase,
        attach: &dyn Fn(&mut Halo3ObjectScene, &ModelGpuFrame) -> Result<Attached, String>,
        gl_off: Option<&GlOff>,
    ) -> Result<SpriteOutcome, String> {
        let shot = Shot { model: case.model.to_owned(), shaders: true, lights: true, yaw: case.yaw, pitch: 0.25, kind: Some(case.kind.to_owned()) };
        let mut options = ShotOptions::new(game);
        let mut notes_aim = None;
        options.no_prt = true;
        options.time = case.time;
        options.dropped = SPRITES.iter().filter(|feature| !case.keep.contains(feature)).map(|feature| (*feature).to_owned()).collect();
        options.dropped.push(H3_LIGHTS.to_owned());
        let first = shot_frame(source, &shot, &options);
        for name in (case.force)(&first.frame) {
            if !options.forced.iter().any(|(known, _)| *known == name) {
                options.forced.push((name, 1.0));
            }
        }
        if let Some(aim) = case.aim {
            // Read off a frame with the case's functions forced, as both
            // pictures draw it (an effect forced on is there to aim at).
            let forced = shot_frame(source, &shot, &options);
            let (focus, scale) = aim(&forced.frame).ok_or_else(|| format!("{}: nothing of the feature to look at", case.model))?;
            options.focus = Some(focus);
            options.scale = Some(scale);
            notes_aim = Some(format!("looking at {focus:?}, {scale} times the fit"));
        }
        let loaded = shot_frame(source, &shot, &options);
        let frame = &loaded.frame;
        let mut shaders = Halo3Shaders::new(source);
        let mut built = halo3_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, Halo3MaterialExtras { prt: false, ..Halo3MaterialExtras::FEATURED })
            .map_err(|why| format!("{}: the scene did not build: {why}", case.model))?;
        let attached = attach(&mut built, frame)?;
        let lights = halo3_frame_lights(frame);
        let features = Halo3ObjectFeatures { particles: false, ..Halo3ObjectFeatures::of(&built, frame, lights.len()) };
        let mut notes = built.notes.clone();
        notes.extend(attached.notes.iter().cloned());
        notes.push(format!("forced {:?}", options.forced));
        notes.extend(notes_aim);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let background = frame.background;
        let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
        let settings = CompositeSettings::default();
        let plain = halo3_featured_object_frame(&features, &settings, background, SHOT_SIZE);
        let mut desc = plain.clone();
        (attached.stages)(&mut desc);
        let mut visible = built.visible();
        visible.instances.extend(attached.instances.iter().copied());
        let bake = |at: &ModelGpuFrame| {
            built.bake_lit(at, SHOT_SIZE, &halo3_frame_lights(at));
            (attached.bake)(at);
        };
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        bake(frame);
        if let Some(between) = &attached.between {
            let (_, _, targets) = draw_visible(gpu, &mut caches, &plain, &built.scene, &built.visible(), &view);
            between(gpu, &targets, &view);
        }
        let (ours, stats, _) = draw_visible(gpu, &mut caches, &desc, &built.scene, &visible, &view);
        let gl = golden_pixels("halo3_object_sprites", &shot, &options, &ours);
        // After the draw: a feed that makes its corners for the view it is
        // drawn from (the strips' and leaves') has none until then.
        let things = (attached.drawn)();
        let (union, drawn) = drawn_match(&gl, &ours, background_bytes);
        let mut off_desc = plain.clone();
        if let Some(off_stages) = &attached.off_stages {
            off_stages(&mut off_desc);
        }
        let off_picture = draw_visible(gpu, &mut caches, &off_desc, &built.scene, &visible, &view).0;
        let off = drawn_match(&gl, &off_picture, background_bytes).1;
        let changed = disagreeing(&ours, &off_picture);
        let misses = missed_box(&gl, &ours, background_bytes);
        if let Some(gl_off) = gl_off {
            match gl_off(&shot, &options, &off_picture) {
                Some(gl_without) => notes.extend(split_lines(&gl, &gl_without, &ours, &off_picture, background_bytes)),
                None => notes.push("no GL picture without the feature: no split".to_owned()),
            }
        }
        let mut turned = frame.clone();
        turned.camera.yaw += 0.3;
        let turned_view = View::of_orbit(&turned.camera, SHOT_SIZE);
        bake(&turned);
        if let Some(between) = &attached.between {
            let (_, _, targets) = draw_visible(gpu, &mut caches, &plain, &built.scene, &built.visible(), &turned_view);
            between(gpu, &targets, &turned_view);
        }
        let turned_picture = draw_visible(gpu, &mut caches, &desc, &built.scene, &visible, &turned_view).0;
        bake(frame);
        let turned = drawn_match(&gl, &turned_picture, background_bytes).1;
        Ok(SpriteOutcome { union, drawn, off, turned, things, changed, misses, stats, notes })
    }

    /// Every case on `game`'s kit, failing with each case's reasons; the
    /// counts and controls are printed.
    pub fn run_sprite_cases(
        test: &str,
        game: GameId,
        cases: &[SpriteCase],
        attach: &dyn Fn(&mut Halo3ObjectScene, &ModelGpuFrame) -> Result<Attached, String>,
    ) {
        run_sprite_cases_split(test, game, cases, attach, None);
    }

    /// [`run_sprite_cases`], each case's misses also split against the GL
    /// picture without the feature that `gl_off` takes ([`split_lines`]),
    /// printed with the case's notes.
    pub fn run_sprite_cases_split(
        test: &str,
        game: GameId,
        cases: &[SpriteCase],
        attach: &dyn Fn(&mut Halo3ObjectScene, &ModelGpuFrame) -> Result<Attached, String>,
        gl_off: Option<&GlOff>,
    ) {
        let Some(source) = kit_source(game) else {
            eprintln!("{test}: kit skipped (no {game:?} kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(test) else {
            return;
        };
        let mut failures = Vec::new();
        for case in cases {
            let model = case.model;
            match compare_sprites(gpu, &source, game, case, attach, gl_off) {
                Ok(outcome) => {
                    for note in &outcome.notes {
                        eprintln!("NOTE {model}: {note}");
                    }
                    let stats = &outcome.stats;
                    eprintln!(
                        "NOTE {model}: {} drawn by the feature; {} draws, {} waiting, {} failed, {} without pass, errors {:?}",
                        outcome.things, stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.errors
                    );
                    eprintln!(
                        "NOTE {model}: drawn {} pixels, {:.2}% match; off {:.2}%; turned {:.2}%",
                        outcome.union,
                        100.0 * outcome.drawn,
                        100.0 * outcome.off,
                        100.0 * outcome.turned
                    );
                    eprintln!("NOTE {model}: the feature changes {} pixels of the wgpu picture; {} drawn pixels miss the GL, within {:?}", outcome.changed, outcome.misses.0, outcome.misses.1);
                    if outcome.things == 0 {
                        failures.push(format!("{model}: the feature drew nothing to prove"));
                    }
                    if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                        failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
                    }
                    if outcome.union < 1000 {
                        failures.push(format!("{model}: only {} pixels drawn", outcome.union));
                    }
                    if outcome.drawn < DRAWN_MATCH {
                        failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * outcome.drawn, 100.0 * DRAWN_MATCH));
                    }
                    if outcome.off >= DRAWN_MATCH {
                        failures.push(format!("{model}: with the feature off it still matched {:.2}%: the feature is not seen", 100.0 * outcome.off));
                    }
                    if outcome.turned >= DRAWN_MATCH {
                        failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * outcome.turned));
                    }
                }
                Err(why) => failures.push(why),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// A case's golden without its feature, from the shot and options its
    /// golden was taken with and our picture without the feature (which
    /// blessing records); none: not taken.
    pub type GlOff = dyn Fn(&Shot, &ShotOptions, &[u8]) -> Option<Vec<u8>>;

    /// Where ours misses the GL picture, told apart by the pixels the GL's
    /// feature changes (F7-DIST, after F6-RELV's Reach `miss_split`): the GL
    /// picture with and without the feature against ours with and without.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct MissSplit {
        /// Pixels the GL's feature changes (GL with against without).
        pub gl_changed: usize,
        /// Pixels our feature changes (ours with against without).
        pub ours_changed: usize,
        /// Pixels both change.
        pub both_changed: usize,
        /// Misses (ours with against GL with) on the GL feature's pixels.
        pub on_feature: usize,
        /// Of those, where the base misses too (GL without against ours without).
        pub inherited: usize,
        /// Of those, where our feature left the pixel as it was.
        pub ours_unchanged: usize,
        /// Misses off the GL feature's pixels.
        pub off_feature: usize,
        /// Of those, where our feature changed the pixel (it reaches where the GL's does not).
        pub ours_reached: usize,
        /// The mean step (ours − GL, 8-bit) of the misses on the feature, per channel.
        pub step: [f64; 3],
    }

    pub fn miss_split(gl_on: &[u8], gl_off: &[u8], with: &[u8], without: &[u8]) -> MissSplit {
        let mut split = MissSplit::default();
        let mut sum = [0f64; 3];
        let pixels = texels(gl_on).iter().zip(texels(gl_off)).zip(texels(with)).zip(texels(without));
        for (((on, off), ours), base) in pixels {
            let gl_moved = !agrees(*on, *off);
            let ours_moved = !agrees(*ours, *base);
            split.gl_changed += usize::from(gl_moved);
            split.ours_changed += usize::from(ours_moved);
            split.both_changed += usize::from(gl_moved && ours_moved);
            if agrees(*on, *ours) {
                continue;
            }
            if gl_moved {
                split.on_feature += 1;
                split.inherited += usize::from(!agrees(*off, *base));
                split.ours_unchanged += usize::from(!ours_moved);
                for ((total, mine), theirs) in sum.iter_mut().zip(&ours[..3]).zip(&on[..3]) {
                    *total += f64::from(*mine) - f64::from(*theirs);
                }
            } else {
                split.off_feature += 1;
                split.ours_reached += usize::from(ours_moved);
            }
        }
        split.step = sum.map(|total| total / split.on_feature.max(1) as f64);
        split
    }

    /// How far a push is searched for each way, in pixels.
    const PUSH_RADIUS: i32 = 16;
    /// Every this many pixels each way, a push is read.
    const PUSH_STRIDE: usize = 2;
    /// A patch whose channels all span less than this (8-bit) is too flat to place.
    const PUSH_CONTRAST: u8 = 12;
    /// The most a placed 3×3 patch may differ by, summed over its 27 channels.
    const PUSH_FIT: u32 = 27 * 3;
    /// How much worse the best place not next to the best must be.
    const PUSH_MARGIN: u32 = 27;

    /// A picture's pixels.
    fn texels(picture: &[u8]) -> &[[u8; 4]] {
        picture.as_chunks::<4>().0
    }

    /// Where in `reference` the 3×3 patch of `moved` at (`x`, `y`) came from,
    /// as an offset in pixels (+y up the rows as read back), within
    /// [`PUSH_RADIUS`]: none for a flat patch, a poor fit, or a rival place
    /// nearly as good.
    fn best_offset(reference: &[[u8; 4]], moved: &[[u8; 4]], width: usize, x: usize, y: usize) -> Option<[i32; 2]> {
        let height = moved.len() / width;
        let at = |picture: &[[u8; 4]], x: i64, y: i64| -> Option<[u8; 4]> {
            (x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height).then(|| picture[y as usize * width + x as usize])
        };
        let (x, y) = (x as i64, y as i64);
        let (mut low, mut high) = ([u8::MAX; 3], [0u8; 3]);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let pixel = at(moved, x + dx, y + dy)?;
                for ((least, most), channel) in low.iter_mut().zip(high.iter_mut()).zip(&pixel[..3]) {
                    *least = (*least).min(*channel);
                    *most = (*most).max(*channel);
                }
            }
        }
        if (0..3).all(|channel| high[channel] - low[channel] < PUSH_CONTRAST) {
            return None;
        }
        let mut costs: Vec<(u32, [i32; 2])> = Vec::new();
        for oy in -PUSH_RADIUS..=PUSH_RADIUS {
            for ox in -PUSH_RADIUS..=PUSH_RADIUS {
                let mut cost = Some(0u32);
                'patch: for dy in -1..=1 {
                    for dx in -1..=1 {
                        let (Some(a), Some(b)) = (at(moved, x + dx, y + dy), at(reference, x + dx + i64::from(ox), y + dy + i64::from(oy))) else {
                            cost = None;
                            break 'patch;
                        };
                        cost = cost.map(|sum| sum + a[..3].iter().zip(&b[..3]).map(|(p, q)| u32::from(p.abs_diff(*q))).sum::<u32>());
                    }
                }
                if let Some(cost) = cost {
                    costs.push((cost, [ox, oy]));
                }
            }
        }
        let &(best, offset) = costs.iter().min_by_key(|(cost, _)| *cost)?;
        if best > PUSH_FIT {
            return None;
        }
        let rival = costs
            .iter()
            .filter(|(_, other)| (other[0] - offset[0]).abs().max((other[1] - offset[1]).abs()) >= 2)
            .map(|(cost, _)| *cost)
            .min()
            .unwrap_or(u32::MAX);
        (rival >= best.saturating_mul(3) / 2 + PUSH_MARGIN).then_some(offset)
    }

    /// The pushes each side's feature gave its pixels, read off the pictures
    /// (each picture with its feature against its own without), at the
    /// pixels both change where both reads hold.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct PushComparison {
        /// Pixels both pushes were read at.
        pub read: usize,
        /// The mean length of the GL's pushes and ours, in pixels.
        pub gl_length: f64,
        pub ours_length: f64,
        /// The mean pushes, `[x, y]` (+y up the rows as read back).
        pub gl_mean: [f64; 2],
        pub ours_mean: [f64; 2],
        /// Where the two are the same to the pixel.
        pub same: usize,
        /// Where they lean opposite ways across, and up.
        pub x_flipped: usize,
        pub y_flipped: usize,
    }

    pub fn push_comparison(gl_on: &[u8], gl_off: &[u8], with: &[u8], without: &[u8], width: usize) -> PushComparison {
        let [gl_on, gl_off, with, without] = [gl_on, gl_off, with, without].map(texels);
        let height = gl_on.len() / width;
        let mut out = PushComparison::default();
        let (mut gl_length, mut ours_length, mut gl_sum, mut ours_sum) = (0f64, 0f64, [0f64; 2], [0f64; 2]);
        let length = |offset: [i32; 2]| f64::from(offset[0]).hypot(f64::from(offset[1]));
        for y in (0..height).step_by(PUSH_STRIDE) {
            for x in (0..width).step_by(PUSH_STRIDE) {
                let index = y * width + x;
                if agrees(gl_on[index], gl_off[index]) || agrees(with[index], without[index]) {
                    continue;
                }
                let (Some(gl), Some(ours)) = (best_offset(gl_off, gl_on, width, x, y), best_offset(without, with, width, x, y)) else {
                    continue;
                };
                out.read += 1;
                gl_length += length(gl);
                ours_length += length(ours);
                gl_sum[0] += f64::from(gl[0]);
                gl_sum[1] += f64::from(gl[1]);
                ours_sum[0] += f64::from(ours[0]);
                ours_sum[1] += f64::from(ours[1]);
                out.same += usize::from(gl == ours);
                out.x_flipped += usize::from(gl[0] * ours[0] < 0);
                out.y_flipped += usize::from(gl[1] * ours[1] < 0);
            }
        }
        let count = out.read.max(1) as f64;
        out.gl_length = gl_length / count;
        out.ours_length = ours_length / count;
        out.gl_mean = gl_sum.map(|total| total / count);
        out.ours_mean = ours_sum.map(|total| total / count);
        out
    }

    /// The split's lines for a case's notes: the base's match, the misses
    /// told apart ([`miss_split`]) and the pushes compared ([`push_comparison`]).
    pub fn split_lines(gl_on: &[u8], gl_off: &[u8], with: &[u8], without: &[u8], background: [u8; 3]) -> Vec<String> {
        let (base_union, base) = drawn_match(gl_off, without, background);
        let split = miss_split(gl_on, gl_off, with, without);
        let push = push_comparison(gl_on, gl_off, with, without, SHOT_SIZE[0] as usize);
        vec![
            format!("split: the base (GL without the feature against ours without) matches {:.2}% of {base_union} drawn pixels", 100.0 * base),
            format!(
                "split: the GL's feature changes {} pixels, ours {}, both {}; misses on the GL feature's pixels {} ({} where the base misses too, {} that ours left unchanged; mean step ours−GL [{:.2}, {:.2}, {:.2}]), off them {} ({} that ours changed)",
                split.gl_changed,
                split.ours_changed,
                split.both_changed,
                split.on_feature,
                split.inherited,
                split.ours_unchanged,
                split.step[0],
                split.step[1],
                split.step[2],
                split.off_feature,
                split.ours_reached
            ),
            format!(
                "split: pushes read at {} pixels both change: mean length GL {:.2} px, ours {:.2} px (ours/GL {:.3}); mean GL [{:.2}, {:.2}], ours [{:.2}, {:.2}] (+y up); the same to the pixel at {}; opposite across at {}, up at {}",
                push.read,
                push.gl_length,
                push.ours_length,
                push.ours_length / push.gl_length.max(1e-9),
                push.gl_mean[0],
                push.gl_mean[1],
                push.ours_mean[0],
                push.ours_mean[1],
                push.same,
                push.x_flipped,
                push.y_flipped
            ),
        ]
    }

    /// The split counts each miss once: on the GL feature's pixels (where
    /// the base misses too, and where ours left the pixel unchanged) or off
    /// them (where ours reached). Controls: ours matching the GL everywhere
    /// counts no miss; a feature miss over a matching base is not inherited.
    #[test]
    fn the_miss_split_tells_the_features_misses_from_the_bases() {
        let pixels = |list: &[[u8; 4]]| list.concat();
        // 0: matched, unchanged. 1: the GL's feature changed it, ours too,
        // missed over a good base. 2: changed by the GL's, missed, its base
        // missed too and ours unchanged. 3: off the GL's feature, ours
        // changed it (ours reached). 4: off it, a base miss ours left.
        let gl_on = pixels(&[[10, 10, 10, 255], [100, 100, 100, 255], [100, 100, 100, 255], [50, 50, 50, 255], [50, 50, 50, 255]]);
        let gl_off = pixels(&[[10, 10, 10, 255], [20, 20, 20, 255], [20, 20, 20, 255], [50, 50, 50, 255], [50, 50, 50, 255]]);
        let with = pixels(&[[10, 10, 10, 255], [104, 100, 98, 255], [30, 20, 20, 255], [70, 50, 50, 255], [60, 50, 50, 255]]);
        let without = pixels(&[[10, 10, 10, 255], [20, 20, 20, 255], [30, 20, 20, 255], [50, 50, 50, 255], [60, 50, 50, 255]]);
        let split = miss_split(&gl_on, &gl_off, &with, &without);
        assert_eq!((split.gl_changed, split.ours_changed, split.both_changed), (2, 2, 1));
        assert_eq!((split.on_feature, split.inherited, split.ours_unchanged), (2, 1, 1));
        assert_eq!((split.off_feature, split.ours_reached), (2, 1));
        assert_eq!(split.step, [(4.0 - 70.0) / 2.0, (0.0 - 80.0) / 2.0, (-2.0 - 80.0) / 2.0]);
        // The control: ours matching everywhere misses nothing.
        let matched = miss_split(&gl_on, &gl_off, &gl_on, &gl_off);
        assert_eq!((matched.on_feature, matched.off_feature, matched.inherited), (0, 0, 0));
    }

    /// A noise picture, every pixel unlike its neighbours.
    fn noise(width: usize, height: usize) -> Vec<u8> {
        (0..width * height)
            .flat_map(|at| {
                let hash = |salt: u32| ((at as u32).wrapping_mul(2_654_435_761) ^ salt).wrapping_mul(2_246_822_519).rotate_left(13).wrapping_mul(3_266_489_917) >> 24;
                [hash(1) as u8, hash(2) as u8, hash(3) as u8, 255]
            })
            .collect()
    }

    /// `picture` with each pixel inside `[x0, y0, x1, y1)` read from
    /// `offset` away.
    fn pushed(picture: &[u8], width: usize, [x0, y0, x1, y1]: [usize; 4], offset: [i32; 2]) -> Vec<u8> {
        let mut out = picture.to_vec();
        for y in y0..y1 {
            for x in x0..x1 {
                let from = ((y as i32 + offset[1]) as usize * width + (x as i32 + offset[0]) as usize) * 4;
                out[(y * width + x) * 4..][..4].copy_from_slice(&picture[from..from + 4]);
            }
        }
        out
    }

    /// The pushes read back are the ones made: the same push on both sides
    /// reads the same at every pixel read, with its length and mean. The
    /// control: ours pushed down where the GL's pushes up reads flipped up at
    /// every pixel read, never the same.
    #[test]
    fn the_push_comparison_reads_the_pushes_made() {
        let (width, height) = (64, 48);
        let base = noise(width, height);
        let region = [20, 16, 44, 32];
        let gl_on = pushed(&base, width, region, [3, 2]);
        let near = |got: [f64; 2], want: [f64; 2]| (got[0] - want[0]).abs() < 0.2 && (got[1] - want[1]).abs() < 0.2;
        let same = push_comparison(&gl_on, &base, &gl_on, &base, width);
        assert!(same.read > 20, "pushes read at {} pixels", same.read);
        assert_eq!(same.same, same.read, "the same pictures read the same");
        assert!((same.gl_length - 13f64.sqrt()).abs() < 0.2, "{same:?}");
        assert!(near(same.gl_mean, [3.0, 2.0]) && same.ours_mean == same.gl_mean, "{same:?}");
        assert_eq!((same.x_flipped, same.y_flipped), (0, 0));
        // A patch across the region's edge fits nowhere and is not read; the
        // tenth allowed below is for a chance fit there.
        let flipped_picture = pushed(&base, width, region, [3, -2]);
        let flipped = push_comparison(&gl_on, &base, &flipped_picture, &base, width);
        assert!(flipped.read > 20, "pushes read at {} pixels", flipped.read);
        assert!(flipped.y_flipped * 10 >= flipped.read * 9, "{flipped:?}");
        assert!(flipped.same * 10 <= flipped.read && flipped.x_flipped * 10 <= flipped.read, "{flipped:?}");
        assert!(near(flipped.ours_mean, [3.0, -2.0]) && near(flipped.gl_mean, [3.0, 2.0]), "{flipped:?}");
    }

    /// The particle stage (which draws the volumes, strips and leaves among
    /// the particles) into the frame, before the composite, as the featured
    /// frame places it, unless it has one.
    pub fn with_particle_stage(desc: &mut FrameDesc) {
        use blam_render::effects::effects::particle_stage;
        use blam_render::render::render_stages::TargetRef;
        if desc.stages.iter().any(|stage| stage.name == "particles") {
            return;
        }
        let at = desc
            .stages
            .iter()
            .position(|stage| stage.name == "camo bloom source" || blam_render::render::views::object_view::features::is_bloom_stage(stage.name) || stage.name == "composite")
            .unwrap_or(desc.stages.len());
        desc.stages.insert(at, particle_stage(TargetRef::Hdr, TargetRef::Depth));
    }
}

// moved from blam-render gpu_particle/light_volume_gpu.rs
/// The volume gate: the Sentinel constructor's `running` effect (a light
/// volume, a beam and an eye flare; only the volume kept) and the Master
/// Chief's flashlight, each effect's scale forced on.
///
/// The constructor's volume is the `running` effect's `light` event, which
/// waits out a delay of 10..40 s and then runs 3..5 s (the beam's `scan`
/// event: the same delay, 1..3 s; the effect runs its events in parallel).
/// The game rolls each event's delay and duration from the effect's seed
/// (`effect_start_event`, MCC halo3.dll 0x1803063E0; FX-AUDIT batch 3,
/// `effects::rolls`), so the two events no longer share the bounds'
/// middles. With the preview's seed for this effect the volume runs from
/// about 18.5 to 22.5 s and the beam from 29.5 to 31.5 s (a GL `shot`
/// sweep in half-second steps, H3-GATES); the old still at 26 s, inside
/// both middles (25 to 29 s), now falls between them and drew nothing in
/// either renderer. The case is a still at 20.5 s, the middle of the
/// volume's run.
///
/// The Master Chief's flashlight covered under 2% of the fitted picture
/// (the off control matched 98.06%), so both pictures look at the volumes
/// themselves (`volume_aim`), from the Chief's right (yaw 0: the beam
/// runs across the picture, not into it, and the Chief stands beside it,
/// not between it and the eye).
#[cfg(all(test, target_os = "macos"))]
pub(in crate::app::model_preview) mod light_volume_gate {
    use super::sprite_gate::{Attached, SpriteCase, run_sprite_cases, with_particle_stage};
    use blam_render::gpu_particle::light_volume_gpu::*;
    use std::sync::Arc;
    use blam_sim::models::model_features::paths::GEN3_LIGHT_VOLUMES;
    use blam_sim::render::render_view::camera_view_frame;
    use blam_render::render::render::ModelGpuFrame;
    use blam_tags::game::GameId;

    fn volume_scales(frame: &ModelGpuFrame) -> Vec<String> {
        frame.preview.gen3.light_volumes.iter().map(|at| at.scale_name().to_owned()).filter(|name| !name.is_empty()).collect()
    }

    /// How much of the picture's half height the volumes' reach takes.
    const VOLUME_SHARE: f32 = 0.8;

    /// Where the volume shots look: the middle of every shown volume's
    /// profile corners at the frame's time (as [`Halo3ObjectVolumes::bake`]
    /// makes them, from the loaded camera), zoomed so the farthest corner
    /// from it is [`VOLUME_SHARE`] of the half height (at scale 1 the fit
    /// shows `1 / clip_scale[1]` either side of the focus vertically).
    fn volume_aim(frame: &ModelGpuFrame) -> Option<([f32; 3], f32)> {
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let mut places: Vec<[f32; 3]> = Vec::new();
        for (index, at) in frame.preview.gen3.light_volumes.iter().enumerate() {
            if !frame.shown.is(GEN3_LIGHT_VOLUMES, index) || at.bitmap().is_none() {
                continue;
            }
            let values = frame.function_values_of_object(at.object);
            for quad in at.quads(values, bones, &view, frame.time, 0.0, 0.0) {
                places.extend(quad.corners.iter().map(|corner| [corner[0], corner[1], corner[2]]));
            }
        }
        if places.is_empty() {
            return None;
        }
        let count = places.len() as f32;
        let middle: [f32; 3] = std::array::from_fn(|axis| places.iter().map(|place| place[axis]).sum::<f32>() / count);
        let reach = places.iter().map(|place| (0..3).map(|axis| (place[axis] - middle[axis]).powi(2)).sum::<f32>().sqrt()).fold(0.0f32, f32::max);
        (reach > 0.0).then(|| (middle, VOLUME_SHARE / (frame.camera.clip_scale[1] * reach)))
    }

    fn attach(built: &mut blam_render::render::views::object_view::Halo3ObjectScene, frame: &ModelGpuFrame) -> Result<Attached, String> {
        let volumes = Arc::new(Halo3ObjectVolumes::attach(frame, &mut built.scene));
        let mut notes = volumes.notes.clone();
        notes.push(format!("{} of {} light volumes attached", volumes.materials.len(), frame.preview.gen3.light_volumes.len()));
        let (baked, counted) = (Arc::clone(&volumes), Arc::clone(&volumes));
        Ok(Attached {
            instances: volumes.visible(),
            bake: Box::new(move |frame: &ModelGpuFrame| baked.bake(frame)),
            stages: Box::new(with_particle_stage),
            off_stages: None,
            drawn: Box::new(move || counted.counts().1),
            between: None,
            notes,
        })
    }

    #[test]
    fn halo3_object_light_volumes_match_the_gl_preview() {
        run_sprite_cases(
            "halo3_object_light_volumes_match_the_gl_preview",
            GameId::Halo3,
            &[
                SpriteCase {
                    model: "objects\\levels\\multi\\s3d_edge\\sentinel_edge\\sentinel_constructor_edge",
                    kind: "creature",
                    keep: &["gen3.light_volumes"],
                    force: volume_scales,
                    time: 20.5,
                    yaw: 0.6,
                    aim: None,
                },
                SpriteCase {
                    model: "objects\\characters\\masterchief\\masterchief",
                    kind: "biped",
                    keep: &["gen3.light_volumes"],
                    force: volume_scales,
                    time: 0.0,
                    yaw: 0.0,
                    aim: Some(volume_aim),
                },
            ],
            &attach,
        );
    }
}

// moved from blam-render gpu_particle/contrail_gpu.rs
/// The strip and leaf gates: the Sentinel constructor's `running` beam
/// (its scale forced on; of the sprites only the strips kept), and the
/// shared leaf widget scenery (every listed sprite feature dropped: the
/// leaves are `h3.leaves`, Halo 3's own sprite, which no dropped feature
/// covers).
#[cfg(all(test, target_os = "macos"))]
pub(in crate::app::model_preview) mod contrail_gate {
    use super::sprite_gate::Attached;
    use super::sprite_gate::SpriteCase;
    use super::sprite_gate::run_sprite_cases;
    use super::sprite_gate::with_particle_stage;
    use blam_render::gpu_particle::contrail_gpu::*;
    use std::sync::Arc;
    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::effects::strips::Gen3StripAt;
    use blam_sim::effects::leaves_halo3::H3LeafField;
    use blam_tags::game::GameId;

    fn strip_scales(frame: &ModelGpuFrame) -> Vec<String> {
        frame.preview.gen3.strips.iter().map(|strip| strip.scale_name().to_owned()).filter(|name| !name.is_empty()).collect()
    }

    fn nothing(_: &ModelGpuFrame) -> Vec<String> {
        Vec::new()
    }

    fn attach(built: &mut blam_render::render::views::object_view::Halo3ObjectScene, frame: &ModelGpuFrame) -> Result<Attached, String> {
        let attached = Halo3ObjectStrips::attach(frame, &mut built.scene).ok_or_else(|| "the object has no strips or leaves".to_owned())?;
        let attached = Arc::new(attached);
        let mut notes = attached.notes.clone();
        notes.push(format!("{} strips, {} leaf systems, {} parts", frame.preview.gen3.strips.len(), frame.preview.h3.leaves.len(), attached.instances.len()));
        let (baked, counted) = (Arc::clone(&attached), Arc::clone(&attached));
        Ok(Attached {
            instances: attached.visible(),
            // The GL picture's particles are dropped, so no particle
            // carries a strip there either.
            bake: Box::new(move |frame: &ModelGpuFrame| baked.bake(frame, &|_: &Arc<Gen3StripAt>| Vec::new())),
            stages: Box::new(with_particle_stage),
            off_stages: None,
            drawn: Box::new(move || counted.counts().1),
            between: None,
            notes,
        })
    }

    /// The constructor's beam is the `running` effect's `scan` event: a delay
    /// of 10..40 s, then 1..3 s (parallel with the volume's `light`, 3..5
    /// s). The game rolls both from the effect's seed (`effect_start_event`,
    /// MCC halo3.dll 0x1803063E0; FX-AUDIT batch 3, `effects::rolls`): with
    /// the preview's seed the beam runs from about 29.5 to 31.5 s, and again
    /// near 52 s (a GL `shot` sweep, H3-GATES). The old still at 26 s, from
    /// the bounds' middles, now draws no beam in either renderer. The still
    /// is at 30.5 s.
    #[test]
    fn halo3_object_strips_match_the_gl_preview() {
        run_sprite_cases(
            "halo3_object_strips_match_the_gl_preview",
            GameId::Halo3,
            &[SpriteCase {
                model: "objects\\levels\\multi\\s3d_edge\\sentinel_edge\\sentinel_constructor_edge",
                kind: "creature",
                keep: &["gen3.strips"],
                force: strip_scales,
                time: 30.5,
                yaw: 0.6,
                aim: None,
            }],
            &attach,
        );
    }

    /// Half the height the leaf shot sees at its leaf. At 0.3 (round 4)
    /// the leaf drew 899 pixels, under the gates' 1000 (both pictures
    /// agreed on all of them: switch failures 5): the leaf's alpha-tested
    /// shape covers less of its disc than its `geometry scale` (0.03..0.04,
    /// the half-width) suggests. Half that view is four times the area.
    const LEAF_VIEW: f32 = 0.15;

    /// Where the leaf shot looks: the leaf nearest the system's origin at
    /// the still's time (the newest, still falling through the emission
    /// sphere), from a field stepped as both pictures step theirs (a fresh
    /// `H3LeafField` to the frame's time and load: the same pre-roll and
    /// seeds), zoomed so [`LEAF_VIEW`] is half the height. The whole
    /// object's fit cannot show them: the fitted GL picture drew no pixel
    /// (switch failures 4). By the tag and `leaf_system_update_physics`
    /// (Ares `objects/widgets/leaf_system.cpp`) that is the game's rule,
    /// not a bug: `outskirts_leaf`'s leaves have no vertical drag (`air
    /// friction XY and Z` 0.2..0) and gain their `mass` (0.22) of falling
    /// speed every update, so (worked by hand, not run) a leaf falls out of
    /// the 3-unit emission sphere within about a second of letting go, and
    /// at 3-4 cm one is a few pixels in the object's fit.
    fn leaf_aim(frame: &ModelGpuFrame) -> Option<([f32; 3], f32)> {
        let systems = &frame.preview.h3.leaves;
        let mut field = H3LeafField::default();
        field.advance(systems, frame.time, frame.geometry_id);
        let lighting = [[0.0; 4]; 10];
        // Each leaf is `LEAF_CORNERS / 64` corners (its 14 triangles).
        let per_leaf = LEAF_CORNERS as usize / 64;
        let mut nearest: Option<([f32; 3], f32)> = None;
        for (index, system) in systems.iter().enumerate() {
            let origin = system.origin();
            // A look whose image is missing draws nothing in either picture.
            for (look, _) in system.looks().iter().enumerate().filter(|(_, shader)| shader.is_some()) {
                let corners = field.vertices(index, system, &lighting, look);
                for leaf in corners.chunks_exact(per_leaf) {
                    let middle: [f32; 3] = std::array::from_fn(|axis| leaf.iter().map(|corner| corner.place[axis]).sum::<f32>() / per_leaf as f32);
                    let away = (0..3).map(|axis| (middle[axis] - origin[axis]).powi(2)).sum::<f32>();
                    if nearest.is_none_or(|(_, known)| away < known) {
                        nearest = Some((middle, away));
                    }
                }
            }
        }
        let (middle, _) = nearest?;
        // At scale 1 the fit shows `1 / clip_scale[1]` either side of the
        // focus vertically (`PreviewCamera::gpu_uniforms`' `fit`).
        Some((middle, 1.0 / (frame.camera.clip_scale[1] * LEAF_VIEW)))
    }

    /// `out_leaves` (`levels\shared\widgets\outskirts_leaf`), a still at
    /// two seconds, looking at its newest leaf ([`leaf_aim`]): the leaves
    /// start settled and fall on.
    #[test]
    fn halo3_object_leaves_match_the_gl_preview() {
        run_sprite_cases(
            "halo3_object_leaves_match_the_gl_preview",
            GameId::Halo3,
            &[SpriteCase { model: "levels\\shared\\widgets\\out_leaves", kind: "scenery", keep: &[], force: nothing, time: 2.0, yaw: 0.6, aim: Some(leaf_aim) }],
            &attach,
        );
    }
}

// moved from blam-render gpu_particle/light_volume_gpu_reach/object.rs
/// The sprite gates (macOS, the GL oracle): each kind against the GL
/// preview's sprite pass on kit objects that show it, every other sprite
/// kind and the particle systems left out of both sides. Controls: the
/// camera turned 0.3 rad must fail, and the object without the kind must
/// match the GL picture with it on under half the pixels the kind changes.
#[cfg(all(test, target_os = "macos"))]
pub(in crate::app::model_preview) mod reach_sprite_gate {
    use blam_render::gpu_particle::light_volume_gpu_reach::*;
    use blam_render::gpu_particle::light_volume_gpu_halo4::H4LightVolume as _;
    use blam_render::rasterizer::rasterizer_textures::StoredBlocksTexture as _;
    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::render::render_view::View;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render_stages::TargetRef;
    use blam_sim::models::model_features::paths::{ANTENNAS as ANTENNA_PATH, GEN3_CHEAP_EMITTERS, GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_SCREEN_EFFECTS, GEN3_STRIPS, PARTICLES};
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::DepthConvention;
    use blam_render::rasterizer::rasterizer_occlusion_queries::FlareResolver;
    use blam_render::render::views::object_view_reach::features::ObjectFeatureSwitches;
    use blam_render::render::views::object_view_reach::features::ReachObjectFeatures;
    use blam_render::render::render_lens_flares_reach::ReachObjectFlares;
    use blam_render::render::views::object_view_reach::ReachCompositeSettings;
    use blam_render::render::views::object_view_reach::reach_object_scene;
    use blam_render::rasterizer::rasterizer_shader_definitions_reach::ReachShaders;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::device;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::harness::shot::Shot as Picture;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_tags::game::GameId;

    pub const DRAWN_MATCH: f64 = 0.98;
    pub const TOLERANCE: f32 = 1.5 / 255.0;
    pub const FEATURE_PIXELS: usize = 200;

    /// Every feature a sprite gate leaves out of both sides but its own.
    pub const LEFT_OUT: [&str; 9] = ["reach.lights", "reach.cheap_lights", PARTICLES, GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_CHEAP_EMITTERS, GEN3_STRIPS, ANTENNA_PATH, GEN3_SCREEN_EFFECTS];

    pub fn matches(a: &[u8], b: &[u8]) -> bool {
        a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE)
    }

    /// The share of the pixels either picture draws (off the background)
    /// that match.
    pub fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> f64 {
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

    /// The pixels where `on` and `off` differ, and of them how many `ours`
    /// matches `on` at.
    pub fn feature_match(on: &[u8], off: &[u8], ours: &[u8]) -> (usize, usize) {
        let (mut changed, mut matched) = (0usize, 0usize);
        for ((a, b), c) in on.as_chunks::<4>().0.iter().zip(off.as_chunks::<4>().0.iter()).zip(ours.as_chunks::<4>().0.iter()) {
            if !matches(a, b) {
                changed += 1;
                matched += usize::from(matches(a, c));
            }
        }
        (changed, matched)
    }

    /// One side of a miss split: the pixels missed on colour, those missed
    /// on alpha alone, and the colour misses' mean step (ours − GL) per
    /// channel, in 8-bit steps.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Misses {
        pub colour: usize,
        pub alpha_only: usize,
        pub step: [f64; 3],
    }

    /// Where ours with the feature misses the GL picture with it [F6-RELV]:
    /// on the pixels the GL feature changes (`gl_on` against `gl_off`) and
    /// off them, and how many of the feature's misses the base already
    /// misses there (`gl_off` against ours `without`), so a miss the object
    /// under the feature carries is told from the feature's own.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct MissSplit {
        pub feature: Misses,
        pub rest: Misses,
        /// Feature pixels missed where the base misses too.
        pub inherited: usize,
    }

    pub fn miss_split(gl_on: &[u8], gl_off: &[u8], with: &[u8], without: &[u8]) -> MissSplit {
        let mut split = MissSplit::default();
        let (mut feature_sum, mut rest_sum) = ([0f64; 3], [0f64; 3]);
        let pixels = gl_on.as_chunks::<4>().0.iter().zip(gl_off.as_chunks::<4>().0).zip(with.as_chunks::<4>().0).zip(without.as_chunks::<4>().0);
        for (((on, off), ours), base) in pixels {
            if matches(on, ours) {
                continue;
            }
            let in_feature = !matches(on, off);
            if in_feature && !matches(off, base) {
                split.inherited += 1;
            }
            let (side, sum) = if in_feature { (&mut split.feature, &mut feature_sum) } else { (&mut split.rest, &mut rest_sum) };
            if matches(&on[..3], &ours[..3]) {
                side.alpha_only += 1;
                continue;
            }
            side.colour += 1;
            for ((total, mine), theirs) in sum.iter_mut().zip(&ours[..3]).zip(&on[..3]) {
                *total += f64::from(*mine) - f64::from(*theirs);
            }
        }
        split.feature.step = feature_sum.map(|total| total / split.feature.colour.max(1) as f64);
        split.rest.step = rest_sum.map(|total| total / split.rest.colour.max(1) as f64);
        split
    }

    /// The materials of `frame` whose render method does not load: Ares
    /// `part_is_renderable` (H3 MCC 0x18069EB90) draws no part whose
    /// material's render method is NONE, which a missing tag leaves it.
    /// The Forge grav lift and teleporter name the kit's missing
    /// `mp_stunt_ramp\shaders\stunt_ramp_illum_light`; our scene leaves
    /// its batches out, while the GL preview draws them plain, so both sides
    /// leave them out here ([`ShotOptions::hidden`]) [F6-RELV]. A material
    /// with no shader named is not listed (`hidden` matches by suffix).
    pub fn unrenderable_materials(source: &blam_tags::tag_file_backends::TagSource, frame: &ModelGpuFrame) -> Vec<String> {
        let reader = blam_render::host::loader(source);
        frame
            .preview
            .materials
            .iter()
            .filter(|material| !material.shader_path.is_empty())
            .filter(|material| {
                let Some(extension) = blam_tags::paths::group_tag_to_extension(material.shader_group) else { return false };
                reader.load(&material.shader_path, extension, material.shader_group.to_be_bytes()).is_err()
            })
            .map(|material| material.shader_path.clone())
            .collect()
    }

    /// What one of our pictures is built with.
    #[derive(Debug, Clone, Copy)]
    pub struct Ours {
        pub switches: ObjectFeatureSwitches,
        pub sprites: SpriteKinds,
        pub flares: bool,
        pub post: bool,
        pub turned: bool,
    }

    /// The object drawn by the wgpu Reach frame with `ours`' parts, from
    /// `frame` (turned 0.3 rad when asked): the picture, the stats, the
    /// feature instances drawn, and notes. A frame with flares runs in two
    /// segments with the flare resolve between (as the host's
    /// `run_draw_frame`), each submitted on its own.
    pub fn ours(source: &blam_tags::tag_file_backends::TagSource, gpu: &Gpu, frame: &ModelGpuFrame, ours: Ours) -> Result<(Vec<u8>, FrameStats, usize, Vec<String>), String> {
        let mut shaders = ReachShaders::new(source);
        let mut built = reach_object_scene(source, frame, &mut shaders, DepthConvention::GlFixup)?;
        let mut features = ReachObjectFeatures::build(&mut built, frame, ours.switches);
        // The features build, insert and bake their own post; without it
        // the frame draws none (a second post here would draw on both sides).
        if !ours.post {
            features.post = None;
        }
        // What the scene left out (a batch with no Reach material, say).
        let mut notes = built.notes.clone();
        let sprites = ReachObjectSprites::build(&mut built.scene, frame, ours.sprites, &mut notes);
        let flares = if ours.flares { ReachObjectFlares::build(&mut built.scene, frame, &mut notes) } else { None };
        let screen = Gen3ScreenSettings::default();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let composite = caches.shaders.register(features.composite_stage(&ReachCompositeSettings::from_screen(&screen)));
        let mut desc = features.frame(composite, frame.background);
        if let Some(sprites) = &sprites {
            sprites.insert_stages(&mut desc);
        }
        let flare_cut = flares.as_ref().map(|flares| flares.insert_stages(&mut desc));
        let mut shown = frame.clone();
        if ours.turned {
            shown.camera.yaw += 0.3;
        }
        features.bake(&built, &shown, SHOT_SIZE, &screen);
        let mut visible = features.visible();
        let before = visible.instances.len();
        if let Some(sprites) = &sprites {
            sprites.bake(&shown, 0.0);
            visible.instances.extend(sprites.instances());
            notes.push(format!("strip corners {}", sprites.strip_corners()));
        }
        if let Some(flares) = &flares {
            flares.bake(&shown, SHOT_SIZE);
            visible.instances.extend(flares.instances());
        }
        if let Some(post) = &features.post {
            notes.push(format!("frame-end screen shaders not drawn: {}", post.frame_end_shaders()));
        }
        let extra = visible.instances.len() - before;
        let view = View::of_orbit(&shown.camera, SHOT_SIZE);
        let resolve = flares.as_ref().zip(flare_cut).map(|(flares, cut)| (flares.patches(), flares.result_target(), cut));
        let (pixels, stats) = draw(gpu, &mut caches, &desc, &built.scene, &visible, &view, resolve.as_ref());
        Ok((pixels, stats, extra, notes))
    }

    /// The flare resolve a gate draw runs between segments: the patches,
    /// the result target and the stage it goes before.
    type GateResolve = (Vec<blam_render::rasterizer::rasterizer_occlusion_queries::FlarePatch>, TargetRef, usize);

    /// `desc` drawn until its pipelines settle; with `resolve` (the patches,
    /// the result target, the stage it goes before) in two segments.
    pub fn draw(
        gpu: &Gpu,
        caches: &mut ResourceCaches,
        desc: &FrameDesc,
        scene: &Scene,
        visible: &VisibleSet,
        view: &View,
        resolve: Option<&GateResolve>,
    ) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let resolver = resolve.map(|_| FlareResolver::new(gpu).expect("the flare resolve builds"));
        let mut last = None;
        for _ in 0..8 {
            let shot = match (resolve, &resolver) {
                (Some((patches, target, cut)), Some(resolver)) => {
                    let cut = (*cut).min(desc.stages.len());
                    let first = FrameDesc { targets: desc.targets.clone(), stages: desc.stages[..cut].to_vec(), shaders: desc.shaders.clone() };
                    let rest = FrameDesc { targets: desc.targets.clone(), stages: desc.stages[cut..].to_vec(), shaders: desc.shaders.clone() };
                    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("reach sprites gate") });
                    let mut stats = run_frame(gpu, &first, scene, visible, caches, view, &mut encoder, &targets);
                    gpu.queue.submit([encoder.finish()]);
                    let TargetRef::Frame(index) = *target else { panic!("the result target is a frame target") };
                    let target_desc = &desc.targets[index as usize];
                    let nth = desc.target_ordinals(SHOT_SIZE)[index as usize];
                    let out = caches.meshes.frame.target_nth(gpu, target_desc.format, target_desc.size_at(SHOT_SIZE), nth);
                    let shot = shoot_into(gpu, &targets, |encoder| {
                        let out_view = out.texture.create_view(&wgpu::TextureViewDescriptor::default());
                        resolver.encode(gpu, encoder, &targets.depth.texture, view.depth, patches, &out_view);
                        run_frame(gpu, &rest, scene, visible, caches, view, encoder, &targets)
                    });
                    let Picture { ldr, stats: rest_stats, .. } = shot;
                    stats.draws += rest_stats.draws;
                    stats.draws_waiting += rest_stats.draws_waiting;
                    stats.pipelines_failed += rest_stats.pipelines_failed;
                    stats.layout_mismatches += rest_stats.layout_mismatches;
                    stats.errors.extend(rest_stats.errors);
                    (ldr, stats)
                }
                _ => {
                    let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
                    (shot.ldr, shot.stats)
                }
            };
            let settled = shot.1.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some(shot);
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    /// One gated case: a kit object, its kind, the GL path the feature is,
    /// and the scales forced on.
    pub struct Case {
        pub model: &'static str,
        pub kind: &'static str,
        pub forced: &'static [(&'static str, f32)],
        /// The shot's time; none keeps the harness's.
        pub time: Option<f32>,
        /// The point the camera orbits and the eye's distance from it in
        /// world units; none keeps the preview's fit. An effect scenery's
        /// model is the 1 cm `fx_anchor`, whose fit puts the eye inside the
        /// effect and its depth window (scaled by the fit) clips what lies
        /// a few units out: the switch round's beams filled the screen (the
        /// turned control matched) or showed nothing, its sparks nothing.
        /// Off the vertical axis, so the turned control's yaw moves what
        /// lies along it (a skyward beam would stay put).
        pub framed: Option<([f32; 3], f32)>,
    }

    /// The effect sceneries' framing ([`Case::framed`]): the eye eight units
    /// from a point a unit up and off the vertical axis through the object
    /// (`next::effects::gate`'s distance, as
    /// `reach_object_particles_match_the_gl_preview` frames).
    pub const EFFECT_FRAMING: Option<([f32; 3], f32)> = Some(([1.0, 1.0, 1.0], 8.0));

    /// `feature` (a `LEFT_OUT` path) gated on `cases`: the GL preview with it
    /// against without, ours built by `parts` from the frame with it, and
    /// from the frame without it (the control). Panics with the failures.
    pub fn gate(name: &str, feature: &str, cases: &[Case], parts: impl Fn(bool) -> Ours) {
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for case in cases {
            let shot = Shot { model: case.model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(case.kind.to_owned()) };
            let mut off = ShotOptions::new(GameId::HaloReach);
            off.no_prt = true;
            if let Some(time) = case.time {
                off.time = time;
            }
            off.dropped = LEFT_OUT.iter().map(|path| (*path).to_owned()).collect();
            off.forced = case.forced.iter().map(|(name, value)| ((*name).to_owned(), *value)).collect();
            let probe = shot_frame(&source, &shot, &off);
            off.hidden = unrenderable_materials(&source, &probe.frame);
            if !off.hidden.is_empty() {
                eprintln!("NOTE {name} {}: left out of both sides, their render method missing: {:?}", case.model, off.hidden);
            }
            if let Some((focus, eye)) = case.framed {
                use blam_sim::camera::orbiting_camera::PERSPECTIVE_FOV_Y;
                use blam_sim::camera::orbiting_camera::model_center_radius;
                let (_, radius) = model_center_radius(&probe.frame.preview);
                let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
                off.scale = Some(fit / eye);
                off.focus = Some(focus);
                eprintln!("NOTE {name} {}: the eye {eye} units from {focus:?} (scale {:.3})", case.model, fit / eye);
            }
            let mut on = off.clone();
            on.dropped.retain(|path| path != feature);
            let with_frame = shot_frame(&source, &shot, &on).frame;
            let without_frame = shot_frame(&source, &shot, &off).frame;
            let (with, stats, extra, notes) = match ours(&source, gpu, &with_frame, parts(false)) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{}: the scene did not build: {why}", case.model));
                    continue;
                }
            };
            let Ok((without, _, _, _)) = ours(&source, gpu, &without_frame, parts(false)) else { continue };
            let (golden_on, golden_off) = (golden_pixels(name, &shot, &on, &with), golden_pixels(name, &shot, &off, &without));
            let (gl_on, gl_off) = (&golden_on, &golden_off);
            let Ok((turned, _, _, _)) = ours(&source, gpu, &with_frame, parts(true)) else { continue };
            let background = with_frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(gl_on, &with, background);
            let turned_drawn = drawn_match(gl_on, &turned, background);
            let (changed, off_matched) = feature_match(gl_on, gl_off, &without);
            let (_, on_matched) = feature_match(gl_on, gl_off, &with);
            let base = drawn_match(gl_off, &without, background);
            let split = miss_split(gl_on, gl_off, &with, &without);
            eprintln!(
                "NOTE {name} {}: {extra} feature instances; {} draws, {} failed, {} parts without pass, errors {:?}; drawn match {:.2}% (base without the feature {:.2}%); feature pixels {changed}: on matches {on_matched}, off matches {off_matched}; turned {:.2}%; {}",
                case.model,
                stats.draws,
                stats.pipelines_failed,
                stats.parts_without_pass,
                stats.errors,
                100.0 * drawn,
                100.0 * base,
                100.0 * turned_drawn,
                notes.join("; ")
            );
            let step = |misses: &Misses| format!("{} on colour (mean ours−GL [{:.2}, {:.2}, {:.2}] steps), {} on alpha alone", misses.colour, misses.step[0], misses.step[1], misses.step[2], misses.alpha_only);
            eprintln!(
                "NOTE {name} {}: misses on the feature's pixels: {}, {} of them where the base misses too; elsewhere: {}",
                case.model,
                step(&split.feature),
                split.inherited,
                step(&split.rest)
            );
            if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{}: {} draws, {} pipelines failed: {:?}", case.model, stats.draws, stats.pipelines_failed, stats.errors));
            }
            if changed < FEATURE_PIXELS {
                eprintln!("NOTE {name} {}: the GL preview's {feature} changes only {changed} pixels: not shown by this object", case.model);
                continue;
            }
            gated += 1;
            if drawn < DRAWN_MATCH {
                failures.push(format!("{}: {:.2}% of drawn pixels match, under {:.0}%", case.model, 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{}: the turned control matched {:.2}%", case.model, 100.0 * turned_drawn));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{}: without {feature} {off_matched} of the {changed} pixels it changes still match: the gate cannot see it", case.model));
            }
        }
        if gated == 0 {
            failures.push(format!("no kit object shows {feature} in the GL preview: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The split counts each miss once, on its side: a feature pixel missed
    /// on colour (its mean step signed ours − GL), one where the base misses
    /// too (inherited), one missed on alpha alone, and a miss off the
    /// feature. The controls: a pixel ours matches counts nowhere, and a
    /// feature miss over a matching base is not inherited.
    #[test]
    fn the_miss_split_tells_the_features_misses_from_the_bases() {
        let pixels = |list: &[[u8; 4]]| list.concat();
        // Pixel 0: matched. 1: feature, colour miss over a good base.
        // 2: feature, colour miss over a missed base. 3: feature, alpha
        // alone. 4: off the feature, colour miss.
        let gl_on = pixels(&[[10, 10, 10, 255], [100, 100, 100, 255], [100, 100, 100, 255], [100, 100, 100, 255], [50, 50, 50, 255]]);
        let gl_off = pixels(&[[10, 10, 10, 255], [20, 20, 20, 255], [20, 20, 20, 255], [20, 20, 20, 255], [50, 50, 50, 255]]);
        let with = pixels(&[[10, 10, 10, 255], [104, 100, 98, 255], [96, 100, 100, 255], [100, 100, 100, 200], [60, 50, 50, 255]]);
        let without = pixels(&[[10, 10, 10, 255], [20, 20, 20, 255], [30, 20, 20, 255], [20, 20, 20, 255], [60, 50, 50, 255]]);
        let split = miss_split(&gl_on, &gl_off, &with, &without);
        assert_eq!(split.feature, Misses { colour: 2, alpha_only: 1, step: [0.0, 0.0, -1.0] });
        assert_eq!(split.inherited, 1, "only pixel 2's base misses");
        assert_eq!(split.rest, Misses { colour: 1, alpha_only: 0, step: [10.0, 0.0, 0.0] });
        // The control: ours matching everywhere counts nothing.
        assert_eq!(miss_split(&gl_on, &gl_off, &gl_on, &gl_off), MissSplit::default());
    }

    fn sprites_of(kinds: SpriteKinds) -> impl Fn(bool) -> Ours {
        move |turned| Ours { switches: ObjectFeatureSwitches::default(), sprites: kinds, flares: false, post: false, turned }
    }

    /// The warthog's and the scorpion's antennas (`warthog_antenna`,
    /// `scorpion_antenna_*`), on their springs at the shot's time.
    #[test]
    fn reach_object_antennas_match_the_gl_preview() {
        let cases = [
            Case { model: "objects\\vehicles\\human\\warthog\\warthog", kind: "vehicle", forced: &[], time: None, framed: None },
            Case { model: "objects\\vehicles\\human\\scorpion\\scorpion", kind: "vehicle", forced: &[], time: None, framed: None },
        ];
        gate("reach_object_antennas_match_the_gl_preview", ANTENNA_PATH, &cases, sprites_of(SpriteKinds { antennas: true, ..SpriteKinds::NONE }));
    }

    /// Light volumes: the warthog's headlight beams with `driver_seat_power`
    /// on, the Forge grav lift's, and the teleporter's with
    /// `teleporter_active` (a Forge import the preview never sets) on. The
    /// teleporter's effect attachment is `force always on`, but that only
    /// keeps the effect from being deleted: `effect_update_object` (360
    /// tag_debug 0x82EB3128) stops it while its primary scale is off, and a
    /// stopped effect's volumes do not render, so at 0 neither side draws
    /// them (F7-FORCE; F6-RELV had drawn them).
    #[test]
    fn reach_object_light_volumes_match_the_gl_preview() {
        let cases = [
            Case { model: "objects\\vehicles\\human\\warthog\\warthog", kind: "vehicle", forced: &[("driver_seat_power", 1.0)], time: None, framed: None },
            Case { model: "objects\\levels\\forge\\ff_grav_lift\\ff_grav_lift", kind: "crate", forced: &[], time: Some(2.0), framed: None },
            Case { model: "objects\\levels\\forge\\ff_teleporter_sender\\ff_teleporter_sender", kind: "crate", forced: &[("teleporter_active", 1.0)], time: Some(2.0), framed: None },
        ];
        gate("reach_object_light_volumes_match_the_gl_preview", GEN3_LIGHT_VOLUMES, &cases, sprites_of(SpriteKinds { volumes: true, ..SpriteKinds::NONE }));
    }

    /// Beams on effect scenery (a still's contrails draw nothing on either
    /// side; the beams draw whole), framed from outside ([`EFFECT_FRAMING`]).
    #[test]
    fn reach_object_strips_match_the_gl_preview() {
        let cases = [
            Case { model: "levels\\dlc\\cex_hangemhigh\\fx\\ca_heh_beam", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: EFFECT_FRAMING },
            Case { model: "levels\\dlc\\cex_beaver_creek\\fx\\laser_emitter_skyward", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: EFFECT_FRAMING },
            Case { model: "levels\\dlc\\cex_beaver_creek\\fx\\laser_emitter", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: EFFECT_FRAMING },
        ];
        gate("reach_object_strips_match_the_gl_preview", GEN3_STRIPS, &cases, sprites_of(SpriteKinds { strips: true, ..SpriteKinds::NONE }));
    }

    /// Cheap particles on effect scenery whose effects emit them, framed
    /// from outside ([`EFFECT_FRAMING`]): m52's electrical fire (its
    /// `electrical_sparks` emitter runs 0.1 s from the start, in parallel,
    /// its sparks live 1.5 to 4 s at 20 units a second), m45's huge space
    /// junk (`space_debris_huge`, 100 s, chips living 8 to 10 s). Every kit
    /// effect scenery with a model whose own effect carries a
    /// `cheap_particle_emitter` (found by `blam-tag-shell deps` over the
    /// 492 of them) is one of these, `invasion_bomb_exp` or
    /// `sparks_electrical_medium` (random delay of 1 to 5 s). The switch
    /// round's `small_fire_drips` has no model (`object/model` none): the
    /// shot cannot load it.
    #[test]
    fn reach_object_cheap_particles_match_the_gl_preview() {
        let cases = [
            // 7 s: the effect's event times are rolled as the game rolls
            // them (MCC haloreach.dll 0x18011ED10), so its sparks burst at
            // about 6.6 s and are all dead by 2 s (REACH-SPARKS; pinned by
            // `particles::cheap::tests::kit_the_cheap_particle_gate_time_has_electrical_sparks_in_flight`).
            Case { model: "levels\\solo\\m52\\fx\\city_damage_fx\\building_electrical_fire", kind: "effect_scenery", forced: &[], time: Some(7.0), framed: EFFECT_FRAMING },
            Case { model: "levels\\solo\\m45\\fx\\space_junk_huge", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: EFFECT_FRAMING },
        ];
        gate("reach_object_cheap_particles_match_the_gl_preview", GEN3_CHEAP_EMITTERS, &cases, sprites_of(SpriteKinds { cheap: true, ..SpriteKinds::NONE }));
    }
}

// moved from blam-render gpu_particle/particle_emitter_gpu_halo4.rs
/// The gate: a Halo 4 effect scenery object's particles, which draw through
/// materials of their own, drawn by the wgpu renderer match the GL preview's
/// shot of the same object (as `effects::gate` gates Halo 3's).
///
/// Both sides run the same systems (the object preview's load), the same
/// `ParticleField` to the same time from the same eye, and pack the same
/// states (`H4EmitterDraw::packed`); the GL preview draws them through the
/// material's GLSL translation into its Halo 4 accumulation, the wgpu side
/// through the wgpu translation into H4-B's object frame, the particle stage
/// before the composite. Pixels either picture draws are compared; at least
/// [`DRAWN_MATCH`] must agree within [`TOLERANCE`]. The control, which must
/// fail the same threshold, is the wgpu frame from a camera turned 0.3
/// radians.
#[cfg(all(test, target_os = "macos"))]
pub(in crate::app::model_preview) mod h4_particle_gate {
    use blam_render::gpu_particle::particle_emitter_gpu_halo4::*;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::PoisonError;
    use blam_render::effects::effects::EffectsLayer;
    use blam_render::effects::particle_system::ParticleSet;
    use blam_sim::bitmaps::bitmap_images::Image;
    use blam_render::gpu_particle::particle_block_halo4::H4EmitterDraw;
    use blam_sim::render::render_view::View;
    use blam_sim::render::render_view::DepthConvention;
    use blam_render::render_methods::render_method_submit_halo4::H4ObjectValues;
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    use blam_sim::math::bounds::IDENTITY_TRANSFORM;
    use blam_sim::math::bounds::translation;
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    use blam_render::render_methods::render_method_submit::MaterialId;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_stages::TargetRef;
    use blam_sim::camera::orbiting_camera::PERSPECTIVE_FOV_Y;
    use blam_sim::camera::orbiting_camera::model_center_radius as preview_center_radius;
    use blam_sim::render::render_view::camera_view_frame;
    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::objects::object_functions::FunctionValues;
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    use blam_render::rasterizer::hlsl_constant_mapping_gen3::camera_to_world;
    use blam_render::rasterizer::hlsl_constant_mapping_gen3::view_projection;
    use blam_render::render::lighting_interface_halo4::h4_frame_values;
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::effects::effects::particle_stage;
    use blam_render::render::screen_postprocess_halo2::screen_instance;
    use blam_render::render::screen_postprocess_halo2::screen_quad;
    use blam_render::render::views::object_view_halo4::H4Composite;
    use blam_render::render::views::object_view_halo4::H4CompositeSettings;
    use blam_render::render::views::object_view_halo4::H4ObjectFeatures;
    use blam_render::render::views::object_view_halo4::h4_object_frame;
    use blam_render::render::views::object_view_halo4::h4_object_scene_with;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render_mesh::MeshEntry;
    use blam_render::render::render_mesh::MeshId;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_sim::effects::particles::particle_ground;
    use blam_tags::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;
    const TIME: f32 = 2.0;
    /// Inside the systems' LOD band (smoke: out at 75 wu).
    const EYE_DISTANCE: f32 = 8.0;

    /// Gated: soft smoke on an anchor whose effect locates at `marker`, the
    /// anchor's one marker (`smoke_thick_large`'s locates at `up`, which
    /// fx_anchor lacks: the GL preview places no system there). Reported
    /// beside it: small sparks (three systems, also at `marker`).
    const GATED: &str = "fx\\reach\\fx_library\\ambient\\smoke\\smoke_light_large\\smoke_light_large";
    const REPORTED: &str = "fx\\reach\\fx_library\\ambient\\sparks\\sparks_small_frequent\\sparks_small_frequent";

    /// What both sides leave out: every effect but the particles, and the
    /// object's lights (the H4-B object gate's list without `particles`).
    const DROPPED: [&str; 9] =
        ["h4.lights", "h4.cheap_lights", "h4.flares", "h4.tracers", "gen3.cheap_emitters", "gen3.flares", "gen3.light_volumes", "gen3.strips", "gen3.screen_effects"];

    /// The frame's systems as one set at the identity, run as the GL preview
    /// runs them (`effects::gate::frame_set`).
    fn frame_set(frame: &ModelGpuFrame) -> ParticleSet {
        let values: HashMap<u8, FunctionValues> = frame
            .preview
            .particles
            .iter()
            .filter_map(|system| frame.function_values_of_object(system.object).map(|values| (system.object, values.clone())))
            .collect();
        let mut set = ParticleSet::new("halo4 gate".to_owned(), frame.preview.particles.clone(), IDENTITY_TRANSFORM);
        set.values = values;
        set.ground = particle_ground(&frame.preview);
        set.bones.clone_from(&frame.bones);
        set.load = frame.geometry_id;
        set.advance_to(frame.time, camera_view_frame(&frame.camera).eye);
        set
    }

    /// Each particle material's values for `frame` (`material_functions` and
    /// `set_h4_matrix`'s, `h4_frame_values` for the pass's uniforms).
    fn bake(parts: &H4ParticleParts, frame: &ModelGpuFrame) {
        let size = SHOT_SIZE.map(|side| side as i32);
        for material in parts.materials() {
            let globals = material.uniform_names().into_iter().filter_map(|name| h4_frame_values(frame, name, size, 0.0).map(|value| (name.to_owned(), value))).collect();
            material.set_object(H4ObjectValues {
                view_projection: view_projection(&frame.camera),
                camera_to_world: camera_to_world(frame),
                globals,
                time: frame.time,
                owner: material.object(),
                functions: frame.function_values_of_object(material.object()).cloned(),
                ..H4ObjectValues::default()
            });
        }
    }

    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
        let (ldr, _, stats) = draw_scene_hdr(gpu, caches, desc, scene, visible, view);
        (ldr, stats)
    }

    /// [`draw_scene`], with the HDR accumulation read back (half bits).
    fn draw_scene_hdr(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, Vec<u16>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.hdr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    /// Where the misses sit by how many systems cover a pixel (from each
    /// slot drawn alone) and by how bright ours is there (more layers are
    /// brighter): one layer right and N layers off by N·δ is a per-layer
    /// blend difference. The worst pixels print with our HDR accumulation.
    fn layer_report(model: &str, gl: &[u8], ours: &[u8], hdr: &[u16], alones: &[Vec<u8>], background: [u8; 3]) {
        use blam_tags::math::half_to_f32;
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let tolerance = (TOLERANCE * 255.0).floor() as u8;
        let pixels = gl.len() / 4;
        // [systems] -> (pixels, misses, sum of ours − GL per channel).
        let mut by_systems = vec![(0usize, 0usize, [0i64; 3]); alones.len() + 1];
        // Ours' red, in 16 bins of 16 steps -> (pixels, misses, sum of ours − GL red).
        let mut by_brightness = vec![(0usize, 0usize, 0i64); 16];
        let mut worst: Vec<(u8, usize)> = Vec::new();
        for at in 0..pixels {
            let (a, b) = (&gl[at * 4..at * 4 + 4], &ours[at * 4..at * 4 + 4]);
            if !drawn(a) && !drawn(b) {
                continue;
            }
            let systems = alones.iter().filter(|alone| drawn(&alone[at * 4..at * 4 + 4])).count();
            let miss = a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) > tolerance);
            let entry = &mut by_systems[systems];
            entry.0 += 1;
            entry.1 += usize::from(miss);
            for (k, total) in entry.2.iter_mut().enumerate() {
                *total += i64::from(b[k]) - i64::from(a[k]);
            }
            let bin = &mut by_brightness[usize::from(b[0] / 16)];
            bin.0 += 1;
            bin.1 += usize::from(miss);
            bin.2 += i64::from(b[0]) - i64::from(a[0]);
            worst.push((a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0), at));
        }
        for (systems, (count, misses, sum)) in by_systems.iter().enumerate() {
            if *count > 0 {
                let mean = sum.map(|total| total as f64 / *count as f64);
                eprintln!("NOTE {model}: {systems} systems: {count} px, {misses} misses, mean ours-GL {mean:.2?}");
            }
        }
        for (bin, (count, misses, sum)) in by_brightness.iter().enumerate() {
            if *count > 0 {
                eprintln!("NOTE {model}: ours red {}..{}: {count} px, {misses} misses, mean ours-GL red {:.2}", bin * 16, bin * 16 + 15, *sum as f64 / *count as f64);
            }
        }
        worst.sort_by_key(|x| std::cmp::Reverse(x.0));
        let width = SHOT_SIZE[0] as usize;
        for &(by, at) in worst.iter().take(6) {
            let acc: Vec<f32> = hdr[at * 4..at * 4 + 4].iter().map(|bits| half_to_f32(*bits)).collect();
            eprintln!(
                "NOTE {model}: worst ({}, {}) by {by}: GL {:?} ours {:?} our accumulation {acc:.5?}",
                at % width,
                at / width,
                &gl[at * 4..at * 4 + 4],
                &ours[at * 4..at * 4 + 4]
            );
        }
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

    /// Where the pictures disagree: pixels only GL draws, only ours draws,
    /// both draw but differ; over the last, the mean of ours − GL per channel
    /// (bytes) and how many differ by more than 8 steps (coverage-sized, not
    /// rounding). Both pictures and the difference are written as PNGs.
    fn breakdown(model: &str, label: &str, gl: &[u8], ours: &[u8], background: [u8; 3]) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let tolerance = (TOLERANCE * 255.0).floor() as u8;
        let (mut gl_only, mut ours_only, mut both, mut large) = (0usize, 0usize, 0usize, 0usize);
        let mut sum = [0i64; 4];
        let mut diff = vec![0u8; gl.len()];
        for ((a, b), out) in gl.as_chunks::<4>().0.iter().zip(ours.as_chunks::<4>().0.iter()).zip(diff.as_chunks_mut::<4>().0.iter_mut()) {
            let differs = a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) > tolerance);
            if !differs {
                out[3] = 255;
                continue;
            }
            let worst = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
            out.copy_from_slice(&[worst.saturating_mul(8), if drawn(a) { 255 } else { 0 }, if drawn(b) { 255 } else { 0 }, 255]);
            match (drawn(a), drawn(b)) {
                (true, false) => gl_only += 1,
                (false, true) => ours_only += 1,
                _ => {
                    both += 1;
                    for (k, total) in sum.iter_mut().enumerate() {
                        *total += i64::from(b[k]) - i64::from(a[k]);
                    }
                    if worst > 8 {
                        large += 1;
                    }
                }
            }
        }
        let mean = sum.map(|total| total as f64 / both.max(1) as f64);
        eprintln!(
            "NOTE {model} [{label}]: differing: {gl_only} GL only, {ours_only} ours only, {both} both drawn ({large} by more than 8 steps); mean ours-GL over both {mean:.2?}"
        );
        let [width, height] = SHOT_SIZE;
        let dir = std::env::temp_dir();
        let stem = format!("halo4_particles_{}_{label}", model.rsplit('\\').next().unwrap_or("model"));
        for (name, bytes) in [("gl", gl), ("ours", ours), ("diff", &diff[..])] {
            let path = dir.join(format!("{stem}_{name}.png"));
            match image::save_buffer(&path, bytes, width, height, image::ExtendedColorType::Rgba8) {
                Ok(()) => eprintln!("NOTE {model} [{label}]: wrote {}", path.display()),
                Err(why) => eprintln!("NOTE {model} [{label}]: {} not written: {why}", path.display()),
            }
        }
    }

    /// A copy of `scene` (meshes, instances, materials) to attach to again.
    fn copy_scene(scene: &Scene) -> Scene {
        Scene {
            meshes: scene.meshes.clone(),
            instances: scene.instances.clone(),
            objects: Vec::new(),
            materials: scene.materials.iter().map(|entry| MaterialEntry { passes: entry.passes.clone() }).collect(),
            constants: Default::default(),
            bounds: scene.bounds,
            moving: Default::default(),
        }
    }

    struct Outcome {
        union: usize,
        drawn: f64,
        control: f64,
        stats: FrameStats,
        notes: Vec<String>,
        counts: H4Counts,
    }

    fn compare_object(gpu: &Gpu, source: &blam_tags::tag_file_backends::TagSource, model: &str) -> Result<Outcome, String> {
        let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("effect_scenery".to_owned()) };
        let mut options = ShotOptions::new(GameId::Halo4);
        options.time = TIME;
        options.dropped = DROPPED.map(str::to_owned).to_vec();
        // The anchor's radius puts the fitted eye inside the emitter: zoomed
        // out to EYE_DISTANCE from a focus two units up (as Halo 3's gate).
        let probe = shot_frame(source, &shot, &options);
        let (_, radius) = preview_center_radius(&probe.frame.preview);
        let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
        options.scale = Some(fit / EYE_DISTANCE);
        options.focus = Some([0.0, 0.0, 2.0]);
        let loaded = shot_frame(source, &shot, &options);
        let frame = &loaded.frame;
        if frame.preview.particles.is_empty() {
            return Err(format!("{model}: the object preview read no particle systems"));
        }
        let mut shaders = H4Shaders::new(source);
        let grading = frame.preview.h4.color_grading.as_ref().and_then(|(image, ..)| match &**image {
            Image::Volume { width, height, depth, .. } => Some([*width, *height, *depth]),
            _ => None,
        });
        let settings = H4CompositeSettings::new(&Gen3ScreenSettings::default(), grading);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let mut notes = Vec::new();
        // The plain look: this gate draws the particles itself, into the
        // plain frame's one particle stage. `h4_object_scene` now attaches
        // the object's own particles (SW-H4b) as the GL preview's features
        // decide them; with this gate's layer beside them every particle drew
        // twice (8.55% at the switch round).
        let built = h4_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, &settings, H4ObjectFeatures::PLAIN);
        let (mut scene, mut visible) = match &built {
            Ok(built) => {
                built.register(&mut caches.shaders);
                built.bake(frame, SHOT_SIZE);
                notes.extend(built.notes.iter().cloned());
                let scene = Scene {
                    meshes: built.scene.meshes.clone(),
                    instances: built.scene.instances.clone(),
                    objects: Vec::new(),
                    materials: built.scene.materials.iter().map(|entry| MaterialEntry { passes: entry.passes.clone() }).collect(),
                    constants: Default::default(),
                    bounds: built.scene.bounds,
                    moving: Default::default(),
                };
                (scene, built.visible())
            }
            Err(why) => {
                // The anchor alone: the composite on the screen quad.
                notes.push(format!("the model's scene did not build ({why}); particles alone"));
                let grading_image = frame.preview.h4.color_grading.as_ref().map(|(image, ..)| Arc::clone(image));
                let composite = Arc::new(H4Composite::new(&settings, grading_image));
                composite.register(&mut caches.shaders);
                let mut scene = Scene { materials: vec![MaterialEntry { passes: composite }], ..Scene::default() };
                scene.meshes.push(MeshEntry { desc: screen_quad(&[MaterialId(0)]) });
                scene.instances.push(screen_instance(MeshId(0)));
                (scene, VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() })
            }
        };
        let mut desc = h4_object_frame(frame.background);
        let at = desc.stages.iter().position(|stage| stage.name == "composite").unwrap_or(desc.stages.len());
        desc.stages.insert(at, particle_stage(TargetRef::Hdr, TargetRef::Depth));
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let (base, base_visible) = (copy_scene(&scene), visible.clone());
        let layer = EffectsLayer::attach(vec![frame_set(frame)], &mut scene, &view, Some(TargetRef::Depth));
        let parts = H4ParticleParts::attach(&layer, &mut scene, &mut shaders, &view, Some(TargetRef::Depth), DepthConvention::GlFixup);
        notes.extend(parts.notes.iter().cloned());
        parts.register(&mut caches.shaders);
        bake(&parts, frame);
        visible.instances.extend(layer.instances());
        visible.instances.extend(parts.instances());
        let (ours, hdr, stats) = draw_scene_hdr(gpu, &mut caches, &desc, &scene, &visible, &view);
        let gl = golden_pixels("halo4_effect_particles", &shot, &options, &ours);
        let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
        let (union, matched) = drawn_match(&gl, &ours, background);
        breakdown(model, "frame", &gl, &ours, background);
        // The same particles with no soft fade (no depth bound): if the misses
        // go, the fade's decode is what differs.
        {
            let mut plain = copy_scene(&base);
            let mut plain_visible = base_visible;
            let plain_layer = EffectsLayer::attach(vec![frame_set(frame)], &mut plain, &view, None);
            let plain_parts = H4ParticleParts::attach(&plain_layer, &mut plain, &mut shaders, &view, None, DepthConvention::GlFixup);
            plain_parts.register(&mut caches.shaders);
            bake(&plain_parts, frame);
            plain_visible.instances.extend(plain_layer.instances());
            plain_visible.instances.extend(plain_parts.instances());
            let (unfaded, _) = draw_scene(gpu, &mut caches, &desc, &plain, &plain_visible, &view);
            let (plain_union, plain_matched) = drawn_match(&gl, &unfaded, background);
            eprintln!("NOTE {model}: without the soft fade {:.2}% match", 100.0 * plain_matched as f64 / plain_union.max(1) as f64);
            breakdown(model, "no_fade", &gl, &unfaded, background);
            // Each slot alone, for which system the misses belong to.
            let mut alones = Vec::new();
            for (at, instance) in parts.instances().into_iter().enumerate() {
                let mut alone = visible.clone();
                alone.instances.retain(|entry| !parts.instances().contains(entry) || *entry == instance);
                let (one, _) = draw_scene(gpu, &mut caches, &desc, &scene, &alone, &view);
                let changed = one.as_chunks::<4>().0.iter().zip(ours.as_chunks::<4>().0.iter()).filter(|(a, b)| a != b).count();
                eprintln!("NOTE {model}: slot {at} alone leaves {changed} pixels unlike the whole frame");
                alones.push(one);
            }
            layer_report(model, &gl, &ours, &hdr, &alones, background);
            // The slots' sort offsets reversed (so the systems draw in the
            // other order): if this matches GL, the order is what differs.
            let mut swapped = copy_scene(&scene);
            let offsets: Vec<f32> = parts.materials().iter().map(|material| material.sort_offset).collect();
            for (at, &(instance, _)) in parts.instances().iter().enumerate() {
                let mesh = swapped.instances[instance as usize].mesh;
                let id = swapped.meshes[mesh.0 as usize].desc.parts[0].material;
                let old = &parts.materials()[at];
                let flipped = H4ParticleMaterial {
                    shared: Arc::clone(&old.shared),
                    feed: Arc::clone(&old.feed),
                    system: old.system,
                    slot: old.slot,
                    object: old.object,
                    sort_layer: old.sort_layer,
                    sort_offset: offsets[offsets.len() - 1 - at],
                    far_fade: old.far_fade,
                    values: Mutex::new(old.values.lock().unwrap_or_else(PoisonError::into_inner).clone()),
                    level: Mutex::new(None),
                    lighting: Mutex::new(DEFAULT_LIGHTING),
                };
                swapped.materials[id.0 as usize] = MaterialEntry { passes: Arc::new(flipped) };
            }
            let (reordered, _) = draw_scene(gpu, &mut caches, &desc, &swapped, &visible, &view);
            let (swap_union, swap_matched) = drawn_match(&gl, &reordered, background);
            eprintln!("NOTE {model}: sort offsets {offsets:?} reversed: {:.2}% match", 100.0 * swap_matched as f64 / swap_union.max(1) as f64);
            breakdown(model, "reversed", &gl, &reordered, background);
        }
        let dropped: usize = parts.feeds.iter().map(|feed| feed.dropped()).sum();
        if dropped > 0 {
            notes.push(format!("{dropped} particles past their slots' capacity"));
        }
        // The control: the same moment from a camera turned 0.3 radians.
        let mut turned = frame.clone();
        turned.camera.yaw += 0.3;
        if let Ok(built) = &built {
            built.bake(&turned, SHOT_SIZE);
        }
        bake(&parts, &turned);
        let (control, _) = draw_scene(gpu, &mut caches, &desc, &scene, &visible, &View::of_orbit(&turned.camera, SHOT_SIZE));
        let (control_union, control_matched) = drawn_match(&gl, &control, background);
        Ok(Outcome {
            union,
            drawn: matched as f64 / union.max(1) as f64,
            control: control_matched as f64 / control_union.max(1) as f64,
            stats,
            notes,
            counts: parts.counts,
        })
    }

    #[test]
    fn halo4_effect_particles_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_effect_particles_match_the_gl_preview: kit skipped (no Halo 4 kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("halo4_effect_particles_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        for (model, gated) in [(GATED, true), (REPORTED, false)] {
            let outcome = match compare_object(gpu, &source, model) {
                Ok(outcome) => outcome,
                Err(why) => {
                    if gated {
                        failures.push(why);
                    } else {
                        eprintln!("NOTE {why}");
                    }
                    continue;
                }
            };
            let Outcome { union, drawn, control, stats, notes, counts } = outcome;
            eprintln!(
                "NOTE {model}: {counts:?}; {} draws, {} waiting, {} failed, {} missing textures, errors {:?}; notes {notes:?}",
                stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.missing_textures, stats.errors
            );
            eprintln!("NOTE {model}: drawn {union} pixels, {:.2}% match; control (turned 0.3 rad) {:.2}%", 100.0 * drawn, 100.0 * control);
            if !gated {
                continue;
            }
            if counts.slots == 0 || counts.particles == 0 {
                failures.push(format!("{model}: no Halo 4 particle drew at {TIME} s ({counts:?})"));
            }
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if union < 500 {
                failures.push(format!("{model}: only {union} pixels drawn"));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if control >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

// moved from blam-render effects/particle_system/tests.rs
#[cfg(all(test, target_os = "macos"))]
pub(in crate::app::model_preview) mod particle_system_gate {
    //! The particle gate: a Halo 3 effect scenery object's particles drawn by
    //! the wgpu renderer match the GL preview's shot of the same object.
    //!
    //! Both sides run the same systems (the object preview's load), the same
    //! `ParticleField` to the same time from the same eye, and build the same
    //! corners; the GL preview projects them on the processor and draws them
    //! through `particle.frag` into its gen3 accumulation, the wgpu side through
    //! the WGSL port into Halo 3's object frame (B-5's, matched to the GL
    //! preview at 99.98%) with the particle stage before the composite. Pixels
    //! either picture draws (off the background) are compared; at least
    //! [`DRAWN_MATCH`] must agree within [`TOLERANCE`]. The control, which must
    //! fail the same threshold, is the wgpu frame from a camera turned 0.3
    //! radians: misplaced particles.

    use std::collections::HashMap;

    use blam_render::effects::effects::EffectsLayer;
    use blam_render::effects::effects::particle_stage;
    use blam_render::effects::particle_system::ParticleSet;
    use blam_sim::camera::orbiting_camera::PERSPECTIVE_FOV_Y;
    use blam_sim::camera::orbiting_camera::model_center_radius;
    use blam_sim::render::render_view::camera_view_frame;
    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::objects::object_functions::FunctionValues;
    use blam_render::render::lighting_interface::gen3_lighting_constants;
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_sim::render::render_view::DepthConvention;
    use blam_render::render::views::object_view::CompositeSettings;
    use blam_render::render::views::object_view::composite_stage;
    use blam_render::render::views::object_view::halo3_object_frame;
    use blam_render::render::views::object_view::halo3_object_scene;
    use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Shaders;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::shot::shoot_into;
    use blam_sim::math::bounds::IDENTITY_TRANSFORM;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render_stages::TargetRef;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_sim::effects::particles::particle_ground;
    use blam_tags::game::GameId;

    /// The share of drawn pixels that must match.
    const DRAWN_MATCH: f64 = 0.98;
    /// Per channel, in 0..1: one byte step with room for rounding.
    const TOLERANCE: f32 = 1.5 / 255.0;
    /// The moment both sides show.
    const TIME: f32 = 2.0;
    /// How far the eye stands from the focus: inside every unset LOD's whole band.
    const EYE_DISTANCE: f32 = 8.0;

    /// The gated object (alpha-blended soft smoke at a null model's marker),
    /// and one reported beside it without gating (fire, whose systems may
    /// include distortion, which the renderer does not draw yet).
    const GATED: &str = "levels\\solo\\030_outskirts\\fx\\crashed_phantom\\crashed_phantom_smoke";
    const REPORTED: &str = "levels\\solo\\030_outskirts\\fx\\crashed_phantom\\crashed_phantom_fire";

    /// The frame's systems as one set at the identity, run as the GL preview
    /// runs them for `frame`: its owners' function values, its pose, its
    /// ground, its lighting constants, its load, from its camera's eye.
    fn frame_set(frame: &ModelGpuFrame) -> ParticleSet {
        let values: HashMap<u8, FunctionValues> = frame
            .preview
            .particles
            .iter()
            .filter_map(|system| frame.function_values_of_object(system.object).map(|values| (system.object, values.clone())))
            .collect();
        let mut set = ParticleSet::new("gate".to_owned(), frame.preview.particles.clone(), IDENTITY_TRANSFORM);
        set.values = values;
        set.ground = particle_ground(&frame.preview);
        set.lighting = gen3_lighting_constants(frame);
        set.bones.clone_from(&frame.bones);
        set.load = frame.geometry_id;
        set.advance_to(frame.time, camera_view_frame(&frame.camera).eye);
        set
    }

    /// `scene` drawn by `desc` from `view`, redrawn until a frame draws with
    /// nothing waiting and nothing pending.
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

    /// How many pixels either picture draws, and how many of those match.
    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, usize) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let mut union = 0;
        let mut matched = 0;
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

    /// What one object's comparison found.
    struct Outcome {
        union: usize,
        drawn: f64,
        control: f64,
        stats: FrameStats,
        notes: Vec<String>,
        triangles: usize,
    }

    fn compare_object(gpu: &Gpu, source: &blam_tags::tag_file_backends::TagSource, model: &str) -> Result<Outcome, String> {
        let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("effect_scenery".to_owned()) };
        let mut options = ShotOptions::new(GameId::Halo3);
        options.no_prt = true;
        options.time = TIME;
        // A system's detail is nothing at its place and past 20 wu (unset LOD),
        // and the fit puts the eye 1.1·r / tan(fov / 2) from the focus: a null
        // model's radius is a hundredth of a unit, the eye inside the emitter.
        // Zoomed out to EYE_DISTANCE from a focus two units up the plume.
        let probe = shot_frame(source, &shot, &options);
        let (_, radius) = model_center_radius(&probe.frame.preview);
        let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
        options.scale = Some(fit / EYE_DISTANCE);
        options.focus = Some([0.0, 0.0, 2.0]);
        let loaded = shot_frame(source, &shot, &options);
        let frame = &loaded.frame;
        if frame.preview.particles.is_empty() {
            return Err(format!("{model}: the object preview read no particle systems"));
        }
        let mut shaders = Halo3Shaders::new(source);
        let built = halo3_object_scene(source, frame, &mut shaders, DepthConvention::GlFixup);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let mut notes = Vec::new();
        let (mut scene, mut visible) = match &built {
            Ok(built) => {
                built.register(&mut caches.shaders);
                built.bake(frame, SHOT_SIZE);
                let scene = Scene {
                    meshes: built.scene.meshes.clone(),
                    instances: built.scene.instances.clone(),
                    objects: Vec::new(),
                    materials: built.materials.iter().map(|(_, material)| blam_render::render_methods::render_method_submit::MaterialEntry { passes: material.clone() }).collect(),
                    constants: Default::default(),
                    bounds: built.scene.bounds,
                    moving: Default::default(),
                };
                (scene, built.visible())
            }
            Err(why) => {
                notes.push(format!("the model's scene did not build ({why}); particles alone"));
                (Scene::default(), VisibleSet::default())
            }
        };
        let composite = caches.shaders.register(composite_stage(&CompositeSettings::default()));
        let mut desc = halo3_object_frame(composite, frame.background);
        let at = desc.stages.iter().position(|stage| stage.name == "composite").unwrap_or(desc.stages.len());
        desc.stages.insert(at, particle_stage(TargetRef::Hdr, TargetRef::Depth));
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let layer = EffectsLayer::attach(vec![frame_set(frame)], &mut scene, &view, Some(TargetRef::Depth));
        notes.extend(layer.notes.iter().cloned());
        let triangles = layer.counts.triangles;
        visible.instances.extend(layer.instances());
        let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &scene, &visible, &view);
        let gl = golden_pixels("halo3_effect_particles", &shot, &options, &ours);
        let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
        let (union, matched) = drawn_match(&gl, &ours, background);
        // The control: the same moment from a camera turned 0.3 radians (the
        // feed builds the quads again for that view).
        let mut turned = frame.clone();
        turned.camera.yaw += 0.3;
        if let Ok(built) = &built {
            built.bake(&turned, SHOT_SIZE);
        }
        let (control, _) = draw_scene(gpu, &mut caches, &desc, &scene, &visible, &View::of_orbit(&turned.camera, SHOT_SIZE));
        let (control_union, control_matched) = drawn_match(&gl, &control, background);
        Ok(Outcome {
            union,
            drawn: matched as f64 / union.max(1) as f64,
            control: control_matched as f64 / control_union.max(1) as f64,
            stats,
            notes,
            triangles,
        })
    }

    #[test]
    fn halo3_effect_particles_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::Halo3) else {
            eprintln!("halo3_effect_particles_match_the_gl_preview: kit skipped (no Halo 3 kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("halo3_effect_particles_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        for (model, gated) in [(GATED, true), (REPORTED, false)] {
            let outcome = match compare_object(gpu, &source, model) {
                Ok(outcome) => outcome,
                Err(why) => {
                    if gated {
                        failures.push(why);
                    } else {
                        eprintln!("NOTE {why}");
                    }
                    continue;
                }
            };
            let Outcome { union, drawn, control, stats, notes, triangles } = outcome;
            eprintln!(
                "NOTE {model}: {triangles} particle triangles; {} draws, {} waiting, {} failed, {} missing textures, errors {:?}; notes {notes:?}",
                stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.missing_textures, stats.errors
            );
            eprintln!("NOTE {model}: drawn {union} pixels, {:.2}% match; control (turned 0.3 rad) {:.2}%", 100.0 * drawn, 100.0 * control);
            if !gated {
                continue;
            }
            if triangles == 0 {
                failures.push(format!("{model}: no particle drew at {TIME} s"));
            }
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if union < 500 {
                failures.push(format!("{model}: only {union} pixels drawn"));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if control >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

// moved from blam-render decorators/decorators_reach/level.rs
mod reach_decorator_wind {
    /// Forge World's decorators sway in its wind on the scene clock
    /// (Reach's rule, module doc); controls in
    /// [`wind_moves_decorators`](crate::app::model_preview::next::games::halo4::decorators::wind_moves_decorators).
    #[test]
    fn reach_decorators_sway_in_the_levels_wind() {
        use blam_sim::scenario::wind_halo4::WindRule;
        use crate::app::model_preview::next::games::halo4::decorators::wind_moves_decorators;
        let _ = wind_moves_decorators(blam_tags::game::GameId::HaloReach, "levels\\multi\\forge_halo\\forge_halo", WindRule::Reach);
    }
}
