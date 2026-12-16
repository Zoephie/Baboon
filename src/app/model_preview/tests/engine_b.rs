//! Kit tests that moved back from blam-render: they load objects through the
//! object view's own load (`next::harness::object_shot`, `object_goldens`,
//! `load_model_preview`), which is Baboon's.


// moved from blam-render src/render/views/object_view/features.rs
/// The feature gates: each GL feature of the object view drawn by the GL
/// preview and by [`halo3_featured_object_frame`], from the same loaded
/// frame and camera, PRT off, the sprite features dropped on both sides
/// (the light's flares would draw only in GL), compared as B-5's gate
/// compares (≥ [`gate::DRAWN_MATCH`] of drawn pixels within
/// [`gate::TOLERANCE`]). Two controls must fail the same threshold: the
/// camera turned 0.3 radians, and the frame with the feature off.
#[cfg(all(test, target_os = "macos"))]
pub mod features_gate {
    #[allow(unused_imports)]
    use blam_render::render::views::object_view::features::*;
    // The imports the moved code read through `super::*`.
    #[allow(unused_imports)]
    use blam_render::render::views::object_view::CompositeSettings;
    #[allow(unused_imports)]
    use blam_sim::models::model_features::paths::H3_LIGHTS;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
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
    use blam_render::render::views::object_view::halo3_object_scene_with;
    use blam_render::render::render_lightmap_shadows::Halo3SelfShadow;
    use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Shaders;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_tags::game::GameId;
    use blam_tags::tag_file_backends::TagSource;

    /// The shots' yaw, unless a case asks for another.
    pub const SHOT_YAW: f32 = 0.6;

    /// The share of drawn pixels that must match.
    pub const DRAWN_MATCH: f64 = 0.98;
    /// Per channel, in 0..1: one byte step with room for rounding.
    pub const TOLERANCE: f32 = 1.5 / 255.0;

    /// The features drawn as sprites, which neither frame here draws.
    const SPRITES: [&str; 7] = ["particles", "antennas", "gen3.cheap_emitters", "gen3.flares", "gen3.light_volumes", "gen3.strips", "gen3.screen_effects"];

    /// What a case proves; its second control turns it off.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Proves {
        /// The plain look through the featured frame (ODST); no off control.
        Plain,
        Decals,
        /// The self shadow and its apply (SW-H3b).
        SelfShadow,
        Lights,
        Bloom,
        /// Active camo (SW-H3c).
        Camo,
        /// The parts' PRT passes (SW-H3c); the off control is the scene
        /// built without them.
        Prt,
        /// The shield impact (S2-H3), at half damage.
        Shield,
    }

    impl Proves {
        /// `features` with this one off.
        fn off(self, features: Halo3ObjectFeatures) -> Option<Halo3ObjectFeatures> {
            match self {
                Self::Plain => None,
                Self::Decals => Some(Halo3ObjectFeatures { decals: false, ..features }),
                Self::SelfShadow => Some(Halo3ObjectFeatures { self_shadow: false, ..features }),
                Self::Lights => Some(Halo3ObjectFeatures { lights: 0, ..features }),
                Self::Bloom => Some(Halo3ObjectFeatures { bloom: false, ..features }),
                Self::Camo => Some(Halo3ObjectFeatures { camo: false, ..features }),
                // Not a stage: the scene's parts (`compare_object`).
                Self::Prt => None,
                Self::Shield => Some(Halo3ObjectFeatures { shield: false, ..features }),
            }
        }

        /// Whether `features` has this one on at all.
        fn on(self, features: &Halo3ObjectFeatures) -> bool {
            match self {
                Self::Plain => true,
                Self::Decals => features.decals,
                Self::SelfShadow => features.self_shadow,
                Self::Lights => features.lights > 0,
                Self::Bloom => features.bloom,
                Self::Camo => features.camo,
                Self::Prt => features.prt,
                Self::Shield => features.shield,
            }
        }
    }

    /// What one comparison found.
    pub struct Outcome {
        pub union: usize,
        pub drawn: f64,
        pub turned: f64,
        /// The frame with the feature off (none for `Plain`).
        pub off: Option<f64>,
        pub features: Halo3ObjectFeatures,
        pub stats: FrameStats,
        pub notes: Vec<String>,
    }

    impl Outcome {
        /// Why the case fails, if it does.
        pub fn failures(&self, model: &str, proves: Proves) -> Vec<String> {
            let mut failures = Vec::new();
            if self.stats.draws == 0 {
                failures.push(format!("{model}: the wgpu picture drew nothing"));
            }
            if self.stats.pipelines_failed > 0 || !self.stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", self.stats.pipelines_failed, self.stats.errors));
            }
            if self.union < 1000 {
                failures.push(format!("{model}: only {} pixels drawn", self.union));
            }
            if !proves.on(&self.features) {
                failures.push(format!("{model}: the object has no {proves:?} to prove ({:?})", self.features));
            }
            if self.drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * self.drawn, 100.0 * DRAWN_MATCH));
            }
            if self.turned >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * self.turned));
            }
            if let Some(off) = self.off
                && off >= DRAWN_MATCH
            {
                failures.push(format!("{model}: with {proves:?} off it still matched {:.2}%: the feature is not seen", 100.0 * off));
            }
            failures
        }
    }

    /// `scene` drawn by `desc` from `view`, redrawn until a frame draws with
    /// nothing waiting and nothing pending.
    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let visible = blam_render::render::render_visibility::VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, &visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    /// How many pixels either picture draws, and the share of those that match.
    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, f64) {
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
        (union, matched as f64 / union.max(1) as f64)
    }

    /// Where a self shadow case's pictures part: the pixels each side's
    /// shadow changes (against its own unshadowed picture), where the two
    /// unshadowed pictures already differ, and which side is darker where
    /// the shadowed pictures differ.
    fn shadow_breakdown(gl: &[u8], gl_off: &[u8], ours: &[u8], ours_off: &[u8]) -> String {
        let differs = |a: &[u8; 4], b: &[u8; 4]| a.iter().zip(b).take(3).any(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 > TOLERANCE);
        let brightness = |p: &[u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
        let [mut gl_only, mut ours_only, mut both, mut base, mut gl_darker, mut ours_darker] = [0usize; 6];
        let pixels = gl.as_chunks::<4>().0.iter().zip(gl_off.as_chunks::<4>().0).zip(ours.as_chunks::<4>().0).zip(ours_off.as_chunks::<4>().0);
        for (((g, g_off), o), o_off) in pixels {
            match (differs(g, g_off), differs(o, o_off)) {
                (true, false) => gl_only += 1,
                (false, true) => ours_only += 1,
                (true, true) => both += 1,
                (false, false) => {}
            }
            if differs(g_off, o_off) {
                base += 1;
            }
            if differs(g, o) {
                if brightness(g) < brightness(o) {
                    gl_darker += 1;
                } else {
                    ours_darker += 1;
                }
            }
        }
        format!(
            "shadow footprints: GL only {gl_only}, wgpu only {ours_only}, both {both}; the unshadowed pictures differ at {base} pixels; where the shadowed ones differ, GL is darker at {gl_darker}, wgpu at {ours_darker}"
        )
    }

    /// `model` (an object tag of `kind`) of `game`'s kit drawn by the GL
    /// preview and by the featured frame, with what `proves` needs on.
    /// The camera at `yaw` ([`SHOT_YAW`] unless a case asks for another).
    pub fn compare_object(gpu: &Gpu, source: &TagSource, game: GameId, model: &str, kind: &str, proves: Proves, yaw: f32) -> Result<Outcome, String> {
        let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw, pitch: 0.25, kind: Some(kind.to_owned()) };
        let mut options = ShotOptions::new(game);
        options.no_prt = proves != Proves::Prt;
        options.camo = proves == Proves::Camo;
        options.bloom = proves == Proves::Bloom;
        options.shadow = proves == Proves::SelfShadow;
        if proves == Proves::Shield {
            // `current_shield_damage` at half: the impact shows on a unit
            // whose model has the effect (`gen3_shield_showing`).
            options.forced.push((blam_sim::objects::damage_reach::SHIELD_DAMAGE.to_owned(), 0.5));
        }
        options.dropped = SPRITES.iter().map(|feature| (*feature).to_owned()).collect();
        if proves != Proves::Lights {
            options.dropped.push(H3_LIGHTS.to_owned());
        }
        let loaded = shot_frame(source, &shot, &options);
        let frame = &loaded.frame;
        let mut shaders = Halo3Shaders::new(&crate::app::model_preview::load::render_host::render_host(), source);
        let extras = Halo3MaterialExtras::FEATURED;
        let built = halo3_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, extras).map_err(|why| format!("{model}: the scene did not build: {why}"))?;
        let lights = halo3_frame_lights(frame);
        let features = Halo3ObjectFeatures { particles: false, ..Halo3ObjectFeatures::of(&built, frame, lights.len()) };
        let mut notes = built.notes.clone();
        notes.push(format!(
            "{} materials ({} decals, {} lit by the object's lights, {} with camo, {} with the shield impact), {} of {} object lights lit, {} PRT parts",
            built.materials.len(),
            built.materials.iter().filter(|(_, material)| material.decal()).count(),
            built.materials.iter().filter(|(_, material)| material.lights_dynamically()).count(),
            built.materials.iter().filter(|(_, material)| material.draws_camo()).count(),
            built.materials.iter().filter(|(_, material)| material.draws_shield()).count(),
            lights.len(),
            frame.preview.h3.lights.len(),
            built.prt_parts
        ));
        built.bake_lit(frame, SHOT_SIZE, &lights);
        if built.camo_sorted_parts() > 0 {
            notes.push(format!("{} blended parts in the camo sort, {} drawn ahead of the camo", built.camo_sorted_parts(), built.parts_behind_camo()));
        }
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let background = frame.background;
        let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
        let settings = CompositeSettings::default();
        let desc = halo3_featured_object_frame(&features, &settings, background, SHOT_SIZE);
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &view);
        let gl = golden_pixels("halo3_object_features", &shot, &options, &ours);
        let (union, drawn) = drawn_match(&gl, &ours, background_bytes);
        let mut off = proves.off(features).map(|off| {
            let desc = halo3_featured_object_frame(&off, &settings, background, SHOT_SIZE);
            drawn_match(&gl, &draw_scene(gpu, &mut caches, &desc, &built.scene, &view).0, background_bytes).1
        });
        if proves == Proves::Prt {
            // The same frame and camera, the parts on their lit pass.
            let unlit = halo3_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, Halo3MaterialExtras { prt: false, ..extras })
                .map_err(|why| format!("{model}: the scene without PRT did not build: {why}"))?;
            unlit.register(&mut caches.shaders);
            unlit.bake_lit(frame, SHOT_SIZE, &lights);
            let desc = halo3_featured_object_frame(&Halo3ObjectFeatures { prt: false, ..features }, &settings, background, SHOT_SIZE);
            off = Some(drawn_match(&gl, &draw_scene(gpu, &mut caches, &desc, &unlit.scene, &view).0, background_bytes).1);
        }
        if proves == Proves::SelfShadow {
            // Where the mismatch lies: each side's shadow footprint against
            // its own unshadowed picture, and the caster's bias measured.
            let mut unshadowed = options.clone();
            unshadowed.shadow = false;
            let off_desc = halo3_featured_object_frame(&Halo3ObjectFeatures { self_shadow: false, ..features }, &settings, background, SHOT_SIZE);
            let (ours_off, _) = draw_scene(gpu, &mut caches, &off_desc, &built.scene, &view);
            let gl_off = golden_pixels("halo3_object_unshadowed", &shot, &unshadowed, &ours_off);
            notes.push(shadow_breakdown(&gl, &gl_off, &ours, &ours_off));
            let scaled = Halo3SelfShadow::of_frame(frame, built.node_slots).map(|shadow| Halo3SelfShadow { bias_by_exponent: true, ..shadow });
            built.bake_shadowed(frame, SHOT_SIZE, &lights, scaled);
            let (exponent, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &view);
            built.bake_lit(frame, SHOT_SIZE, &lights);
            notes.push(format!(
                "with the caster's constant bias scaled by the depth's exponent (a float map's polygon offset): {:.2}% of drawn pixels match",
                100.0 * drawn_match(&gl, &exponent, background_bytes).1
            ));
        }
        let mut turned = frame.clone();
        turned.camera.yaw += 0.3;
        built.bake_lit(&turned, SHOT_SIZE, &halo3_frame_lights(&turned));
        let (control, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &View::of_orbit(&turned.camera, SHOT_SIZE));
        built.bake_lit(frame, SHOT_SIZE, &lights);
        let (_, turned) = drawn_match(&gl, &control, background_bytes);
        Ok(Outcome { union, drawn, turned, off, features, stats, notes })
    }

    /// Every case of `cases` on `game`'s kit, failing with each case's
    /// reasons; the counts and controls are printed.
    pub fn run_cases(test: &str, game: GameId, cases: &[(&str, &str, Proves)]) {
        let at: Vec<_> = cases.iter().map(|&(model, kind, proves)| (model, kind, proves, SHOT_YAW)).collect();
        run_cases_at(test, game, &at);
    }

    /// [`run_cases`], each case with the camera at its own yaw.
    pub fn run_cases_at(test: &str, game: GameId, cases: &[(&str, &str, Proves, f32)]) {
        let Some(source) = kit_source(game) else {
            eprintln!("{test}: kit skipped (no {game:?} kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(test) else {
            return;
        };
        let mut failures = Vec::new();
        for &(model, kind, proves, yaw) in cases {
            match compare_object(gpu, &source, game, model, kind, proves, yaw) {
                Ok(outcome) => {
                    for note in &outcome.notes {
                        eprintln!("NOTE {model}: {note}");
                    }
                    let stats = &outcome.stats;
                    eprintln!(
                        "NOTE {model} ({proves:?}): {:?}; {} draws, {} waiting, {} failed, {} without pass, errors {:?}",
                        outcome.features, stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.errors
                    );
                    eprintln!(
                        "NOTE {model} ({proves:?}): drawn {} pixels, {:.2}% match; turned {:.2}%; off {:?}",
                        outcome.union,
                        100.0 * outcome.drawn,
                        100.0 * outcome.turned,
                        outcome.off.map(|off| format!("{:.2}%", 100.0 * off))
                    );
                    failures.extend(outcome.failures(model, proves));
                }
                Err(why) => failures.push(why),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// Albedo decals (pre-lighting, alpha-blended `shader_decal`s), on the
    /// two kit objects whose decals cover the most of them. The large ammo
    /// crate (round 1's case) matched 100% with its decals, but they cover
    /// only 5.4% of its surface and 1.48% of its drawn pixels from the shot's
    /// camera, so the off control matched 98.52%: it could not tell the
    /// stage was there. Picked by a sweep of the 128 object render models
    /// that name a `shader_decal` (blam_tags bindings: each part's triangle
    /// area by its material's group): `blitzcan` (`human_military_decals`,
    /// 42.7% of its area) and `h_barrel_rusty` (`human_industrial_decals`,
    /// 17.8%), both `pre_lighting`.
    #[test]
    fn halo3_object_decals_match_the_gl_preview() {
        run_cases(
            "halo3_object_decals_match_the_gl_preview",
            GameId::Halo3,
            &[
                ("objects\\gear\\human\\military\\blitzcan\\blitzcan", "crate", Proves::Decals),
                ("objects\\gear\\human\\industrial\\h_barrel_rusty\\h_barrel_rusty", "crate", Proves::Decals),
            ],
        );
    }

    /// Object lights: the flood generator's attached light.
    #[test]
    fn halo3_object_lights_match_the_gl_preview() {
        run_cases(
            "halo3_object_lights_match_the_gl_preview",
            GameId::Halo3,
            &[("objects\\gear\\human\\military\\generator_light\\generator_flood", "crate", Proves::Lights)],
        );
    }

    /// The self shadow and its apply (`H2_SHOT_SHADOW`: the dx9 shadow
    /// passes in the GL preview), on the Master Chief (arms and
    /// armour over the body) and the Warthog (wheels under the fenders).
    #[test]
    fn halo3_object_self_shadow_matches_the_gl_preview() {
        run_cases(
            "halo3_object_self_shadow_matches_the_gl_preview",
            GameId::Halo3,
            &[("objects\\characters\\masterchief\\masterchief", "biped", Proves::SelfShadow), ("objects\\vehicles\\warthog\\warthog", "vehicle", Proves::SelfShadow)],
        );
    }

    /// The PRT passes (on by default in the panel; 96% of the kit's object
    /// render models bake PRT: 1346 ambient, 131 quadratic, 24 linear of
    /// 1614 read), one object of each kind: the large ammo crate (ambient),
    /// the Warthog (linear) and the Master Chief (quadratic).
    #[test]
    fn halo3_object_prt_matches_the_gl_preview() {
        run_cases(
            "halo3_object_prt_matches_the_gl_preview",
            GameId::Halo3,
            &[
                ("objects\\gear\\human\\military\\h_ammo_crate_lg\\h_ammo_crate_lg", "crate", Proves::Prt),
                ("objects\\vehicles\\warthog\\warthog", "vehicle", Proves::Prt),
                ("objects\\characters\\masterchief\\masterchief", "biped", Proves::Prt),
            ],
        );
    }

    /// Active camo, on the Warthog and the Phantom: objects with blended
    /// parts both sides of their origin, which the camo sort splits. Over
    /// the preview's flat background a fully camouflaged object shows
    /// nothing but what the camo does not cover, so an object of opaque
    /// parts alone cannot prove it (switch-failures-2: the Master Chief drew
    /// 16 pixels in both pictures). Here the blended parts behind the
    /// origin vanish under the camo and the near ones draw over it; the off
    /// control draws the whole object.
    ///
    /// The Warthog is shot from the front (the yaw turned half round): from
    /// the usual yaw its windshield and glass (the `f_hull` base
    /// permutation's `windshield`, 199 indices, and `glass`, its largest
    /// blended parts) lie behind the origin and vanish under the camo, which
    /// left 203 drawn pixels (switch-failures-3: all matched, too few to
    /// prove anything). From the front they sort ahead of the origin and
    /// draw over the camo.
    #[test]
    fn halo3_object_camo_matches_the_gl_preview() {
        run_cases_at(
            "halo3_object_camo_matches_the_gl_preview",
            GameId::Halo3,
            &[
                ("objects\\vehicles\\warthog\\warthog", "vehicle", Proves::Camo, SHOT_YAW + std::f32::consts::PI),
                ("objects\\vehicles\\phantom\\phantom", "vehicle", Proves::Camo, SHOT_YAW),
            ],
        );
    }

    /// The shield impact (`shield_impact`, S2-H3) at half damage, on the
    /// Master Chief and an Elite: units whose models carry the impact
    /// effect. The plasma scrolls with the frame's time, which both
    /// pictures share.
    #[test]
    fn halo3_object_shield_matches_the_gl_preview() {
        run_cases(
            "halo3_object_shield_matches_the_gl_preview",
            GameId::Halo3,
            &[("objects\\characters\\masterchief\\masterchief", "biped", Proves::Shield), ("objects\\characters\\elite\\elite", "biped", Proves::Shield)],
        );
    }

    /// The bloom, on B-5's two objects.
    #[test]
    fn halo3_object_bloom_matches_the_gl_preview() {
        run_cases(
            "halo3_object_bloom_matches_the_gl_preview",
            GameId::Halo3,
            &[("objects\\characters\\masterchief\\masterchief", "biped", Proves::Bloom), ("objects\\vehicles\\phantom\\phantom", "vehicle", Proves::Bloom)],
        );
    }
}

// moved from blam-render src/render/views/object_view/mod.rs
/// The gate (B-5): each Halo 3 object of the GL preview's `PIXEL_SET` drawn
/// by the GL preview and by this frame, from the same loaded frame and
/// camera, in the `plain` look with PRT off (not ported), compared pixel by
/// pixel. A pixel matches when every channel is within one 8-bit step: the
/// pictures are read back as bytes, so a float rounding that lands on the
/// neighbouring byte is the finest difference this can see (the proof
/// round's 1e-3 compared float targets). The first run at 1e-3 found
/// 10,062 of phantom's 10,214 misses at exactly 1 byte, GL brighter and
/// darker alike. Over the pixels either picture draws (not the cleared
/// background), at least [`DRAWN_MATCH`] must match; the fraction over the
/// whole picture is printed beside it.
/// The control, which must fail the same threshold, is the frame drawn with
/// the camera turned 0.3 radians: a mis-posed object.
#[cfg(all(test, target_os = "macos"))]
pub mod object_view_gate {
    #[allow(unused_imports)]
    use blam_render::render::views::object_view::*;
    // The imports the moved code read through `super::*`.
    #[allow(unused_imports)]
    use std::collections::HashMap;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::Halo3Shaders;
    #[allow(unused_imports)]
    use blam_render::render::render::ModelGpuFrame;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::DepthConvention;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshEntry;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
    use blam_sim::tag_files::test_kits::kit_source;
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

    /// The share of drawn pixels that must match.
    const DRAWN_MATCH: f64 = 0.98;
    /// A pixel matches within this, per channel, in 0..1: one byte step
    /// (1/255) with room for the comparison's own float rounding.
    const TOLERANCE: f32 = 1.5 / 255.0;

    const OBJECTS: [(&str, &str); 2] = [("objects\\characters\\masterchief\\masterchief", "biped"), ("objects\\vehicles\\phantom\\phantom", "vehicle")];

    /// The object frame's caches for `built`, its stages registered, and
    /// the frame compositing over `background`.
    fn caches_for(gpu: &Gpu, built: &Halo3ObjectScene, background: [f32; 3]) -> (ResourceCaches, FrameDesc) {
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let composite = caches.shaders.register(composite_stage(&CompositeSettings::default()));
        (caches, halo3_object_frame(composite, background))
    }

    /// `scene` drawn by `desc` from `view`, redrawn until a frame draws with
    /// nothing waiting and nothing pending (as `harness::shot::shoot`).
    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let visible = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, &visible, caches, view, encoder, &targets));
            // Settled only once a frame drew with nothing waiting: a frame
            // whose pipelines finished just after it skipped those draws.
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    /// `built`'s scene with the parts of scene material `left` taken out.
    fn without(built: &Halo3ObjectScene, left: u32) -> Scene {
        let desc = &built.scene.meshes[0].desc;
        let parts = desc.parts.iter().filter(|part| part.material.0 != left).cloned().collect();
        Scene {
            meshes: vec![MeshEntry { desc: MeshDesc { parts, ..desc.clone() } }],
            instances: built.scene.instances.clone(),
            objects: Vec::new(),
            materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect(),
            constants: Default::default(),
            bounds: built.scene.bounds,
            moving: Default::default(),
        }
    }

    /// The largest channel difference of two pixels, in bytes.
    fn pixel_diff(a: &[u8], b: &[u8]) -> u8 {
        a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
    }

    /// Where the drawn pixels that do not match lie, printed: a histogram
    /// of their largest channel difference; whether the GL picture is the
    /// brighter (light the wgpu frame does not draw: object lights, effects);
    /// and, by scene material, how many of its pixels differ and how many of
    /// those sit on an edge (a neighbour owned by another material or by
    /// nothing: rasterization). A pixel's owner is the material whose
    /// removal changes the wgpu picture there (`owners`, one per pixel;
    /// `u32::MAX` for none).
    fn breakdown(model: &str, built: &Halo3ObjectScene, frame: &ModelGpuFrame, gl: &[u8], ours: &[u8], owners: &[u32], background: [u8; 3]) {
        let [width, height] = SHOT_SIZE.map(|side| side as usize);
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let tolerance = (TOLERANCE * 255.0).floor() as u8;
        let mut histogram = [0usize; 6];
        let (mut brighter, mut darker) = (0usize, 0usize);
        // Per owner: pixels owned, differing, differing on an edge, largest difference.
        let mut by_owner: HashMap<u32, [usize; 4]> = HashMap::new();
        for y in 0..height {
            for x in 0..width {
                let at = y * width + x;
                let (a, b) = (&gl[at * 4..at * 4 + 4], &ours[at * 4..at * 4 + 4]);
                let owner = owners[at];
                let entry = by_owner.entry(owner).or_insert([0; 4]);
                entry[0] += 1;
                if !(drawn(a) || drawn(b)) {
                    continue;
                }
                let diff = pixel_diff(a, b);
                if diff <= tolerance {
                    continue;
                }
                let bucket = match diff {
                    1 => 0,
                    2 => 1,
                    3..=4 => 2,
                    5..=8 => 3,
                    9..=16 => 4,
                    _ => 5,
                };
                histogram[bucket] += 1;
                let sum = |pixel: &[u8]| pixel[..3].iter().map(|&c| u32::from(c)).sum::<u32>();
                if sum(a) > sum(b) {
                    brighter += 1;
                } else {
                    darker += 1;
                }
                let edge = (y.saturating_sub(1)..(y + 2).min(height))
                    .any(|ny| (x.saturating_sub(1)..(x + 2).min(width)).any(|nx| owners[ny * width + nx] != owner));
                entry[1] += 1;
                if edge {
                    entry[2] += 1;
                }
                entry[3] = entry[3].max(usize::from(diff));
            }
        }
        eprintln!(
            "NOTE {model}: differing drawn pixels by largest byte difference: 1: {}, 2: {}, 3-4: {}, 5-8: {}, 9-16: {}, 17+: {}; GL brighter {brighter}, darker {darker}",
            histogram[0], histogram[1], histogram[2], histogram[3], histogram[4], histogram[5]
        );
        let mut rows: Vec<_> = by_owner.into_iter().filter(|(_, counts)| counts[1] > 0).collect();
        rows.sort_by_key(|(_, counts)| std::cmp::Reverse(counts[1]));
        for (owner, [owned, differing, edge, largest]) in rows.into_iter().take(20) {
            let name = built
                .materials
                .get(owner as usize)
                .and_then(|(index, material)| Some(format!("{} {:?}", frame.preview.materials.get(*index)?.shader_path, material.entries())))
                .unwrap_or_else(|| "(no wgpu material: background, or what only GL draws)".to_owned());
            eprintln!("NOTE {model}:   {differing} differ ({edge} on edges, largest {largest}) of {owned} pixels: {name}");
        }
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

    #[test]
    fn halo3_objects_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::Halo3) else {
            eprintln!("halo3_objects_match_the_gl_preview: kit skipped (no Halo 3 kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("halo3_objects_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        for (model, kind) in OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::Halo3);
            options.no_prt = true;
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let mut shaders = Halo3Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
            let built = match halo3_object_scene(&source, frame, &mut shaders, DepthConvention::GlFixup) {
                Ok(built) => built,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            for note in &built.notes {
                eprintln!("NOTE {model}: {note}");
            }
            eprintln!("NOTE {model}: {} materials, {} parts, {} object lights in the preview", built.materials.len(), built.scene.meshes[0].desc.parts.len(), frame.preview.h3.lights.len());
            built.bake(frame, SHOT_SIZE);
            let background = frame.background;
            let view = View::of_orbit(&frame.camera, SHOT_SIZE);
            let (mut caches, desc) = caches_for(gpu, &built, background);
            let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &view);
            let gl = golden_pixels("halo3_objects", &shot, &options, &ours);
            eprintln!(
                "NOTE {model}: {} draws, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
                stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
            );
            let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
            let whole = compare(&gl, &ours, TOLERANCE);
            let (union, matched) = drawn_match(&gl, &ours, background_bytes);
            let drawn = matched as f64 / union.max(1) as f64;
            eprintln!(
                "NOTE {model}: {} of {} pixels within {TOLERANCE} ({:.2}%), largest {:.4}; drawn: {matched} of {union} ({:.2}%)",
                whole.pixels - whole.differing,
                whole.pixels,
                100.0 * (whole.pixels - whole.differing) as f64 / whole.pixels as f64,
                whole.max,
                100.0 * drawn
            );
            // The control: the same frame from a camera turned 0.3 radians.
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            built.bake(&turned, SHOT_SIZE);
            let (control, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &View::of_orbit(&turned.camera, SHOT_SIZE));
            built.bake(frame, SHOT_SIZE);
            let (control_union, control_matched) = drawn_match(&gl, &control, background_bytes);
            let control_drawn = control_matched as f64 / control_union.max(1) as f64;
            eprintln!("NOTE {model}: control (turned 0.3 rad) drawn match {:.2}%", 100.0 * control_drawn);
            // Who owns each pixel: the first material whose removal changes it.
            if stats.draws > 0 && drawn < 1.0 {
                let mut owners = vec![u32::MAX; ours.len() / 4];
                for material in 0..built.materials.len() as u32 {
                    let (missing, _) = draw_scene(gpu, &mut caches, &desc, &without(&built, material), &view);
                    for (at, owner) in owners.iter_mut().enumerate() {
                        if *owner == u32::MAX && ours[at * 4..at * 4 + 4] != missing[at * 4..at * 4 + 4] {
                            *owner = material;
                        }
                    }
                }
                breakdown(model, &built, frame, &gl, &ours, &owners, background_bytes);
            }
            if stats.draws == 0 {
                failures.push(format!("{model}: the wgpu picture drew nothing ({} parts, {} materials)", built.scene.meshes[0].desc.parts.len(), built.materials.len()));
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
}

// moved from blam-render src/render/views/object_view/mod.rs
// ODST's object view on the wgpu renderer: ODST's objects draw through
// Halo 3's object frame and materials, unchanged, as the GL preview draws
// them through `H3Game` (`renderer::game`: `Halo3 | Halo3Odst` route to
// Halo 3's game, `load::games` swapping in `ODST_RULES` alone). Nothing of
// the level's ODST differences reaches an object view: the `stipple` fade
// is the level's instance fade. VISR over an object (a screen effect's
// `vision mode`, or the View menu's toggle) is Halo 3's object frame's
// too (`halo3::object_picture`).
//
// What is here is the gate (SW-H3): ODST kit objects of its own drawn by
// the GL preview and by Halo 3's featured object frame
// (`halo3::object_features`, plain look: PRT, bloom and the object's
// lights off, sprite features dropped on both sides), compared as B-5's
// Halo 3 gate compares; and (SW-H3c) the same objects with their PRT
// passes on.
#[cfg(all(test, target_os = "macos"))]
pub mod object_view_odst_gate {
    use super::features_gate::Proves;
    use super::features_gate::run_cases;
    use blam_tags::game::GameId;

    /// The Rookie's armour (ODST's own biped) and the Olifaunt (a vehicle
    /// only ODST ships), each at least [`DRAWN_MATCH`](super::features_gate::DRAWN_MATCH)
    /// of its drawn pixels within one byte step; the control, the camera
    /// turned 0.3 radians, must fail.
    #[test]
    fn odst_objects_match_the_gl_preview() {
        run_cases(
            "odst_objects_match_the_gl_preview",
            GameId::Halo3Odst,
            &[("objects\\characters\\odst\\odst", "biped", Proves::Plain), ("objects\\vehicles\\olifaunt\\olifaunt", "vehicle", Proves::Plain)],
        );
    }

    /// The PRT passes on ODST's own objects (SW-H3c): the Rookie bakes PRT
    /// ambient on every mesh, the Olifaunt PRT quadratic. Controls: the
    /// camera turned, and the scene built without its PRT passes.
    #[test]
    fn odst_object_prt_matches_the_gl_preview() {
        run_cases(
            "odst_object_prt_matches_the_gl_preview",
            GameId::Halo3Odst,
            &[("objects\\characters\\odst\\odst", "biped", Proves::Prt), ("objects\\vehicles\\olifaunt\\olifaunt", "vehicle", Proves::Prt)],
        );
    }

    /// The shield impact at half damage (S2-H3) on ODST's own units: the
    /// Brute, whose model's override (`brute_3p_shield_impact`) asks for
    /// procedural UVs, so it draws `shield_impact_procedural_uv`; and the
    /// Engineer, whose override (`engineer_3p_shield_impact`) does not, so
    /// it draws `shield_impact`. Controls: the camera turned, and the shield
    /// stage off.
    #[test]
    fn odst_object_shield_matches_the_gl_preview() {
        run_cases(
            "odst_object_shield_matches_the_gl_preview",
            GameId::Halo3Odst,
            &[("objects\\characters\\brute\\brute", "biped", Proves::Shield), ("objects\\characters\\engineer\\engineer", "biped", Proves::Shield)],
        );
    }
}

// moved from blam-render src/render/views/object_view_reach/mod.rs
/// The gate: Reach objects drawn by the GL preview and by this frame from the
/// same loaded frame and camera, in the plain look (PRT off, the object's
/// Reach lights and cheap lights dropped from both, no bloom, shadow or
/// camo), compared pixel by pixel as B-5's gate compares Halo 3's: a pixel
/// matches when every channel is within one 8-bit step; over the pixels
/// either picture draws at least [`DRAWN_MATCH`] must match. The control,
/// which must fail it, is the frame from a camera turned 0.3 radians.
#[cfg(all(test, target_os = "macos"))]
pub mod object_view_reach_gate {
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_reach::*;
    // The imports the moved code read through `super::*`.
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_reach::ReachShaders;
    #[allow(unused_imports)]
    use blam_render::render::render::ModelGpuFrame;
    #[allow(unused_imports)]
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::DepthConvention;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshEntry;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::gates::compare;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_tags::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;

    const OBJECTS: [(&str, &str); 2] = [("objects\\characters\\spartans\\spartans", "biped"), ("objects\\vehicles\\human\\warthog\\warthog", "vehicle")];

    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let visible = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, &visible, caches, view, encoder, &targets));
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

    /// Per scene material, how many drawn pixels differ where removing that
    /// material changes the wgpu picture (what to look at first).
    #[allow(clippy::too_many_arguments)]
    fn breakdown(model: &str, built: &ReachObjectScene, frame: &ModelGpuFrame, gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, view: &View, gl: &[u8], ours: &[u8]) {
        let tolerance = (TOLERANCE * 255.0).floor() as u8;
        let differs = |at: usize| gl[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).any(|(x, y)| x.abs_diff(*y) > tolerance);
        let mut counted = vec![false; ours.len() / 4];
        for material in 0..built.materials.len() as u32 {
            let desc_mesh = &built.scene.meshes[0].desc;
            let parts = desc_mesh.parts.iter().filter(|part| part.material.0 != material).cloned().collect();
            let scene = Scene {
                meshes: vec![MeshEntry { desc: MeshDesc { parts, ..desc_mesh.clone() } }],
                instances: built.scene.instances.clone(),
                objects: Vec::new(),
                materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect(),
                constants: Default::default(),
                bounds: built.scene.bounds,
                moving: Default::default(),
            };
            let (missing, _) = draw_scene(gpu, caches, desc, &scene, view);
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
    fn reach_objects_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("reach_objects_match_the_gl_preview: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("reach_objects_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        for (model, kind) in OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::HaloReach);
            options.no_prt = true;
            options.dropped = vec!["reach.lights".to_owned(), "reach.cheap_lights".to_owned()];
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let mut shaders = ReachShaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
            let built = match reach_object_scene(&source, frame, &mut shaders, DepthConvention::GlFixup) {
                Ok(built) => built,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            for note in &built.notes {
                eprintln!("NOTE {model}: {note}");
            }
            eprintln!(
                "NOTE {model}: {} materials, {} parts, {} screen effects",
                built.materials.len(),
                built.scene.meshes[0].desc.parts.len(),
                frame.preview.gen3.screen_effects.len()
            );
            let screen = Gen3ScreenSettings::default();
            built.bake(frame, SHOT_SIZE, &screen);
            let background = frame.background;
            let view = View::of_orbit(&frame.camera, SHOT_SIZE);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            built.register(&mut caches.shaders);
            let composite = caches.shaders.register(reach_composite_stage(&ReachCompositeSettings::from_screen(&screen)));
            let desc = reach_object_frame(composite, background);
            let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &view);
            let gl = golden_pixels("reach_objects", &shot, &options, &ours);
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
            built.bake(&turned, SHOT_SIZE, &screen);
            let (control, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &View::of_orbit(&turned.camera, SHOT_SIZE));
            built.bake(frame, SHOT_SIZE, &screen);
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
}

// moved from blam-render src/render/views/object_view_reach/features.rs
/// The gates: each feature drawn by the GL preview and by this frame from the
/// same loaded frame and camera, compared as the plain gate compares
/// (`object_frame::gate`): over the pixels either picture draws, at least
/// [`DRAWN_MATCH`] within one 8-bit step. Two controls must fail: the frame
/// from a camera turned 0.3 radians, and the feature off, which must match
/// the GL preview's feature picture on under half of the pixels the feature
/// changes there (at least [`FEATURE_PIXELS`] of them, or the kit object does
/// not show the feature).
#[cfg(all(test, target_os = "macos"))]
pub mod object_view_reach_features_gate {
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_reach::features::*;
    // The imports the moved code read through `super::*`.
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_reach::ReachCompositeSettings;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_reach::ObjectScreen;
    #[allow(unused_imports)]
    use blam_render::render::render_objects_reach::shield_impact::shows_reach_shield;
    #[allow(unused_imports)]
    use blam_sim::models::model_features::paths::{PARTICLES, REACH_CHEAP_LIGHTS, REACH_LIGHTS};
    #[allow(unused_imports)]
    use blam_render::render::render::ModelGpuFrame;
    #[allow(unused_imports)]
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::{DepthConvention, Mat4};
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
    use blam_sim::models::model_features::paths::{GEN3_CHEAP_EMITTERS, GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_SCREEN_EFFECTS, GEN3_STRIPS};
    use blam_sim::tag_files::test_kits::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::cache_budget::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::render::views::object_view_reach::reach_object_scene;
    use blam_render::rasterizer::rasterizer_shader_definitions_reach::ReachShaders;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_tags::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;
    const FEATURE_PIXELS: usize = 200;
    const OBJECTS: [(&str, &str); 2] = [("objects\\characters\\spartans\\spartans", "biped"), ("objects\\vehicles\\human\\warthog\\warthog", "vehicle")];
    /// The `primary scale`s of the kit objects' attached `light`s (their
    /// `object/attachments`): the warthog's brake lights (`brakelights`), its
    /// dashboard lights and headlight beam (`driver_seat_power`), the
    /// spartans' shield-down glow (`shield_down`, a 0.5 sphere at its marker).
    const LIGHT_SCALES: [&str; 3] = ["brakelights", "driver_seat_power", "shield_down"];

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Feature {
        Shadow,
        Lights,
        Bloom,
        Camo,
        /// The parts' PRT passes (S2-RE): the GL preview's PRT on (the
        /// panel's default) against off.
        Prt,
        /// The shield impact at half damage (S2-RE).
        Shield,
    }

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

    fn matches(a: &[u8], b: &[u8]) -> bool {
        a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE)
    }

    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> f64 {
        drawn_match_over(gl, wgpu, None, background)
    }

    /// [`drawn_match`] over the pixels `gl`, `wgpu` or `also` draws: with
    /// `also` the GL picture without the feature, the object's own outline
    /// joins the pixels compared (full camo on the preview's flat
    /// background shows the background, so neither camo picture draws).
    fn drawn_match_over(gl: &[u8], wgpu: &[u8], also: Option<&[u8]>, background: [u8; 3]) -> f64 {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0usize, 0usize);
        for (index, (a, b)) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()).enumerate() {
            let outline = also.and_then(|also| also.get(index * 4..index * 4 + 4)).is_some_and(drawn);
            if drawn(a) || drawn(b) || outline {
                union += 1;
                matched += usize::from(matches(a, b));
            }
        }
        matched as f64 / union.max(1) as f64
    }

    /// The pixels where `on` and `off` differ, and of them how many `ours`
    /// matches `on` at.
    fn feature_match(on: &[u8], off: &[u8], ours: &[u8]) -> (usize, usize) {
        let (mut changed, mut matched) = (0usize, 0usize);
        for ((a, b), c) in on.as_chunks::<4>().0.iter().zip(off.as_chunks::<4>().0.iter()).zip(ours.as_chunks::<4>().0.iter()) {
            if !matches(a, b) {
                changed += 1;
                matched += usize::from(matches(a, c));
            }
        }
        (changed, matched)
    }

    /// The object drawn by this frame with `switches`, from `frame` (and the
    /// frame turned 0.3 radians when `turned`).
    fn ours(source: &blam_tags::tag_file_backends::TagSource, gpu: &Gpu, frame: &ModelGpuFrame, switches: ObjectFeatureSwitches, turned: bool) -> Result<(Vec<u8>, FrameStats, usize), String> {
        let mut shaders = ReachShaders::new(&crate::app::model_preview::load::render_host::render_host(), source);
        let mut built = reach_object_scene(source, frame, &mut shaders, DepthConvention::GlFixup)?;
        for note in built.notes.iter().filter(|note| note.starts_with("PRT") || note.contains("shield")) {
            eprintln!("NOTE {note}");
        }
        let features = ReachObjectFeatures::build(&mut built, frame, switches);
        let screen = Gen3ScreenSettings::default();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let composite = caches.shaders.register(features.composite_stage(&ReachCompositeSettings::from_screen(&screen)));
        let desc = features.frame(composite, frame.background);
        let mut shown = frame.clone();
        if turned {
            shown.camera.yaw += 0.3;
        }
        features.bake(&built, &shown, SHOT_SIZE, &screen);
        let visible = features.visible();
        let extra = visible.instances.len() - 1;
        let (pixels, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &visible, &View::of_orbit(&shown.camera, SHOT_SIZE));
        Ok((pixels, stats, extra))
    }

    fn gate(feature: Feature) {
        let name = format!("reach_object_{feature:?}_matches_the_gl_preview").to_lowercase();
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(&name) else {
            return;
        };
        let lights = ["reach.lights".to_owned(), "reach.cheap_lights".to_owned()];
        let mut failures = Vec::new();
        let mut shown_anywhere = false;
        for (model, kind) in OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut off = ShotOptions::new(GameId::HaloReach);
            off.no_prt = true;
            off.dropped = lights.to_vec();
            off.dropped.push(PARTICLES.to_owned());
            if feature == Feature::Lights {
                // At rest every attached light's scale is 0, so neither
                // preview lights anything: switched on, both sides read the
                // same values. What else those scales start (the brake
                // lights' lens flares, the beams' volumes, emitters) is left
                // out of both GL pictures, so they differ by the lights alone.
                off.forced = LIGHT_SCALES.iter().map(|name| ((*name).to_owned(), 1.0)).collect();
                off.dropped.extend([GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_CHEAP_EMITTERS, GEN3_STRIPS, GEN3_SCREEN_EFFECTS].map(str::to_owned));
            }
            let mut on = off.clone();
            match feature {
                Feature::Shadow => on.shadow = true,
                Feature::Bloom => on.bloom = true,
                Feature::Lights => on.dropped.retain(|feature| !lights.contains(feature)),
                Feature::Camo => on.camo = true,
                Feature::Prt => on.no_prt = false,
                // `current_shield_damage` forced to 0.5: the shield shows
                // (`ShieldSettings::showing`), recent and current alike.
                Feature::Shield => on.forced.push((blam_sim::objects::damage_reach::SHIELD_DAMAGE.to_owned(), 0.5)),
            }
            let loaded = shot_frame(&source, &shot, &on);
            let frame = &loaded.frame;
            let switches = ObjectFeatureSwitches {
                shadow: feature == Feature::Shadow,
                lights: feature == Feature::Lights,
                bloom: feature == Feature::Bloom,
                particles: false,
                camo: feature == Feature::Camo,
                shield: feature == Feature::Shield,
                screen: false,
                sprites: false,
                flares: false,
            };
            if feature == Feature::Prt {
                eprintln!("NOTE {name} {model}: {} PRT coefficient vertices for {} vertices", frame.preview.gen3.prt.as_ref().map_or(0, |prt| prt.vertices.len()), frame.preview.vertices.len());
            }
            if feature == Feature::Shield {
                eprintln!("NOTE {name} {model}: shield read {}, shows {}", frame.preview.reach.shield.is_some(), blam_render::render::render_objects_reach::shield_impact::shows_reach_shield(frame));
            }
            let (with, stats, extra) = match ours(&source, gpu, frame, switches, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            // PRT is the scene's (`frame.prt`), not a switch: off is the
            // frame without it.
            let mut plain = frame.clone();
            plain.prt = false;
            let Ok((without, _, _)) = ours(&source, gpu, &plain, ObjectFeatureSwitches::default(), false) else { continue };
            let (golden_on, golden_off) = (golden_pixels(&name, &shot, &on, &with), golden_pixels(&name, &shot, &off, &without));
            let (gl_on, gl_off) = (&golden_on, &golden_off);
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            // Full camo over the preview's flat background shows that
            // background from any camera: its pictures are compared over the
            // object's outline too (`gl_off`'s drawn pixels), and the camera
            // is proven on the object without it (this frame's camo off
            // against the GL camo off; turned, that must fail).
            let camo = feature == Feature::Camo;
            let drawn = drawn_match_over(gl_on, &with, camo.then_some(gl_off.as_slice()), background);
            let turned_drawn = if camo {
                let Ok((turned, _, _)) = ours(&source, gpu, frame, ObjectFeatureSwitches::default(), true) else { continue };
                let off_drawn = drawn_match(gl_off, &without, background);
                eprintln!("NOTE {name} {model}: without camo {:.2}% of drawn pixels match the GL picture without it", 100.0 * off_drawn);
                if off_drawn < DRAWN_MATCH {
                    failures.push(format!("{model}: without camo {:.2}% of drawn pixels match, under {:.0}%", 100.0 * off_drawn, 100.0 * DRAWN_MATCH));
                }
                drawn_match(gl_off, &turned, background)
            } else {
                let Ok((turned, _, _)) = ours(&source, gpu, frame, switches, true) else { continue };
                drawn_match(gl_on, &turned, background)
            };
            let (changed, off_matched) = feature_match(gl_on, gl_off, &without);
            let (_, on_matched) = feature_match(gl_on, gl_off, &with);
            eprintln!(
                "NOTE {name} {model}: {} draws, {} failed, errors {:?}; {extra} feature instances drawn; drawn match {:.2}%; feature pixels {changed}: on matches {on_matched}, off matches {off_matched}; turned {:.2}%",
                stats.draws,
                stats.pipelines_failed,
                stats.errors,
                100.0 * drawn,
                100.0 * turned_drawn
            );
            if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} draws, {} pipelines failed: {:?}", stats.draws, stats.pipelines_failed, stats.errors));
            }
            // Every pass of a mesh with the PRT stream names its layout: a
            // pass skipped for another would leave its part undrawn.
            if stats.layout_mismatches > 0 {
                failures.push(format!("{model}: {} draws skipped for a layout other than their mesh's", stats.layout_mismatches));
            }
            if changed < FEATURE_PIXELS {
                eprintln!("NOTE {name} {model}: the GL preview's feature changes only {changed} pixels: not shown by this object");
                continue;
            }
            shown_anywhere = true;
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned_drawn));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{model}: with the feature off {off_matched} of the {changed} pixels it changes still match: the gate cannot see it"));
            }
        }
        if !shown_anywhere {
            failures.push(format!("no kit object shows {feature:?} in the GL preview: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn reach_object_shadow_matches_the_gl_preview() {
        gate(Feature::Shadow);
    }

    #[test]
    fn reach_object_lights_match_the_gl_preview() {
        gate(Feature::Lights);
    }

    #[test]
    fn reach_object_bloom_matches_the_gl_preview() {
        gate(Feature::Bloom);
    }

    /// PRT (S2-RE): the GL preview with its PRT on (`no_prt` off, the
    /// panel's default) against this frame built from the same frame, whose
    /// ambient-PRT parts draw `static_prt_ambient` over the coefficient
    /// stream. Both kit objects bake `PRT Ambient` meshes (the gate prints
    /// how many parts draw it). Controls: the camera turned, and the scene
    /// built with `frame.prt` off.
    #[test]
    fn reach_object_prt_matches_the_gl_preview() {
        gate(Feature::Prt);
    }

    /// The shield impact at half damage (S2-RE; the spartans' shield; the
    /// warthog has none and is reported as not showing it). Controls: the
    /// camera turned, and the shield's stage left out.
    #[test]
    fn reach_object_shield_matches_the_gl_preview() {
        gate(Feature::Shield);
    }

    /// Full camo (`ShotOptions::camo`, `globals`' curves at 1): the camo
    /// passes over the lit object, reading the background behind it. On the
    /// preview's flat background the camo shows only that background, from
    /// any camera: the match runs over the object's outline as well, and the
    /// camera control runs on the object without camo (see `gate`).
    #[test]
    fn reach_object_camo_matches_the_gl_preview() {
        gate(Feature::Camo);
    }

    /// Objects whose area screen effects change the picture at rest, each
    /// with the point its effect sits at (the camera orbits it) and the eye's
    /// distance from it in world units: the m45 corvette's holo globe (its
    /// effect adds noise:
    /// `kit_objects::a_reach_object_whose_screen_effect_adds_noise_reads_the_composite_noise_map`).
    /// Its `area_screen_effect` reaches 2.2 units (`maximum distance`; its
    /// time and angle falloffs are constant 1, its distance falloff runs
    /// over the distance over that), from the scenery's `globe_center`
    /// marker (node `b_holo_globe`, both at the model's origin). At the
    /// preview's own framing (radius 4.18, the eye some ten units out) the
    /// effect reached no camera: the switch round's GL picture changed 0
    /// pixels with it. One unit out it does `[F3-H4RE]`.
    const SCREEN_OBJECTS: [(&str, &str, [f32; 3], f32); 1] =
        [("objects\\levels\\solo\\m45\\m45_corvette_holo_globe\\m45_corvette_holo_globe", "scenery", [0.0; 3], 1.0)];

    /// The moment both sides show. The globe's one screen effect has a delay
    /// of 0 and a lifetime of 1.1 s, and Reach's `is_visible` (the 360's
    /// 0x83033AB0, `Gen3ScreenDefinition::active`'s `strict_delay`) waits
    /// past a delay of 0 too: at its birth (time 0, where the switch rounds
    /// shot it) the effect is not yet on, in the game as in both previews,
    /// so the GL picture changed 0 pixels. Under a 60th of a second its
    /// noise frame stays 1 on our side (`object_screen::noise_frame_at`),
    /// the GL renderer's first composite, which the effects-on shot is.
    const SCREEN_TIME: f32 = 0.01;

    /// The area screen effects (S2-RE, [`ObjectScreen`]): the GL preview with
    /// the object's screen effects against this frame's screen composite
    /// (settings sampled per frame, the noise at the GL preview's first
    /// composite). The GL shot with the effects is shot first, so its noise
    /// is its renderer's first composite. Controls: the camera turned, and
    /// the fixed composite (the effects left out) on our side.
    #[test]
    fn reach_object_screen_effects_match_the_gl_preview() {
        let name = "reach_object_screen_effects_match_the_gl_preview";
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for (model, kind, focus, eye) in SCREEN_OBJECTS {
            use blam_sim::camera::orbiting_camera::PERSPECTIVE_FOV_Y;
            use blam_sim::camera::orbiting_camera::model_center_radius;
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut on = ShotOptions::new(GameId::HaloReach);
            on.no_prt = true;
            on.time = SCREEN_TIME;
            on.dropped = vec!["reach.lights".to_owned(), "reach.cheap_lights".to_owned(), PARTICLES.to_owned()];
            // The eye `eye` units from `focus` (the shot's scale divides the
            // fit's eye distance, as the Halo 4 particle gate frames).
            let probe = shot_frame(&source, &shot, &on);
            let (_, radius) = model_center_radius(&probe.frame.preview);
            let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
            on.scale = Some(fit / eye);
            on.focus = Some(focus);
            eprintln!("NOTE {name} {model}: the eye {eye} units from {focus:?} (scale {:.3})", fit / eye);
            let mut off = on.clone();
            off.dropped.push(GEN3_SCREEN_EFFECTS.to_owned());
            let loaded = shot_frame(&source, &shot, &on);
            let frame = &loaded.frame;
            let noise = frame.preview.gen3.screen_effects.iter().any(|effect| effect.adds_noise());
            eprintln!(
                "NOTE {name} {model}: {} screen effects (noise {noise}), noise map {}",
                frame.preview.gen3.screen_effects.len(),
                frame.preview.reach.screen_noise.is_some()
            );
            let switches = ObjectFeatureSwitches { screen: true, ..ObjectFeatureSwitches::default() };
            let (with, stats, extra) = match ours(&source, gpu, frame, switches, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let Ok((without, _, _)) = ours(&source, gpu, frame, ObjectFeatureSwitches::default(), false) else { continue };
            let (golden_on, golden_off) = (golden_pixels(name, &shot, &on, &with), golden_pixels(name, &shot, &off, &without));
            let (gl_on, gl_off) = (&golden_on, &golden_off);
            let Ok((turned, _, _)) = ours(&source, gpu, frame, switches, true) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(gl_on, &with, background);
            let turned_drawn = drawn_match(gl_on, &turned, background);
            let (changed, off_matched) = feature_match(gl_on, gl_off, &without);
            let (_, on_matched) = feature_match(gl_on, gl_off, &with);
            eprintln!(
                "NOTE {name} {model}: {extra} feature instances; {} draws, {} failed, errors {:?}; drawn match {:.2}%; screen pixels {changed}: on matches {on_matched}, off matches {off_matched}; turned {:.2}%",
                stats.draws,
                stats.pipelines_failed,
                stats.errors,
                100.0 * drawn,
                100.0 * turned_drawn
            );
            if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} draws, {} pipelines failed: {:?}", stats.draws, stats.pipelines_failed, stats.errors));
            }
            if changed < FEATURE_PIXELS {
                eprintln!("NOTE {name} {model}: the GL preview's screen effects change only {changed} pixels: not shown by this object");
                continue;
            }
            gated += 1;
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned_drawn));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{model}: with the fixed composite {off_matched} of the {changed} pixels the effects change still match: the gate cannot see them"));
            }
        }
        if gated == 0 {
            failures.push("no kit object's screen effects show in the GL preview: the gate checks nothing".to_owned());
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// Effect scenery whose systems may draw at [`PARTICLE_TIME`]; each one
    /// whose GL picture the particles change by at least
    /// [`FEATURE_PIXELS`] is gated, the rest reported.
    const PARTICLE_OBJECTS: [&str; 4] = [
        "levels\\dlc\\cex_ff_halo\\fx\\ca_ff_mist",
        "levels\\dlc\\cex_hangemhigh\\fx\\ca_heh_sand",
        "levels\\dlc\\cex_ff_halo\\fx\\blueflame",
        "levels\\dlc\\cex_hangemhigh\\fx\\ca_heh_sand_falling",
    ];
    /// The moment both sides show.
    const PARTICLE_TIME: f32 = 2.0;
    /// How far the eye stands from the focus (`next::effects::gate`'s: inside
    /// every unset LOD's band; a null model's fit puts the eye inside the
    /// emitter).
    const PARTICLE_EYE_DISTANCE: f32 = 8.0;

    /// The object's particle systems ([`ObjectParticles`]) against the GL
    /// preview's sprites, the object as the effects gate frames it (zoomed
    /// out to [`PARTICLE_EYE_DISTANCE`] from two units up). Controls: the
    /// camera turned 0.3 rad must fail; the particles off must match the GL
    /// particles-on picture on under half of the pixels they change there.
    #[test]
    fn reach_object_particles_match_the_gl_preview() {
        use blam_sim::camera::orbiting_camera::PERSPECTIVE_FOV_Y;
        use blam_sim::camera::orbiting_camera::model_center_radius;
        let name = "reach_object_particles_match_the_gl_preview";
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for model in PARTICLE_OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("effect_scenery".to_owned()) };
            let mut on = ShotOptions::new(GameId::HaloReach);
            on.no_prt = true;
            on.time = PARTICLE_TIME;
            let probe = shot_frame(&source, &shot, &on);
            if probe.frame.preview.particles.is_empty() {
                eprintln!("NOTE {name} {model}: the object preview read no particle systems");
                continue;
            }
            let (_, radius) = model_center_radius(&probe.frame.preview);
            let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
            on.scale = Some(fit / PARTICLE_EYE_DISTANCE);
            on.focus = Some([0.0, 0.0, 2.0]);
            let mut off = on.clone();
            off.dropped.push(PARTICLES.to_owned());
            let loaded = shot_frame(&source, &shot, &on);
            let frame = &loaded.frame;
            let switches = ObjectFeatureSwitches { particles: true, ..ObjectFeatureSwitches::default() };
            let (with, stats, extra) = match ours(&source, gpu, frame, switches, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    eprintln!("NOTE {name} {model}: the scene did not build: {why}");
                    continue;
                }
            };
            let Ok((without, _, _)) = ours(&source, gpu, frame, ObjectFeatureSwitches::default(), false) else { continue };
            let (golden_on, golden_off) = (golden_pixels(name, &shot, &on, &with), golden_pixels(name, &shot, &off, &without));
            let (gl_on, gl_off) = (&golden_on, &golden_off);
            let Ok((turned, _, _)) = ours(&source, gpu, frame, switches, true) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(gl_on, &with, background);
            let turned_drawn = drawn_match(gl_on, &turned, background);
            let (changed, off_matched) = feature_match(gl_on, gl_off, &without);
            let (_, on_matched) = feature_match(gl_on, gl_off, &with);
            eprintln!(
                "NOTE {name} {model}: {} systems, {extra} particle instances drawn; {} draws, {} failed, errors {:?}; drawn match {:.2}%; particle pixels {changed}: on matches {on_matched}, off matches {off_matched}; turned {:.2}%",
                frame.preview.particles.len(),
                stats.draws,
                stats.pipelines_failed,
                stats.errors,
                100.0 * drawn,
                100.0 * turned_drawn
            );
            if changed < FEATURE_PIXELS || extra == 0 {
                eprintln!("NOTE {name} {model}: not gated (the GL particles change {changed} pixels, {extra} instances here)");
                continue;
            }
            gated += 1;
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned_drawn));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{model}: with the particles off {off_matched} of the {changed} pixels they change still match: the gate cannot see them"));
            }
        }
        if gated == 0 {
            failures.push("no kit object's particles show in the GL preview: the gate checks nothing".to_owned());
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

// moved from blam-render src/render/views/render_player_view.rs
/// The distortion gate: the human man cannon (`man_cannon_01`), whose
/// attached `man_cannon_01` effect (scale `one`, at its `sfx` marker) runs
/// `fx\particles\distortion\distortion_shimmer` (`specialized_rendering`
/// distortion) over the cannon's pad among smoke, a light beam and spray,
/// so the lean bends textured geometry and other particles. The GL
/// picture keeps the particles; the off control draws them without the
/// distortion.
///
/// Not the Flood ship reactor pylon's shield (`reactor_pylon_shield`, the
/// round-3 case): both of its `shield_active` systems are flagged `don't
/// render system` (0x0180), which the game never submits
/// (`c_particle_system::submit`'s `!get_invisible()`, Ares
/// `effects/particle_system.cpp`), so its distortion bends nothing in the
/// game, in the GL preview or here (switch failures 4: the off control
/// matched 100%). The man cannon was found by a kit sweep: every
/// `.particle` whose `specialized_rendering` is not `none`, the effects
/// naming one, and the objects attaching those.
///
/// Round 5 (switch failures 5): 91.03% matched with the distortion and
/// 91.03% without, so the wgpu distortion changed no pixel past the
/// tolerance while about 9% of the drawn pixels missed the GL. Which side
/// holds the 9% was not settled by reading (nothing was run): the case now
/// counts the distortion systems' corners at the still's moment (the
/// "drawn by the feature" figure; it was the attach-time system count, 1
/// whether or not the shimmer had particles), and the runner prints how
/// many pixels the feature changes in the wgpu picture and the box of the
/// pixels that miss the GL.
///
/// Round 6 (switch failures 6): 36 shimmer corners drawn, and the feature
/// changed 0 pixels. The cause was the particle block's
/// `screen_constants.z` (the pixels a unit spans a unit ahead), read off
/// `projection[1][1]`, which in the object view's matrix
/// (`View::of_orbit`) is the clip offset's share: 0 for this
/// centred shot, so every shimmer fragment leaned by nothing and was
/// clipped. It is now measured through the view's matrix (`effects::shader`,
/// `screen_constants_hold_for_the_object_view`). The "8 without pass" is
/// the design, not a loss: the shimmer has no particle-stage pass and the
/// seven colour systems have no distortion-stage pass (1 + 7).
///
/// Round 7 (switch failures 7): the feature changed 27507 wgpu pixels and
/// matched 93.65% (off 91.03%). Three GL-against-game differences were
/// found by reading `particle_render.hlsl`, `displacement.hlsl` and Ares
/// (F7-DIST), each fixed in the GL preview, ours already being the game's:
/// - the GL read the scene copy nearest and repeating; the game's
///   `draw_full_window_displacement` samples it bilinear and clamped;
/// - the GL cleared its `RG16F` target to 0, so a push kept a precision the
///   game's target, cleared to `0x80 / 0xff`, rounds away (`2^-11` of the
///   frame, about half a pixel here);
/// - the GL mixed the push with the sides' half-screen leans, scaling a
///   turned sprite's cross terms by the frame's aspect;
///   `compute_normalized_distortion` mixes in pixels and only then divides
///   by the frame's width and height.
///
/// The case now also takes the GL picture without the distortion and
/// prints the split (`run_sprite_cases_split`): the base's match, the
/// misses on and off the GL distortion's pixels, and the pushes read off
/// both sides' pictures. Both sides still draw the target at the frame's
/// size where the game draws it at half (`_surface_distortion`'s 2.0
/// divisor): left for its own step.
#[cfg(all(test, target_os = "macos"))]
pub mod render_player_view_gate {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use blam_render::render::views::object_view::features::halo3_object_particles;
    use crate::app::model_preview::tests::engine_d::sprite_gate::Attached;
    use crate::app::model_preview::tests::engine_d::sprite_gate::SpriteCase;
    use crate::app::model_preview::tests::engine_d::sprite_gate::run_sprite_cases_split;
    use crate::app::model_preview::tests::engine_d::sprite_gate::with_particle_stage;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::*;
    // The imports the moved code read through `super::*`.
    #[allow(unused_imports)]
    use std::sync::atomic::AtomicU32;
    #[allow(unused_imports)]
    use std::sync::RwLock;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetRef;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess::PostChainOf as _;
    #[allow(unused_imports)]
    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::camera::orbiting_camera::eye_position;
    use blam_sim::render::render_view::camera_view_frame;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use blam_sim::render::render_view::View;
    use blam_render::effects::effects::EffectsLayer;
    use blam_render::effects::particle_emitter_material::distorts;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_tags::game::GameId;

    fn nothing(_: &ModelGpuFrame) -> Vec<String> {
        Vec::new()
    }

    fn attach(built: &mut blam_render::render::views::object_view::Halo3ObjectScene, frame: &ModelGpuFrame) -> Result<Attached, String> {
        let set = halo3_object_particles(frame).ok_or_else(|| "the object has no particle systems".to_owned())?;
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let layer = Arc::new(EffectsLayer::attach(vec![set], &mut built.scene, &view, Some(TargetRef::Depth)));
        let mut notes = layer.notes.clone();
        notes.push(format!("{:?}; the GL's rule says it distorts: {}", layer.counts, halo3_object_distorts(frame)));
        // The corners the distortion systems draw at the frame's moment,
        // counted at each bake from the frame's camera: the layer's count is
        // of the systems attached, which a system with no particles at the
        // still's time still is.
        let seen = Arc::new(AtomicUsize::new(0));
        let (counted, baked) = (Arc::clone(&seen), Arc::clone(&layer));
        notes.push(format!("{} systems distort", layer.counts.distortions));
        Ok(Attached {
            instances: layer.instances(),
            bake: Box::new(move |frame: &ModelGpuFrame| {
                let eye = eye_position(&frame.camera);
                let view = camera_view_frame(&frame.camera);
                let mut corners = 0;
                for feed in &baked.feeds {
                    corners += feed.with_set(|set| {
                        set.bones.clone_from(&frame.bones);
                        set.advance_to(frame.time, eye);
                        let looks = set.looks();
                        let quads = set.quads(&view);
                        quads.iter().filter(|quad| looks.get(quad.system).is_some_and(|look| distorts(look))).map(|quad| quad.corner_count()).sum::<usize>()
                    });
                }
                seen.store(corners, Ordering::Relaxed);
            }),
            stages: Box::new(|desc: &mut FrameDesc| {
                with_particle_stage(desc);
                add_halo3_distortion(desc);
            }),
            off_stages: Some(Box::new(with_particle_stage)),
            drawn: Box::new(move || counted.load(Ordering::Relaxed)),
            between: None,
            notes,
        })
    }

    /// The golden without the distortion: our picture with the particles
    /// but not the distortion stage, filed as the same shot with
    /// `ShotOptions::skip_distortion_apply` set (the case the GL oracle took
    /// without `apply_distortions`), so it is its own case.
    fn gl_without_the_distortion(shot: &Shot, options: &ShotOptions, without: &[u8]) -> Option<Vec<u8>> {
        let mut unapplied = options.clone();
        unapplied.skip_distortion_apply = true;
        Some(golden_pixels("halo3_object_distortion_off", shot, &unapplied, without))
    }

    #[test]
    fn halo3_object_distortion_matches_the_gl_preview() {
        run_sprite_cases_split(
            "halo3_object_distortion_matches_the_gl_preview",
            GameId::Halo3,
            &[SpriteCase { model: "objects\\gear\\human\\industrial\\man_cannon_01\\man_cannon_01", kind: "scenery", keep: &["particles"], force: nothing, time: 2.0, yaw: 0.6, aim: None }],
            &attach,
            Some(&gl_without_the_distortion),
        );
    }
}

// moved from blam-render src/render/views/object_view_halo2.rs (its tests module: kit_frame, kit_objects_build_one_part_per_pass, gate)
#[cfg(test)]
pub mod object_view_halo2_tests {
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_halo2::*;
    // The imports the moved code read through `super::*`.
    #[allow(unused_imports)]
    use std::sync::{Arc, Mutex, PoisonError};
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo2::kit_library;
    #[allow(unused_imports)]
    use blam_sim::camera::orbiting_camera::eye_position;
    #[allow(unused_imports)]
    use blam_sim::render::render_layers_dx9::Dx9Layer;
    #[allow(unused_imports)]
    use blam_render::render::render::ModelGpuFrame;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialPasses;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshEntry;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetRef;
    #[allow(unused_imports)]
    use blam_render::render::render_plain_object::plain_object_scene;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageKind;
    #[allow(unused_imports)]
    use blam_tags::tag_file_backends::TagSource;

    /// A Halo 2 kit object's frame, as the GL preview's gate shoots it.
    #[cfg(any(target_os = "macos", windows))]
    pub fn kit_frame(source: &blam_tags::tag_file_backends::TagSource, model: &str, kind: &str) -> ModelGpuFrame {
        use crate::app::model_preview::harness::shot::shot_frame;
        let (shot, options) = gate::shot(model, kind);
        shot_frame(source, &shot, &options).frame
    }

    /// The kit's objects build: some parts on every gate object, each part's
    /// material answering its own stage's entry and no other, and the
    /// materials of one preview material and layer in pass order.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn kit_objects_build_one_part_per_pass() {
        use blam_sim::tag_files::test_kits::kit_source;
        use blam_render::render_methods::render_method_submit::VertexKind;
        use blam_tags::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_objects_build_one_part_per_pass: kit skipped (no Halo 2 kit)");
            return;
        };
        for (model, kind) in GATE_OBJECTS {
            let frame = kit_frame(&source, model, kind);
            let built = h2_object_scene(&frame).unwrap();
            let parts = &built.scene.meshes[0].desc.parts;
            eprintln!("NOTE {model}: {} pass materials, {} parts; {:?}", built.materials.len(), parts.len(), built.notes);
            assert!(!parts.is_empty(), "{model}: no part");
            // Every layer the scene may draw on: camo as built, both
            // shields and every sphere light on.
            // Every gel light both ways: masked with its frustum layer, and
            // with its gel layer.
            let gel_lights = (0..built.gel_lights.len()).flat_map(|slot| [H2GelOn { slot, draws: 1, specular: true }, H2GelOn { slot, draws: 1, specular: false }]).collect();
            let screen = built.screen.map(|instance| H2ScreenOn { instance, view: View { size: [64, 64], ..View::default() } });
            let bloom = built.bloom.as_ref().map(|_| H2BloomOn { size: [64, 64], hologram: true });
            let every = H2FrameFeatures {
                camouflaged: built.camouflaged,
                shields: [true; 2],
                point_lights: (0..built.point_lights.len()).map(|slot| (slot, 1)).collect(),
                gel_lights,
                screen,
                bloom,
                sprites: built.sprites.is_some(),
                particles: built.particles.is_some(),
                slots: built.slots.is_some(),
            };
            let desc = h2_object_frame_with(frame.background, built.options, &every);
            for part in parts {
                let material = &built.scene.materials[part.material.0 as usize].passes;
                let answering: Vec<&str> = desc
                    .stages
                    .iter()
                    .filter(|stage| matches!(stage.kind, StageKind::Draw) && material.pass(stage.entry, VertexKind::Rigid).is_some())
                    .map(|stage| stage.name)
                    .collect();
                assert_eq!(answering.len(), 1, "{model}: a part's material answers {answering:?}");
            }
        }
    }

    /// The gate: Halo 2 objects drawn by the GL preview and by this frame from
    /// the same loaded frame and camera, in the plain look (Game Shaders on,
    /// Default Lights off, PRT off, the object's own lights, flares, light
    /// volumes, contrails, liquids, particles and antennas dropped from both,
    /// no bloom, shadow or camo), compared as R-B's Reach gate compares: a
    /// pixel matches when every channel is within one 8-bit step; over the
    /// pixels either picture draws at least [`DRAWN_MATCH`] must match. The
    /// control, which must fail it, is the frame from a camera turned 0.3
    /// radians.
    #[cfg(any(target_os = "macos", windows))]
    pub mod gate {
        #[cfg_attr(not(target_os = "macos"), allow(unused_imports, reason = "used only by the macOS-only tests"))]
        use super::*;
        #[cfg_attr(not(target_os = "macos"), allow(unused_imports, reason = "used only by the macOS-only tests"))]
        use crate::app::model_preview::harness::shot::SHOT_SIZE;
        use crate::app::model_preview::harness::shot::Shot;
        use crate::app::model_preview::harness::shot::ShotOptions;
        use blam_tags::game::GameId;

        /// The gate's shot of `model` and its options.
        pub fn shot(model: &str, kind: &str) -> (Shot, ShotOptions) {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: false, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::Halo2);
            options.no_prt = true;
            options.dropped = ["h2.flares", "h2.point_lights", "h2.gel_lights", "h2.light_volumes", "h2.contrails", "h2.liquids", "particles", "antennas"]
                .map(str::to_owned)
                .to_vec();
            (shot, options)
        }

        #[cfg(target_os = "macos")]
        mod shoot {
            use super::*;
            use blam_sim::tag_files::test_kits::kit_source;
            use crate::app::model_preview::harness::shot::shot_frame;
            use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
            use blam_render::cache::Budget;
            use blam_render::cache::ResourceCaches;
            use blam_sim::render::render_view::View;
            use blam_render::rasterizer::rasterizer::Gpu;
            use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
            use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
            use blam_render::harness::device;
            use blam_render::harness::gates::compare;
            use blam_render::harness::shot::shoot_into;
            use blam_render::render::views::render_player_view_halo2::H2Bloom;
            use blam_render::render::views::render_player_view_halo2::RESOLVED_TARGET;
            use blam_render::render::views::render_player_view_halo2::bloom_size;
            use blam_render::render::views::render_player_view_halo2::blur_kernels;
            use blam_render::render::views::render_player_view_halo2::entries;
            use blam_render::render::screen_postprocess_halo2::BLOOM_PASSES;
            use blam_shade::dxbc::Role;
            use blam_render::render::render_plain_object::grid_stage;
            use blam_render::render::render_plain_object::plain_object_scene;
            use blam_render::render::render::FrameStats;
            use blam_render::render::render::run_frame;

            const DRAWN_MATCH: f64 = 0.98;
            const TOLERANCE: f32 = 1.5 / 255.0;

            fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, built: &H2ObjectScene, view: &View) -> (Vec<u8>, FrameStats) {
                draw_in(gpu, caches, desc, &built.scene, &built.visible(), view)
            }

            fn draw_in(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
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

            /// The scene's materials past its pass materials (the screen
            /// quad's), for a scene rebuilt from its parts.
            fn extra_entries(built: &H2ObjectScene) -> impl Iterator<Item = MaterialEntry> + '_ {
                built.scene.materials[built.materials.len()..].iter().map(|entry| MaterialEntry { passes: entry.passes.clone() })
            }

            /// The scene's meshes past the model's (the screen quad).
            fn rest_meshes(built: &H2ObjectScene) -> impl Iterator<Item = MeshEntry> + '_ {
                built.scene.meshes[1..].iter().map(|mesh| MeshEntry { desc: mesh.desc.clone() })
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

            /// Mean ours − GL per channel, in steps, over every pixel either
            /// picture draws (not only the misses, whose mean is at least a
            /// step by selection).
            fn mean_difference(gl: &[u8], ours: &[u8], background: [u8; 3]) -> [f64; 3] {
                let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
                let (mut count, mut sum) = (0usize, [0i64; 3]);
                for (a, b) in gl.as_chunks::<4>().0.iter().zip(ours.as_chunks::<4>().0.iter()) {
                    if drawn(a) || drawn(b) {
                        count += 1;
                        for (c, total) in sum.iter_mut().enumerate() {
                            *total += i64::from(b[c]) - i64::from(a[c]);
                        }
                    }
                }
                sum.map(|total| total as f64 / count.max(1) as f64)
            }

            /// The same frame with the maps' generated chains breaking exact
            /// half ties down and to even (the GL driver's
            /// `glGenerateMipmap` breaks them its own way; ours round up):
            /// if the bias is the chain's, its mean moves with the rule.
            #[allow(clippy::too_many_arguments)]
            fn ties(model: &str, built: &H2ObjectScene, gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, view: &View, gl: &[u8], ours: &[u8], background: [u8; 3]) {
                use blam_render::render_methods::render_method_submit_halo2::MipTies;
                let (union, matched) = drawn_match(gl, ours, background);
                eprintln!(
                    "NOTE {model}: mip ties Up (drawn): {:.2}% match, mean ours−GL over drawn {:.3?} steps",
                    100.0 * matched as f64 / union.max(1) as f64,
                    mean_difference(gl, ours, background)
                );
                for rule in [MipTies::Down, MipTies::Even] {
                    let scene = Scene {
                        meshes: built.scene.meshes.iter().map(|mesh| MeshEntry { desc: mesh.desc.clone() }).collect(),
                        instances: built.scene.instances.clone(),
                        objects: Vec::new(),
                        materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: Arc::new(material.retied(rule)) as Arc<dyn MaterialPasses> }).chain(extra_entries(built)).collect(),
                        constants: Default::default(),
                        bounds: built.scene.bounds,
                        moving: Default::default(),
                    };
                    let (retied, _) = draw_in(gpu, caches, desc, &scene, &built.visible(), view);
                    let (union, matched) = drawn_match(gl, &retied, background);
                    eprintln!(
                        "NOTE {model}: mip ties {rule:?}: {:.2}% match, mean ours−GL over drawn {:.3?} steps",
                        100.0 * matched as f64 / union.max(1) as f64,
                        mean_difference(gl, &retied, background)
                    );
                }
            }

            /// Where the misses are (LV-2, as B-5 broke Halo 3's down): the
            /// pixels only the GL picture draws, only ours draws, and both draw
            /// but differ; then per preview material, the differing pixels that
            /// leaving that material's parts out changes (its shader and the
            /// layers of its passes), largest first.
            #[allow(clippy::too_many_arguments)]
            fn breakdown(model: &str, built: &H2ObjectScene, frame: &ModelGpuFrame, gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, view: &View, gl: &[u8], ours: &[u8], background: [u8; 3]) {
                let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
                let tolerance = (TOLERANCE * 255.0).floor() as u8;
                let differs = |at: usize| gl[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).any(|(x, y)| x.abs_diff(*y) > tolerance);
                let (mut gl_only, mut ours_only, mut both) = (0usize, 0usize, 0usize);
                for at in 0..ours.len() / 4 {
                    if !differs(at) {
                        continue;
                    }
                    match (drawn(&gl[at * 4..at * 4 + 4]), drawn(&ours[at * 4..at * 4 + 4])) {
                        (true, false) => gl_only += 1,
                        (false, true) => ours_only += 1,
                        _ => both += 1,
                    }
                }
                eprintln!("NOTE {model}: misses: {gl_only} only the GL preview draws, {ours_only} only ours draws, {both} both draw and differ");
                let mut owners: Vec<usize> = built.materials.iter().map(|(owner, _)| *owner).collect();
                owners.sort_unstable();
                owners.dedup();
                let mut counted = vec![false; ours.len() / 4];
                let mut lines = Vec::new();
                for owner in owners {
                    let desc_mesh = &built.scene.meshes[0].desc;
                    let parts = desc_mesh
                        .parts
                        .iter()
                        .filter(|part| built.materials.get(part.material.0 as usize).is_none_or(|(o, _)| *o != owner))
                        .cloned()
                        .collect();
                    let scene = Scene {
                        meshes: std::iter::once(MeshEntry { desc: MeshDesc { parts, ..desc_mesh.clone() } }).chain(rest_meshes(built)).collect(),
                        instances: built.scene.instances.clone(),
                        objects: Vec::new(),
                        materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() as Arc<dyn MaterialPasses> }).chain(extra_entries(built)).collect(),
                        constants: Default::default(),
                        bounds: built.scene.bounds,
                        moving: Default::default(),
                    };
                    let (missing, _) = draw_in(gpu, caches, desc, &scene, &built.visible(), view);
                    let mut owned = 0;
                    for (at, seen) in counted.iter_mut().enumerate() {
                        if !*seen && ours[at * 4..at * 4 + 4] != missing[at * 4..at * 4 + 4] {
                            *seen = true;
                            owned += usize::from(differs(at));
                        }
                    }
                    if owned > 0 {
                        let path = frame.preview.materials.get(owner).map_or("?", |known| known.shader_path.as_str());
                        let entries: Vec<&str> = built.materials.iter().filter(|(o, _)| *o == owner).map(|(_, m)| m.entry().0).collect();
                        lines.push((owned, format!("{path} {entries:?}")));
                    }
                }
                lines.sort_by_key(|a| std::cmp::Reverse(a.0));
                for (owned, line) in lines.iter().take(12) {
                    eprintln!("NOTE {model}:   {owned} differing pixels: {line}");
                }
                // Per pass, not exclusive (a texaccum pass touches every pixel
                // its material's later layers read): the differing pixels the
                // pass changes, and over them the mean of ours − GL per channel
                // (darker or brighter, and in which hue), with the pass's layer,
                // stage and blend.
                let desc_mesh = &built.scene.meshes[0].desc;
                let mut passes = Vec::new();
                for (index, (owner, material)) in built.materials.iter().enumerate() {
                    let parts = desc_mesh.parts.iter().filter(|part| part.material.0 as usize != index).cloned().collect();
                    let scene = Scene {
                        meshes: std::iter::once(MeshEntry { desc: MeshDesc { parts, ..desc_mesh.clone() } }).chain(rest_meshes(built)).collect(),
                        instances: built.scene.instances.clone(),
                        objects: Vec::new(),
                        materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() as Arc<dyn MaterialPasses> }).chain(extra_entries(built)).collect(),
                        constants: Default::default(),
                        bounds: built.scene.bounds,
                        moving: Default::default(),
                    };
                    let (missing, _) = draw_in(gpu, caches, desc, &scene, &built.visible(), view);
                    let (mut touched, mut wrong, mut sum) = (0usize, 0usize, [0i64; 3]);
                    for at in 0..ours.len() / 4 {
                        if ours[at * 4..at * 4 + 4] == missing[at * 4..at * 4 + 4] {
                            continue;
                        }
                        touched += 1;
                        if differs(at) {
                            wrong += 1;
                            for (c, total) in sum.iter_mut().enumerate() {
                                *total += i64::from(ours[at * 4 + c]) - i64::from(gl[at * 4 + c]);
                            }
                        }
                    }
                    if wrong > 0 {
                        let mean = sum.map(|total| total as f64 / wrong as f64);
                        let path = frame.preview.materials.get(*owner).map_or("?", |known| known.shader_path.as_str());
                        passes.push((wrong, format!("{path} {} {}: touches {touched}, mean ours−GL {mean:.1?}", material.entry().0, material.describe())));
                    }
                }
                passes.sort_by_key(|a| std::cmp::Reverse(a.0));
                for (wrong, line) in passes.iter().take(16) {
                    eprintln!("NOTE {model}:   pass: {wrong} differing: {line}");
                }
            }

            #[test]
            fn halo2_objects_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_objects_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_objects_match_the_gl_preview") else {
                    return;
                };
                let mut failures = Vec::new();
                for (model, kind) in GATE_OBJECTS {
                    let (shot, options) = shot(model, kind);
                    let loaded = shot_frame(&source, &shot, &options);
                    let frame = &loaded.frame;
                    let built = match h2_object_scene(frame) {
                        Ok(built) => built,
                        Err(why) => {
                            failures.push(format!("{model}: the scene did not build: {why}"));
                            continue;
                        }
                    };
                    for note in &built.notes {
                        eprintln!("NOTE {model}: {note}");
                    }
                    eprintln!("NOTE {model}: {} pass materials, {} parts", built.materials.len(), built.scene.meshes[0].desc.parts.len());
                    built.bake(frame, SHOT_SIZE);
                    let view = View::of_orbit(&frame.camera, SHOT_SIZE);
                    let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
                    let desc = built.frame_desc(frame);
                    let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
                    let gl = golden_pixels("halo2_objects", &shot, &options, &ours);
                    eprintln!(
                        "NOTE {model}: {} draws, {} waiting, {} failed, {} layout mismatches, {} missing textures, {} frame textures, errors {:?}",
                        stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.layout_mismatches, stats.missing_textures, stats.frame_textures, stats.errors
                    );
                    let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
                    let whole = compare(&gl, &ours, TOLERANCE);
                    let (union, matched) = drawn_match(&gl, &ours, background);
                    let drawn = matched as f64 / union.max(1) as f64;
                    eprintln!(
                        "NOTE {model}: {} of {} pixels within {TOLERANCE}, largest {:.4}; drawn: {matched} of {union} ({:.2}%)",
                        whole.pixels - whole.differing,
                        whole.pixels,
                        whole.max,
                        100.0 * drawn
                    );
                    if drawn < DRAWN_MATCH {
                        ties(model, &built, gpu, &mut caches, &desc, &view, &gl, &ours, background);
                        breakdown(model, &built, frame, gpu, &mut caches, &desc, &view, &gl, &ours, background);
                    }
                    let mut turned = frame.clone();
                    turned.camera.yaw += 0.3;
                    built.bake(&turned, SHOT_SIZE);
                    let (control, _) = draw_scene(gpu, &mut caches, &desc, &built, &View::of_orbit(&turned.camera, SHOT_SIZE));
                    let (control_union, control_matched) = drawn_match(&gl, &control, background);
                    let control_drawn = control_matched as f64 / control_union.max(1) as f64;
                    eprintln!("NOTE {model}: control (turned 0.3 rad) drawn match {:.2}%", 100.0 * control_drawn);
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

            /// A feature's shot (SW-H2): the shot and the gate's options
            /// changed by `set` (which name its golden), the frame they
            /// load, and the scene built from that frame.
            struct FeatureShot {
                shot: Shot,
                options: ShotOptions,
                frame: ModelGpuFrame,
                built: H2ObjectScene,
            }

            fn feature_shot(source: &blam_tags::tag_file_backends::TagSource, model: &str, kind: &str, set: &dyn Fn(&mut ShotOptions)) -> Result<FeatureShot, String> {
                let (shot, mut options) = shot(model, kind);
                set(&mut options);
                let frame = shot_frame(source, &shot, &options).frame;
                let built = h2_object_scene_with(&frame, Some(source)).map_err(|why| format!("{model}: the scene did not build: {why}"))?;
                for note in &built.notes {
                    eprintln!("NOTE {model}: {note}");
                }
                Ok(FeatureShot { shot, options, frame, built })
            }

            /// What a feature's control draws: another scene and the frame
            /// it draws, or the shot's scene through a frame without the
            /// feature.
            enum Off {
                Scene(Box<H2ObjectScene>, Box<ModelGpuFrame>),
                Desc(Box<FrameDesc>),
            }

            /// The fewest pixels a feature must change for its gate to
            /// judge it: fewer, and the gate would agree with anything.
            const MIN_FEATURE_PIXELS: usize = 200;

            /// What a gate says when it has nothing to judge (too few
            /// pixels changed, or nothing drawn): the callers that sweep
            /// candidates skip such a one, said.
            const CANNOT_SEE: &str = "the gate cannot see it";

            /// `desc` drawn over the ground grid when `frame` shows it (SF-H2CE):
            /// the GL preview lays the grid first, depth tested and written
            /// (`renderer/core.rs`), so the frame copy the camo refracts holds
            /// it. Here the plain scene's grid (SW-2's `grid_stage`, gated
            /// against the GL grid by the plain object gate) is merged into
            /// the scene and drawn right after the clear (before the slots'
            /// own draw, as GL); without the grid, [`draw_scene`]. The plain
            /// scene is built with no batches (F3-H2CE): its model would
            /// answer the slots' stage, which draws the scene's own.
            fn draw_feature(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, built: &H2ObjectScene, frame: &ModelGpuFrame, view: &View) -> (Vec<u8>, FrameStats) {
                if !frame.show_grid {
                    return draw_scene(gpu, caches, desc, built, view);
                }
                let mut grid_only = frame.clone();
                grid_only.visible_batches.clear();
                grid_only.overlay_batches.clear();
                grid_only.highlight.clear();
                let plain = plain_object_scene(&grid_only);
                plain.bake(frame);
                let mut scene = Scene {
                    meshes: built.scene.meshes.iter().map(|mesh| MeshEntry { desc: mesh.desc.clone() }).collect(),
                    instances: built.scene.instances.clone(),
                    objects: Vec::new(),
                    materials: built.scene.materials.iter().map(|entry| MaterialEntry { passes: Arc::clone(&entry.passes) }).collect(),
                    constants: Default::default(),
                    bounds: built.scene.bounds,
                    moving: Default::default(),
                };
                let mut visible = built.visible();
                plain.merge_into(&mut scene, &mut visible);
                let mut gridded = desc.clone();
                let at = gridded.stages.iter().position(|stage| stage.name == "clear").map_or(0, |at| at + 1);
                gridded.stages.insert(at, grid_stage());
                draw_in(gpu, caches, &gridded, &scene, &visible, view)
            }

            /// The share of `pixels` where `ours` is within the tolerance
            /// of `gl`.
            fn match_over(gl: &[u8], ours: &[u8], pixels: &[usize]) -> f64 {
                let within = |at: usize| gl[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE);
                pixels.iter().filter(|&&at| within(at)).count() as f64 / pixels.len().max(1) as f64
            }

            /// A feature's gate (SW-H2), the object gate's bar on the
            /// shot's picture: at least [`DRAWN_MATCH`] of the pixels either
            /// picture draws match the GL preview's; then over the pixels
            /// the feature changes (ours against the control drawn `off`,
            /// at least [`MIN_FEATURE_PIXELS`]) ours must match at least as
            /// well and the control must not, nor the picture from a camera
            /// turned 0.3 radians. Returns what failed.
            fn gate_feature(gpu: &Gpu, name: &str, shot: &FeatureShot, off: Off) -> Vec<String> {
                let mut failures = Vec::new();
                let FeatureShot { shot: look, options, frame, built } = shot;
                let view = View::of_orbit(&frame.camera, SHOT_SIZE);
                let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
                built.bake(frame, SHOT_SIZE);
                let desc = built.frame_desc_sized(frame, SHOT_SIZE);
                if let Some(why) = built.bloom_error() {
                    failures.push(format!("{name}: the bloom's values: {why}"));
                }
                let (ours, stats) = draw_feature(gpu, &mut caches, &desc, built, frame, &view);
                let gl = &golden_pixels("halo2_features", look, options, &ours);
                eprintln!(
                    "NOTE {name}: {} pass materials, {} parts, {} stages; {} draws, {} waiting, {} failed, {} layout mismatches, {} missing textures, errors {:?}",
                    built.materials.len(),
                    built.scene.meshes[0].desc.parts.len(),
                    desc.stages.len(),
                    stats.draws,
                    stats.draws_waiting,
                    stats.pipelines_failed,
                    stats.layout_mismatches,
                    stats.missing_textures,
                    stats.errors
                );
                let (without, _) = match off {
                    Off::Scene(scene, off_frame) => {
                        scene.bake(&off_frame, SHOT_SIZE);
                        let off_desc = scene.frame_desc_sized(&off_frame, SHOT_SIZE);
                        draw_feature(gpu, &mut caches, &off_desc, &scene, &off_frame, &View::of_orbit(&off_frame.camera, SHOT_SIZE))
                    }
                    Off::Desc(off_desc) => draw_feature(gpu, &mut caches, &off_desc, built, frame, &view),
                };
                let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
                let (union, matched) = drawn_match(gl, &ours, background);
                let drawn = matched as f64 / union.max(1) as f64;
                let tolerance = (TOLERANCE * 255.0).floor() as u8;
                let feature: Vec<usize> = (0..ours.len() / 4)
                    .filter(|&at| ours[at * 4..at * 4 + 4].iter().zip(&without[at * 4..at * 4 + 4]).any(|(x, y)| x.abs_diff(*y) > tolerance))
                    .collect();
                let (on_match, off_match) = (match_over(gl, &ours, &feature), match_over(gl, &without, &feature));
                let mut turned = frame.clone();
                turned.camera.yaw += 0.3;
                built.bake(&turned, SHOT_SIZE);
                let (control, _) = draw_feature(gpu, &mut caches, &built.frame_desc_sized(&turned, SHOT_SIZE), built, &turned, &View::of_orbit(&turned.camera, SHOT_SIZE));
                built.bake(frame, SHOT_SIZE);
                let (control_union, control_matched) = drawn_match(gl, &control, background);
                let control_drawn = control_matched as f64 / control_union.max(1) as f64;
                eprintln!(
                    "NOTE {name}: drawn {matched} of {union} ({:.2}%); the feature changes {} pixels: ours {:.2}%, without it {:.2}%; turned control {:.2}%",
                    100.0 * drawn,
                    feature.len(),
                    100.0 * on_match,
                    100.0 * off_match,
                    100.0 * control_drawn
                );
                if stats.draws == 0 {
                    failures.push(format!("{name}: the wgpu picture drew nothing"));
                    return failures;
                }
                if union == 0 {
                    // Both pictures are the bare background: a share of
                    // nothing judges nothing (SF-H2CE: camo over a plain
                    // clear refracts the clear, and reads 0 of 0).
                    failures.push(format!("{name}: neither picture draws anything: {CANNOT_SEE}"));
                    return failures;
                }
                if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                    failures.push(format!("{name}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
                }
                if drawn < DRAWN_MATCH {
                    failures.push(format!("{name}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
                    if !frame.show_grid {
                        // Where the misses are, for the next round (the
                        // object gate's own breakdown).
                        ties(name, built, gpu, &mut caches, &desc, &view, gl, &ours, background);
                        breakdown(name, built, frame, gpu, &mut caches, &desc, &view, gl, &ours, background);
                    }
                }
                if feature.len() < MIN_FEATURE_PIXELS {
                    failures.push(format!("{name}: the feature changes only {} pixels, under {MIN_FEATURE_PIXELS}: {CANNOT_SEE}", feature.len()));
                } else {
                    if on_match < DRAWN_MATCH {
                        failures.push(format!("{name}: {:.2}% of the pixels the feature changes match, under {:.0}%", 100.0 * on_match, 100.0 * DRAWN_MATCH));
                    }
                    if off_match >= DRAWN_MATCH {
                        failures.push(format!("{name}: without the feature {:.2}% of its pixels match: the gate cannot tell it", 100.0 * off_match));
                    }
                }
                if control_drawn >= DRAWN_MATCH {
                    failures.push(format!("{name}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control_drawn));
                }
                failures
            }

            /// Active Camo (SW-H2) on the masterchief against the GL
            /// preview's camo branch, over the ground grid (SF-H2CE): Halo 2's
            /// camo only refracts the frame copy, so over the plain clear
            /// both pictures are the bare background (0 of 0 drawn, a gate
            /// that sees nothing); the grid gives the copy lines to bend.
            /// The feature's control: the same frame with camo off, built
            /// again; the turned camera turns the grid too.
            #[test]
            fn halo2_active_camo_matches_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_active_camo_matches_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_active_camo_matches_the_gl_preview") else {
                    return;
                };
                let (model, kind) = GATE_OBJECTS[0];
                let shot = feature_shot(&source, model, kind, &|options| {
                    options.camo = true;
                    options.grid = true;
                })
                .unwrap();
                assert!(shot.frame.show_grid, "{model}: the shot's frame shows no grid: the camo would refract a plain clear");
                assert!(shot.built.camouflaged, "{model}: no material is ready for camo: the gate would see nothing");
                let mut plain = shot.frame.clone();
                plain.active_camo = false;
                let off = h2_object_scene(&plain).unwrap();
                let failures = gate_feature(gpu, &format!("{model} camo"), &shot, Off::Scene(Box::new(off), Box::new(plain)));
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// The shield layers (SW-H2) on the masterchief, both values set
            /// above nothing, against the GL preview's `H2Game::shields`.
            /// The feature's control: the same scene without the shield
            /// stages.
            #[test]
            fn halo2_shields_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_shields_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_shields_match_the_gl_preview") else {
                    return;
                };
                let (model, kind) = GATE_OBJECTS[0];
                let set = |options: &mut ShotOptions| options.functions = SHIELD_LAYERS.iter().map(|(_, _, name)| ((*name).to_owned(), 1.0)).collect();
                let shot = feature_shot(&source, model, kind, &set).unwrap();
                let features = shot.built.features_sized(&shot.frame, SHOT_SIZE);
                let shield_parts = shot.built.scene.meshes[0]
                    .desc
                    .parts
                    .iter()
                    .filter(|part| SHIELD_LAYERS.iter().any(|(_, entry, _)| shot.built.materials[part.material.0 as usize].1.entry() == *entry))
                    .count();
                eprintln!("NOTE {model}: shields on {:?}, {shield_parts} shield parts", features.shields);
                assert!(features.shields.iter().any(|on| *on), "{model}: no shield value above nothing: {:?}", shot.frame.function_values);
                let off = h2_object_frame_with(shot.frame.background, shot.built.options, &H2FrameFeatures { shields: [false; 2], ..features });
                let failures = gate_feature(gpu, &format!("{model} shields"), &shot, Off::Desc(Box::new(off)));
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects with a `light` attachment (cortana's, the
            /// grenades', the assault bomb's, the elevator's emergency
            /// light): the sphere lights' gate gates every one with a light
            /// on.
            const LIGHT_OBJECTS: [(&str, &str); 5] = [
                ("objects\\characters\\cortana\\cortana", "biped"),
                ("objects\\weapons\\grenade\\plasma_grenade\\plasma_grenade", "equipment"),
                ("objects\\weapons\\grenade\\frag_grenade\\frag_grenade", "equipment"),
                ("objects\\weapons\\multiplayer\\assault_bomb\\assault_bomb", "weapon"),
                ("objects\\cinematics\\human\\ss_elevator\\emergency", "scenery"),
            ];

            /// The object's own sphere lights (SW-H2) against the GL
            /// preview's `draw_h2_point_lights`, on every [`LIGHT_OBJECTS`]
            /// object with one on (none gated is a failure: the gate would
            /// see nothing). The feature's control: the same scene without
            /// the light stages. A candidate whose light changes too few
            /// pixels to judge (SF-H2CE: cortana's materials take no object
            /// light layer; the elevator's emergency light is a marker with
            /// no model, so nothing draws) is said and not gated, its other
            /// failures (the whole picture against the GL preview's, lit)
            /// kept.
            #[test]
            fn halo2_object_sphere_lights_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_object_sphere_lights_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_object_sphere_lights_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, mut gated) = (Vec::new(), 0);
                for (model, kind) in LIGHT_OBJECTS {
                    let shot = match feature_shot(&source, model, kind, &|options| options.dropped.retain(|path| *path != "h2.point_lights")) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    let features = shot.built.features_sized(&shot.frame, SHOT_SIZE);
                    eprintln!("NOTE {model}: {} sphere lights, on {:?}", shot.frame.preview.h2.point_lights.len(), features.point_lights);
                    if features.point_lights.is_empty() {
                        continue;
                    }
                    let off = h2_object_frame_with(shot.frame.background, shot.built.options, &H2FrameFeatures { point_lights: Vec::new(), ..features });
                    let found = gate_feature(gpu, &format!("{model} sphere lights"), &shot, Off::Desc(Box::new(off)));
                    if found.iter().any(|why| why.contains(CANNOT_SEE)) {
                        eprintln!("NOTE {model}: its lit light changes too few pixels to judge: not gated");
                        failures.extend(found.into_iter().filter(|why| !why.contains(CANNOT_SEE)));
                        continue;
                    }
                    gated += 1;
                    failures.extend(found);
                }
                eprintln!("NOTE sphere lights: {gated} of {} objects gated", LIGHT_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object has a sphere light on: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects the PRT gate looks through for a model with PRT
            /// info, gating the first two. SF-H2CE: none of the kit's
            /// `objects\` render models has a `PRT info` element (the last
            /// round's eight read "no PRT"); these are render models under
            /// `scenarios\objects\` that do (`blam-tag-shell find` of
            /// `PRT info[0]/SH Order` over the kit's tags), with their object
            /// tags beside them.
            const PRT_OBJECTS: [(&str, &str); 6] = [
                ("scenarios\\objects\\multi\\zanzibar\\big_wheel\\big_wheel", "machine"),
                ("scenarios\\objects\\multi\\containment\\base_gate\\base_gate", "machine"),
                ("scenarios\\objects\\covenant\\military\\scarab\\scarab_rear_gun\\scarab_rear_gun", "vehicle"),
                ("scenarios\\objects\\multi\\zanzibar\\flywheel\\flywheel", "machine"),
                ("scenarios\\objects\\solo\\deltatemple\\bridge\\bridge", "machine"),
                ("scenarios\\objects\\multi\\triplicate\\ze_train\\ze_train", "machine"),
            ];

            /// PRT (SW-H2) against the GL preview's `sh prt` layer, on the
            /// first two [`PRT_OBJECTS`] whose model has PRT parts (none is a
            /// failure). The feature's control: the same frame with PRT off,
            /// built again.
            #[test]
            fn halo2_prt_matches_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_prt_matches_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_prt_matches_the_gl_preview") else {
                    return;
                };
                let prt_entry = layer_entry(Dx9Layer::Prt, None).expect("PRT has an entry");
                let (mut failures, mut gated) = (Vec::new(), 0);
                for (model, kind) in PRT_OBJECTS {
                    if gated == 2 {
                        break;
                    }
                    let with_prt = |options: &mut ShotOptions| options.no_prt = false;
                    // Look before shooting: most models have no PRT.
                    let (look, mut options) = shot(model, kind);
                    with_prt(&mut options);
                    if !H2FrameOptions::of(&shot_frame(&source, &look, &options).frame).prt {
                        eprintln!("NOTE {model}: no PRT");
                        continue;
                    }
                    let shot = match feature_shot(&source, model, kind, &with_prt) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    let parts = shot.built.scene.meshes[0].desc.parts.iter().filter(|part| shot.built.materials[part.material.0 as usize].1.entry() == prt_entry).count();
                    eprintln!("NOTE {model}: {parts} PRT parts, {} streams", shot.built.scene.meshes[0].desc.streams.len());
                    if parts == 0 {
                        continue;
                    }
                    gated += 1;
                    let mut plain = shot.frame.clone();
                    plain.prt = false;
                    let off = match h2_object_scene(&plain) {
                        Ok(off) => off,
                        Err(why) => {
                            failures.push(format!("{model}: the PRT-off scene did not build: {why}"));
                            continue;
                        }
                    };
                    failures.extend(gate_feature(gpu, &format!("{model} prt"), &shot, Off::Scene(Box::new(off), Box::new(plain))));
                }
                if gated == 0 {
                    failures.push("no candidate object draws PRT: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Self Shadow (SW-H2b) on the masterchief and the warthog
            /// against the GL preview's `draw_dx9_shadow` (no default
            /// lights: the lightmap and PRT layers relit under the shadowed
            /// light where the mask marked). The feature's control: the same
            /// frame with Self Shadow off, built again.
            #[test]
            fn halo2_self_shadow_matches_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_self_shadow_matches_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_self_shadow_matches_the_gl_preview") else {
                    return;
                };
                let mut failures = Vec::new();
                for (model, kind) in GATE_OBJECTS {
                    let shot = match feature_shot(&source, model, kind, &|options| options.shadow = true) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    if !shot.built.options.self_shadow {
                        failures.push(format!("{model}: the shot's frame has Self Shadow off: the gate would see nothing"));
                        continue;
                    }
                    let parts = shot.built.scene.meshes[0].desc.parts.iter().filter(|part| shot.built.materials[part.material.0 as usize].1.entry() == SHADOW_MASK).count();
                    eprintln!("NOTE {model}: {parts} shadow mask parts");
                    let mut plain = shot.frame.clone();
                    plain.self_shadow = false;
                    let off = match h2_object_scene_with(&plain, Some(&source)) {
                        Ok(off) => off,
                        Err(why) => {
                            failures.push(format!("{model}: the shadowless scene did not build: {why}"));
                            continue;
                        }
                    };
                    failures.extend(gate_feature(gpu, &format!("{model} self shadow"), &shot, Off::Scene(Box::new(off), Box::new(plain))));
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects with a gel light (`warthog_headlights`,
            /// `scorpion_headlight`, `mongoose_headlights`: the kit's
            /// object lights with a gel map).
            const GEL_OBJECTS: [(&str, &str); 3] = [
                ("objects\\vehicles\\warthog\\warthog", "vehicle"),
                ("objects\\vehicles\\scorpion\\scorpion", "vehicle"),
                ("objects\\vehicles\\mongoose\\mongoose", "vehicle"),
            ];

            /// The object's gel lights (SW-H2b) against the GL preview's
            /// `draw_h2_gel_lights`, on every [`GEL_OBJECTS`] object with one
            /// on (none on is a failure: the gate would see nothing). The
            /// headlights are out at rest (SF-H2CE: the last round read
            /// `on []` on all three: each light's `primary scale` reads 0
            /// with no input), so each shot forces its gel lights' scale
            /// functions to 1 (`ShotOptions::forced`, over what the
            /// functions make, in both pictures). The feature's control: the
            /// same scene without the gel stages.
            #[test]
            fn halo2_gel_lights_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_gel_lights_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_gel_lights_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, mut gated) = (Vec::new(), 0);
                for (model, kind) in GEL_OBJECTS {
                    // Look first: the functions that scale its gel lights.
                    let (look, mut looking) = shot(model, kind);
                    looking.dropped.retain(|path| *path != "h2.gel_lights");
                    let probe = shot_frame(&source, &look, &looking).frame;
                    let mut scales: Vec<String> = probe.preview.h2.gel_lights.iter().map(|gel| gel.scale_name().to_owned()).filter(|name| !name.is_empty()).collect();
                    scales.dedup();
                    eprintln!("NOTE {model}: gel lights scaled by {scales:?}");
                    let set = |options: &mut ShotOptions| {
                        options.dropped.retain(|path| *path != "h2.gel_lights");
                        options.forced = scales.iter().map(|name| (name.clone(), 1.0)).collect();
                    };
                    let shot = match feature_shot(&source, model, kind, &set) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    let features = shot.built.features_sized(&shot.frame, SHOT_SIZE);
                    eprintln!("NOTE {model}: {} gel lights, on {:?}", shot.frame.preview.h2.gel_lights.len(), features.gel_lights);
                    if features.gel_lights.is_empty() {
                        continue;
                    }
                    gated += 1;
                    let off = h2_object_frame_with(shot.frame.background, shot.built.options, &H2FrameFeatures { gel_lights: Vec::new(), ..features });
                    failures.extend(gate_feature(gpu, &format!("{model} gel lights"), &shot, Off::Desc(Box::new(off))));
                }
                eprintln!("NOTE gel lights: {gated} of {} objects gated", GEL_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object has a gel light on: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// One RGBA8 target of the CPU reference of the game's bloom
            /// chain (SF-H2CE), its texels in [0, 1].
            struct BloomPlane {
                size: [usize; 2],
                texels: Vec<[f32; 4]>,
                /// The bilinear weights in 1/256 steps (SW-H2CE): D3D's
                /// least sub-texel precision, which GPUs' filters keep;
                /// else exact.
                stepped: bool,
            }

            /// How the reference stores a value into an RGBA8 step: to the
            /// nearest (the chain itself), or always down or always up
            /// (F3-H2CE: every pass of the chain is non-decreasing in what
            /// it reads, so the chain stored down everywhere and up
            /// everywhere bounds the chain under any rounding of its
            /// stores).
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            enum Store {
                Nearest,
                Down,
                Up,
            }

            impl Store {
                /// `value` clamped and stored to a step (a value already on
                /// a step stays there under all three).
                fn apply(self, value: f32) -> f32 {
                    let scaled = value.clamp(0.0, 1.0) * 255.0;
                    let step = match self {
                        Self::Nearest => scaled.round(),
                        Self::Down => (scaled + 1e-3).floor(),
                        Self::Up => (scaled - 1e-3).ceil(),
                    };
                    step / 255.0
                }
            }

            impl BloomPlane {
                fn from_rgba8(bytes: &[u8], size: [u32; 2], stepped: bool) -> Self {
                    let texels = bytes.as_chunks::<4>().0.iter().map(|pixel| pixel.map(|channel| f32::from(channel) / 255.0)).collect();
                    Self { size: [size[0] as usize, size[1] as usize], texels, stepped }
                }

                /// Bilinear and clamped to the edge (the chain's
                /// `LINEAR_CLAMP`) at `(u, v)`, texel centres at
                /// `(i + ½) / size`.
                fn sample(&self, u: f32, v: f32) -> [f32; 4] {
                    let [width, height] = self.size;
                    let (x, y) = (u * width as f32 - 0.5, v * height as f32 - 0.5);
                    let (x0, y0) = (x.floor(), y.floor());
                    let step = |fraction: f32| if self.stepped { (fraction * 256.0).round() / 256.0 } else { fraction };
                    let (fx, fy) = (step(x - x0), step(y - y0));
                    let at = |column: f32, row: f32| {
                        let column = (column as i64).clamp(0, width as i64 - 1) as usize;
                        let row = (row as i64).clamp(0, height as i64 - 1) as usize;
                        self.texels[row * width + column]
                    };
                    let (a, b, c, d) = (at(x0, y0), at(x0 + 1.0, y0), at(x0, y0 + 1.0), at(x0 + 1.0, y0 + 1.0));
                    std::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
                }

                /// A full-screen pass into an RGBA8 target of `size`:
                /// `pixel` at each texel's screen UV (the corner itself,
                /// `ScreenCoord::screen`), stored.
                fn pass(size: [u32; 2], stepped: bool, store: Store, pixel: impl Fn(f32, f32) -> [f32; 4]) -> Self {
                    let [width, height] = [size[0] as usize, size[1] as usize];
                    let mut texels = Vec::with_capacity(width * height);
                    for row in 0..height {
                        for column in 0..width {
                            texels.push(pixel((column as f32 + 0.5) / width as f32, (row as f32 + 0.5) / height as f32).map(|value| store.apply(value)));
                        }
                    }
                    Self { size: [width, height], texels, stepped }
                }
            }

            /// The game's half-texel UV offset of the threshold and the
            /// composite (S4-H2, `level_frame::bloom_vertex`): half a scene
            /// pixel in u, and half a scene row toward the picture's bottom,
            /// −v in these rows.
            fn half_texel(scene: [u32; 2]) -> [f32; 2] {
                [0.5 / scene[0].max(1) as f32, -0.5 / scene[1].max(1) as f32]
            }

            /// The chain's step 1 (`bloom_vertex`'s threshold): the
            /// resolved scene's four diagonal taps about the scene's
            /// half-texel UV into `bloom_downsampled` (480 lines).
            fn threshold_pass(resolved: &BloomPlane, scene: [u32; 2], selfibloomination: bool, store: Store) -> BloomPlane {
                let bloom = H2Bloom { selfibloomination, ..H2Bloom::default() };
                let (c0, offset) = bloom.threshold_constants(scene);
                let half = half_texel(scene);
                BloomPlane::pass(bloom_size(scene, 480), resolved.stepped, store, |u, v| {
                    let (u, v) = (u + half[0], v + half[1]);
                    let mut mean = [0.0f32; 4];
                    for (dx, dy) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
                        let tap = resolved.sample(u + dx * offset[0], v + dy * offset[1]);
                        for (sum, value) in mean.iter_mut().zip(tap) {
                            *sum += value / 4.0;
                        }
                    }
                    let rgb = |k: usize| ((mean[k] - c0[3]) * 4.0).clamp(0.0, 1.0) + mean[k] * mean[3] * c0[0] * c0[1];
                    [rgb(0), rgb(1), rgb(2), 2.0 * mean[3] * c0[2] * c0[0]]
                })
            }

            /// A plain copy (steps 2 and 3) of `source` into a `size`d
            /// target at the corner's UV.
            fn copy_pass(source: &BloomPlane, size: [u32; 2], store: Store) -> BloomPlane {
                BloomPlane::pass(size, source.stepped, store, |u, v| source.sample(u, v))
            }

            /// One four-tap blur (step 4) of `source` with `kernel`: colour
            /// the weighted taps, alpha `0.5 × w` a tap.
            fn blur_pass(source: &BloomPlane, kernel: &[[f32; 4]; 4], store: Store) -> BloomPlane {
                let size = [source.size[0] as u32, source.size[1] as u32];
                BloomPlane::pass(size, source.stepped, store, |u, v| {
                    let mut out = [0.0f32; 4];
                    for row in kernel {
                        let tap = source.sample(u + row[0], v + row[1]);
                        for (channel, value) in out.iter_mut().zip(tap).take(3) {
                            *channel += value * row[2];
                        }
                        out[3] += tap[3] * row[3] * 0.5;
                    }
                    out
                })
            }

            /// The composite (step 5) of `primary` over `input` (the
            /// picture, `scene` pixels) at the scene's half-texel UV:
            /// `2·(blur.rgb·b + blur.a·F)` blended `dst + src·(1 − dst)`,
            /// colour only, stored as `store` says.
            fn composite_pass(input: &[u8], scene: [u32; 2], primary: &BloomPlane, selfibloomination: bool, store: Store) -> Vec<u8> {
                let bloom = H2Bloom { selfibloomination, ..H2Bloom::default() };
                let (brightness, flag) = bloom.composite_constants();
                let half = half_texel(scene);
                let [width, height] = [scene[0] as usize, scene[1] as usize];
                let mut out = input.to_vec();
                for row in 0..height {
                    for column in 0..width {
                        let blurred = primary.sample((column as f32 + 0.5) / width as f32 + half[0], (row as f32 + 0.5) / height as f32 + half[1]);
                        let at = (row * width + column) * 4;
                        for (k, byte) in out[at..at + 3].iter_mut().enumerate() {
                            let source = (2.0 * (blurred[k] * brightness[k] + blurred[3] * brightness[3] * flag)).clamp(0.0, 1.0);
                            let destination = f32::from(input[at + k]) / 255.0;
                            *byte = (store.apply(destination + source * (1.0 - destination)) * 255.0).round() as u8;
                        }
                    }
                }
                out
            }

            /// The game's bloom chain on the CPU (SF-H2CE), over `input` (the
            /// picture as the resolve copies it, `scene` pixels, RGBA8),
            /// from 3-h2-carryover §3.2 and `core::dxbc::formulas` (each
            /// pass's formula checked there against the kit's DXBC), with
            /// the object frame's values (`H2Bloom`'s defaults, `F` =
            /// `selfibloomination`): [`threshold_pass`] into
            /// `bloom_downsampled` (480 lines), two [`copy_pass`]es down to
            /// `bloom_primary` (240, 120 lines), `blurs` [`blur_pass`]es
            /// (`blur_kernels`), every target RGBA8 bilinear and clamped;
            /// then [`composite_pass`]. The threshold and the composite read
            /// at the scene's half-texel UV (S4-H2, `halo2_tag_test`'s
            /// `sub_9457A0`). The game runs four blurs; fewer is the gate's
            /// wrong chain.
            fn bloom_reference(input: &[u8], scene: [u32; 2], selfibloomination: bool, blurs: usize, stepped: bool) -> Vec<u8> {
                bloom_reference_stored(input, scene, selfibloomination, blurs, stepped, Store::Nearest)
            }

            /// [`bloom_reference`] with every pass's values, and the
            /// composite's, stored as `store` says.
            fn bloom_reference_stored(input: &[u8], scene: [u32; 2], selfibloomination: bool, blurs: usize, stepped: bool, store: Store) -> Vec<u8> {
                let resolved = BloomPlane::from_rgba8(input, scene, stepped);
                let downsampled = threshold_pass(&resolved, scene, selfibloomination, store);
                let downsampled2 = copy_pass(&downsampled, bloom_size(scene, 240), store);
                let primary_size = bloom_size(scene, 120);
                let mut primary = copy_pass(&downsampled2, primary_size, store);
                for kernel in blur_kernels(primary_size).iter().take(blurs) {
                    primary = blur_pass(&primary, kernel, store);
                }
                composite_pass(input, scene, &primary, selfibloomination, store)
            }

            /// Whether `a` and `b` agree in colour at pixel `at`, within the
            /// tolerance (the bloom writes no alpha).
            fn rgb_within(a: &[u8], b: &[u8], at: usize) -> bool {
                a[at * 4..at * 4 + 3].iter().zip(&b[at * 4..at * 4 + 3]).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE)
            }

            /// The share of `pixels` where `a` and `b` agree in colour.
            fn rgb_match_over(a: &[u8], b: &[u8], pixels: &[usize]) -> f64 {
                pixels.iter().filter(|&&at| rgb_within(a, b, at)).count() as f64 / pixels.len().max(1) as f64
            }

            /// `desc` up to the bloom chain's resolve: the picture the chain
            /// reads (the bloom layers' alpha written).
            fn before_the_chain(desc: &FrameDesc) -> FrameDesc {
                let mut cut = desc.clone();
                let at = cut.stages.iter().position(|stage| stage.name == "resolve").unwrap_or(cut.stages.len());
                cut.stages.truncate(at);
                cut
            }

            /// What [`bloom_misses`] reads: ours, the input it bloomed, the
            /// pixels the bloom changes, and the chain's model.
            struct BloomMisses<'a> {
                gpu: &'a Gpu,
                caches: &'a mut ResourceCaches,
                desc: &'a FrameDesc,
                built: &'a H2ObjectScene,
                view: &'a View,
                input: &'a [u8],
                ours: &'a [u8],
                changed: &'a [usize],
                selfibloomination: bool,
                stepped: bool,
            }

            /// Where a bloom under the bar misses (F3-H2CE; diagnostics only,
            /// the gate unchanged):
            /// - the misses' mean ours − chain per channel (a bias, or noise);
            /// - the rounding band: the chain stored down everywhere and up
            ///   everywhere (every pass non-decreasing in what it reads, so
            ///   the two bound the chain under any rounding of its eight
            ///   stores); how many misses lie inside it (within the
            ///   tolerance), and over how many changed pixels the band is
            ///   wider than 3 steps (the chain's own conditioning there);
            /// - the blur ladder: ours with its last blurs left out (0 and 2
            ///   of 4: the composite then reads `bloom primary` after the
            ///   copies, or after two blurs) against the chain with as many,
            ///   so the pass where the agreement falls is named.
            fn bloom_misses(model: &str, at: BloomMisses<'_>) {
                let BloomMisses { gpu, caches, desc, built, view, input, ours, changed, selfibloomination, stepped } = at;
                let reference = bloom_reference(input, SHOT_SIZE, selfibloomination, 4, stepped);
                let misses: Vec<usize> = changed.iter().copied().filter(|&at| !rgb_within(&reference, ours, at)).collect();
                let mut sum = [0i64; 3];
                for &at in &misses {
                    for (k, total) in sum.iter_mut().enumerate() {
                        *total += i64::from(ours[at * 4 + k]) - i64::from(reference[at * 4 + k]);
                    }
                }
                let mean = sum.map(|total| total as f64 / misses.len().max(1) as f64);
                let low = bloom_reference_stored(input, SHOT_SIZE, selfibloomination, 4, stepped, Store::Down);
                let high = bloom_reference_stored(input, SHOT_SIZE, selfibloomination, 4, stepped, Store::Up);
                let tolerance = (TOLERANCE * 255.0).floor() as u8;
                let inside = |at: usize| (0..3).all(|k| ours[at * 4 + k].saturating_add(tolerance) >= low[at * 4 + k] && ours[at * 4 + k] <= high[at * 4 + k].saturating_add(tolerance));
                let in_band = misses.iter().filter(|&&at| inside(at)).count();
                let wide = changed.iter().filter(|&&at| (0..3).any(|k| high[at * 4 + k].saturating_sub(low[at * 4 + k]) > 3)).count();
                let band_hits = changed.iter().filter(|&&at| inside(at)).count();
                eprintln!(
                    "NOTE {model}: chain misses: {} (mean ours−chain {mean:.2?} steps); {in_band} of them inside the rounding band; ours inside the band over {band_hits} of {} changed pixels; the band is wider than 3 steps over {wide}",
                    misses.len(),
                    changed.len()
                );
                for blurs in [0, 2] {
                    let mut fewer = desc.clone();
                    fewer.stages.retain(|stage| !entries::BLOOM_BLUR[blurs..].contains(&stage.entry));
                    let (drawn, _) = draw_scene(gpu, caches, &fewer, built, view);
                    let chain = bloom_reference(input, SHOT_SIZE, selfibloomination, blurs, stepped);
                    let pixels = drawn.len() / 4;
                    let moved: Vec<usize> = (0..pixels).filter(|&at| !rgb_within(&drawn, input, at) || !rgb_within(&chain, input, at)).collect();
                    eprintln!("NOTE {model}: with {blurs} of 4 blurs, ours and the chain alike: {:.2}% of {} changed pixels", 100.0 * rgb_match_over(&chain, &drawn, &moved), moved.len());
                }
            }

            /// Frame target `target` of `desc` as the last draw left it, RGBA8,
            /// and its size (the executor's frame buffers keep each target by
            /// format, size and ordinal: `FrameDesc::target_ordinals`).
            fn read_frame_target(gpu: &Gpu, caches: &ResourceCaches, desc: &FrameDesc, target: TargetRef) -> Option<(Vec<u8>, [u32; 2])> {
                let TargetRef::Frame(index) = target else {
                    return None;
                };
                let size = desc.target_size(index, SHOT_SIZE)?;
                let format = desc.targets.get(index as usize)?.format;
                let nth = *desc.target_ordinals(SHOT_SIZE).get(index as usize)?;
                let (_, _, _, texture) = caches.meshes.frame.targets.iter().find(|(f, s, n, _)| *f == format && *s == size && *n == nth)?;
                Some((read_back_rgba8(gpu, texture), size))
            }

            /// A reference plane's texels as RGBA8 bytes (already on steps).
            fn plane_bytes(plane: &BloomPlane) -> Vec<u8> {
                plane.texels.iter().flat_map(|texel| texel.map(|value| (value * 255.0).round() as u8)).collect()
            }

            /// Over the texels either of `a` and `b` lights (a channel above
            /// the tolerance), how many there are and the share agreeing in
            /// all four channels (alpha carries the bloom's grey term).
            fn lit_match(a: &[u8], b: &[u8]) -> (usize, f64) {
                let tolerance = (TOLERANCE * 255.0).floor() as u8;
                let lit: Vec<usize> = (0..a.len() / 4).filter(|&at| a[at * 4..at * 4 + 4].iter().chain(&b[at * 4..at * 4 + 4]).any(|&value| value > tolerance)).collect();
                let within = lit.iter().filter(|&&at| a[at * 4..at * 4 + 4].iter().zip(&b[at * 4..at * 4 + 4]).all(|(x, y)| x.abs_diff(*y) <= tolerance)).count();
                (lit.len(), within as f64 / lit.len().max(1) as f64)
            }

            /// Each pass of our chain against the game's formula worked on
            /// the CPU over OUR OWN input to that pass (S4-H2): the
            /// threshold over the picture the resolve copied (`input`), each
            /// later pass over the target our previous pass wrote (read back
            /// from the frame cut after it), the composite over our final
            /// `bloom primary` and `input`, compared with `ours`. One pass
            /// is one formula and one RGBA8 store, so the tolerance holds
            /// there without the chain's gain (alpha × 0.25, × 1.4 four
            /// times, × 2 in the composite: a step stored differently
            /// anywhere upstream lands as up to 8 steps): at least
            /// [`DRAWN_MATCH`] of the texels either side lights (fewer than
            /// [`MIN_FEATURE_PIXELS`]: said, not judged), against the better
            /// of exact and 1/256-step bilinear weights. A wrong formula,
            /// sampler, target size, kernel, texture coordinate or wiring
            /// (a pass reading another target) fails its pass. Returns the
            /// failures.
            fn bloom_pass_gate(model: &str, gpu: &Gpu, caches: &mut ResourceCaches, at: (&FrameDesc, &H2ObjectScene, &View), input: &[u8], ours: &[u8], selfibloomination: bool) -> Vec<String> {
                let (desc, built, view) = at;
                let mut failures = Vec::new();
                let mut written: Vec<(TargetRef, Vec<u8>, [u32; 2])> = Vec::new();
                let kernels = blur_kernels(bloom_size(SHOT_SIZE, 120));
                let mut blur = 0;
                for (entry, role, color, source) in BLOOM_PASSES {
                    let (source_bytes, source_size): (&[u8], [u32; 2]) = if source == RESOLVED_TARGET {
                        (input, SHOT_SIZE)
                    } else if let Some((_, bytes, size)) = written.iter().rev().find(|(target, _, _)| *target == source) {
                        (bytes.as_slice(), *size)
                    } else {
                        failures.push(format!("{model}: {}: nothing wrote its source {source:?} before it", entry.0));
                        break;
                    };
                    if role == Role::BloomComposite {
                        let mut best = (0, 0.0, false);
                        for stepped in [false, true] {
                            let primary = BloomPlane::from_rgba8(source_bytes, source_size, stepped);
                            let reference = composite_pass(input, SHOT_SIZE, &primary, selfibloomination, Store::Nearest);
                            let changed: Vec<usize> = (0..ours.len() / 4).filter(|&at| !rgb_within(ours, input, at) || !rgb_within(&reference, input, at)).collect();
                            let share = rgb_match_over(&reference, ours, &changed);
                            if share >= best.1 {
                                best = (changed.len(), share, stepped);
                            }
                        }
                        let (count, share, stepped) = best;
                        eprintln!("NOTE {model}: pass {}: {:.2}% of {count} changed pixels ({} weights)", entry.0, 100.0 * share, if stepped { "1/256-step" } else { "exact" });
                        if count >= MIN_FEATURE_PIXELS && share < DRAWN_MATCH {
                            failures.push(format!("{model}: pass {}: {:.2}% of {count} changed pixels match the game's formula over our own input, under {:.0}%", entry.0, 100.0 * share, 100.0 * DRAWN_MATCH));
                        }
                        continue;
                    }
                    let Some(at) = desc.stages.iter().position(|stage| stage.entry == entry) else {
                        failures.push(format!("{model}: no stage draws {}", entry.0));
                        break;
                    };
                    let mut cut = desc.clone();
                    cut.stages.truncate(at + 1);
                    draw_scene(gpu, caches, &cut, built, view);
                    let Some((bytes, size)) = read_frame_target(gpu, caches, &cut, color) else {
                        failures.push(format!("{model}: {}: its target {color:?} could not be read", entry.0));
                        break;
                    };
                    // The game's target sizes: the threshold's 480 lines,
                    // a blur its source's, a copy whatever it is drawn into.
                    let expected = match role {
                        Role::BloomThreshold => bloom_size(SHOT_SIZE, 480),
                        Role::BloomBlur4 => source_size,
                        _ => size,
                    };
                    if expected != size {
                        failures.push(format!("{model}: pass {}: our target is {size:?}, the game's {expected:?}", entry.0));
                    }
                    let kernel = kernels[blur.min(kernels.len() - 1)];
                    if role == Role::BloomBlur4 {
                        blur += 1;
                    }
                    let mut best = (0, 0.0, false);
                    for stepped in [false, true] {
                        let plane = BloomPlane::from_rgba8(source_bytes, source_size, stepped);
                        let reference = match role {
                            Role::BloomThreshold => threshold_pass(&plane, SHOT_SIZE, selfibloomination, Store::Nearest),
                            Role::BloomBlur4 => blur_pass(&plane, &kernel, Store::Nearest),
                            _ => copy_pass(&plane, size, Store::Nearest),
                        };
                        if reference.texels.len() * 4 != bytes.len() {
                            continue;
                        }
                        let (count, share) = lit_match(&bytes, &plane_bytes(&reference));
                        if share >= best.1 {
                            best = (count, share, stepped);
                        }
                    }
                    let (count, share, stepped) = best;
                    eprintln!("NOTE {model}: pass {}: {:.2}% of {count} lit texels ({} weights)", entry.0, 100.0 * share, if stepped { "1/256-step" } else { "exact" });
                    if count >= MIN_FEATURE_PIXELS && share < DRAWN_MATCH {
                        failures.push(format!("{model}: pass {}: {:.2}% of {count} lit texels match the game's formula over our own input, under {:.0}%", entry.0, 100.0 * share, 100.0 * DRAWN_MATCH));
                    }
                    written.push((color, bytes, size));
                }
                failures
            }

            /// One object's bloom gate (SF-H2CE; the lead's decision: the GL
            /// preview's Halo 2 bloom is its own GLSL, known not to be the
            /// game's, research 3-h2-carryover §3.2, so the object bloom is
            /// not gated against it). Ours with the bloom against the game's
            /// chain (S4-H2): [`bloom_pass_gate`], every pass against the
            /// game's formula over our own input to it; over the pixels the
            /// bloom changes (at least [`MIN_FEATURE_PIXELS`]), ours inside
            /// [`bloom_reference`]'s rounding band (stored down and up
            /// everywhere) at [`DRAWN_MATCH`], and against the chain itself
            /// at [`DRAWN_MATCH`] where that band is within the tolerance
            /// (the end-to-end share over every changed pixel is said: the
            /// chain's gain carries any rounding of its stores past the
            /// tolerance, and the game defines no one rounding). The
            /// reference with one blur in place of four (a wrong chain) must
            /// not match; for the hologram, the reference without the
            /// hologram bloom layer must not either. The frame with the bloom OFF is
            /// still gated against the GL preview's shot with Bloom off (at
            /// least [`DRAWN_MATCH`] of the drawn pixels; the camera turned
            /// 0.3 rad must fail). `Ok(false)` when the bloom changes too few
            /// pixels to judge (said; the GL comparison still gated).
            fn bloom_gate(source: &TagSource, gpu: &Gpu, model: &str, kind: &str, hologram: bool) -> Result<bool, Vec<String>> {
                let (look, mut options) = shot(model, kind);
                if hologram {
                    let probe = shot_frame(source, &look, &options).frame;
                    let Some(control) = probe.preview.h2.hologram_control.clone() else {
                        return Err(vec![format!("{model}: no hologram control: the hologram bloom cannot be gated")]);
                    };
                    eprintln!("NOTE {model}: hologram control {control}, forced to 1");
                    options.forced = vec![(control, 1.0)];
                }
                let mut off_options = options.clone();
                off_options.bloom = false;
                options.bloom = true;
                let frame = shot_frame(source, &look, &options).frame;
                let built = h2_object_scene_with(&frame, Some(source)).map_err(|why| vec![format!("{model}: the scene did not build: {why}")])?;
                for note in &built.notes {
                    eprintln!("NOTE {model}: {note}");
                }
                let features = built.features_sized(&frame, SHOT_SIZE);
                let selfibloomination = built.bloom_parts.0 || (built.bloom_parts.1 && H2ObjectScene::hologram_on(&frame));
                eprintln!("NOTE {model}: bloom {:?}, bloom layer parts {:?}, F {selfibloomination}", features.bloom, built.bloom_parts);
                let Some(bloom) = features.bloom else {
                    return Err(vec![format!("{model}: the scene has no bloom chain: {:?}", built.notes)]);
                };
                let mut failures = Vec::new();
                if hologram && !(bloom.hologram && built.bloom_parts.1) {
                    failures.push(format!("{model}: the hologram bloom does not draw (control up, parts {:?})", built.bloom_parts));
                }
                let view = View::of_orbit(&frame.camera, SHOT_SIZE);
                let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
                built.bake(&frame, SHOT_SIZE);
                if let Some(why) = built.bloom_error() {
                    failures.push(format!("{model}: the bloom's values: {why}"));
                }
                let desc = built.frame_desc_sized(&frame, SHOT_SIZE);
                let input_desc = before_the_chain(&desc);
                let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
                let (input, _) = draw_scene(gpu, &mut caches, &input_desc, &built, &view);
                if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                    failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
                }
                // The chain worked with exact bilinear weights and with
                // weights in 1/256 steps (SW-H2CE: the last run's Tartarus,
                // a hologram blooming over most of the body, matched 87.25%
                // exact while the flak cannon matched 100%: a wide, strong
                // bloom carries the filter's rounding through four blurs and
                // a doubled composite). Ours is judged against the model it
                // matches better, said; the one-blur control is worked in
                // that same model.
                let pixels = ours.len() / 4;
                let everywhere: Vec<usize> = (0..pixels).collect();
                let mut models = Vec::new();
                for stepped in [false, true] {
                    let reference = bloom_reference(&input, SHOT_SIZE, selfibloomination, 4, stepped);
                    let changed: Vec<usize> = (0..pixels).filter(|&at| !rgb_within(&ours, &input, at) || !rgb_within(&reference, &input, at)).collect();
                    let on = rgb_match_over(&reference, &ours, &changed);
                    let misses: Vec<u8> = changed
                        .iter()
                        .filter(|&&at| !rgb_within(&reference, &ours, at))
                        .map(|&at| (0..3).map(|k| reference[at * 4 + k].abs_diff(ours[at * 4 + k])).max().unwrap_or(0))
                        .collect();
                    let worst = misses.iter().copied().max().unwrap_or(0);
                    let within_three = misses.iter().filter(|&&steps| steps <= 3).count();
                    eprintln!(
                        "NOTE {model}: chain with {} weights: {:.2}% of {} changed pixels; {} misses, {within_three} of them within 3 steps, worst {worst}; whole picture {:.2}%",
                        if stepped { "1/256-step" } else { "exact" },
                        100.0 * on,
                        changed.len(),
                        misses.len(),
                        100.0 * rgb_match_over(&reference, &ours, &everywhere)
                    );
                    models.push((on, stepped, changed));
                }
                let (on, stepped, changed) = models.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).expect("two models");
                let wrong = bloom_reference(&input, SHOT_SIZE, selfibloomination, 1, stepped);
                let control = rgb_match_over(&wrong, &ours, &changed);
                eprintln!(
                    "NOTE {model}: {} stages, {} draws; the bloom changes {} pixels: ours against the game's chain {:.2}% ({} weights), against one blur {:.2}%",
                    desc.stages.len(),
                    stats.draws,
                    changed.len(),
                    100.0 * on,
                    if stepped { "1/256-step" } else { "exact" },
                    100.0 * control
                );
                if on < DRAWN_MATCH && changed.len() >= MIN_FEATURE_PIXELS {
                    bloom_misses(model, BloomMisses { gpu, caches: &mut caches, desc: &desc, built: &built, view: &view, input: &input, ours: &ours, changed: &changed, selfibloomination, stepped });
                }
                // The frame with the bloom off against the GL preview's.
                let off_desc = h2_object_frame_with(frame.background, built.options, &H2FrameFeatures { bloom: None, ..features });
                let (ours_off, _) = draw_scene(gpu, &mut caches, &off_desc, &built, &view);
                let gl_off = golden_pixels("halo2_bloom_off", &look, &off_options, &ours_off);
                let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
                let (union, matched) = drawn_match(&gl_off, &ours_off, background);
                let off_drawn = matched as f64 / union.max(1) as f64;
                let mut turned = frame.clone();
                turned.camera.yaw += 0.3;
                built.bake(&turned, SHOT_SIZE);
                let turned_desc = h2_object_frame_with(turned.background, built.options, &H2FrameFeatures { bloom: None, ..built.features_sized(&turned, SHOT_SIZE) });
                let (turned_off, _) = draw_scene(gpu, &mut caches, &turned_desc, &built, &View::of_orbit(&turned.camera, SHOT_SIZE));
                built.bake(&frame, SHOT_SIZE);
                let (turned_union, turned_matched) = drawn_match(&gl_off, &turned_off, background);
                let turned_drawn = turned_matched as f64 / turned_union.max(1) as f64;
                eprintln!("NOTE {model}: bloom off against the GL preview's: drawn {matched} of {union} ({:.2}%); turned control {:.2}%", 100.0 * off_drawn, 100.0 * turned_drawn);
                if union < 1000 {
                    failures.push(format!("{model}: bloom off, only {union} pixels drawn"));
                }
                if off_drawn < DRAWN_MATCH {
                    failures.push(format!("{model}: bloom off, {:.2}% of drawn pixels match the GL preview's, under {:.0}%", 100.0 * off_drawn, 100.0 * DRAWN_MATCH));
                }
                if turned_drawn >= DRAWN_MATCH {
                    failures.push(format!("{model}: bloom off, the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * turned_drawn));
                }
                if changed.len() < MIN_FEATURE_PIXELS {
                    eprintln!("NOTE {model}: the bloom changes only {} pixels, under {MIN_FEATURE_PIXELS}: not gated against the chain", changed.len());
                    return if failures.is_empty() { Ok(false) } else { Err(failures) };
                }
                // S4-H2: the end-to-end share (`on`) is said, not gated. The
                // game defines each pass (one formula, one RGBA8 store, read
                // in `halo2_tag_test`), not the eight stores' rounding: with
                // the alpha path's gain a step stored either way upstream
                // moves the picture by up to 8 steps, and D3D11 leaves each
                // store and each filter's weights that much room. So: every
                // pass against the game's formula over our own input; ours
                // inside the chain's rounding band (the chain stored down
                // and up everywhere); and, where that band is no wider than
                // the tolerance (the game's picture defined to it), ours
                // against the chain itself. Controls: the one-blur chain and
                // the chain without the hologram layer must disagree (the
                // one-blur chain's band is said, a wide band's measure).
                failures.extend(bloom_pass_gate(model, gpu, &mut caches, (&desc, &built, &view), &input, &ours, selfibloomination));
                let tolerance = (TOLERANCE * 255.0).floor() as u8;
                let band_of = |blurs: usize| {
                    (
                        bloom_reference_stored(&input, SHOT_SIZE, selfibloomination, blurs, stepped, Store::Down),
                        bloom_reference_stored(&input, SHOT_SIZE, selfibloomination, blurs, stepped, Store::Up),
                    )
                };
                let inside = |(low, high): &(Vec<u8>, Vec<u8>), at: usize| (0..3).all(|k| ours[at * 4 + k].saturating_add(tolerance) >= low[at * 4 + k] && ours[at * 4 + k] <= high[at * 4 + k].saturating_add(tolerance));
                let band = band_of(4);
                let band_share = changed.iter().filter(|&&at| inside(&band, at)).count() as f64 / changed.len().max(1) as f64;
                let wrong_band = band_of(1);
                let wrong_band_share = changed.iter().filter(|&&at| inside(&wrong_band, at)).count() as f64 / changed.len().max(1) as f64;
                let defined: Vec<usize> = changed.iter().copied().filter(|&at| (0..3).all(|k| band.1[at * 4 + k].saturating_sub(band.0[at * 4 + k]) <= tolerance)).collect();
                let chain = bloom_reference(&input, SHOT_SIZE, selfibloomination, 4, stepped);
                let defined_share = rgb_match_over(&chain, &ours, &defined);
                eprintln!(
                    "NOTE {model}: ours inside the chain's rounding band over {:.2}% of {} changed pixels (one blur's band {:.2}%); where the band is within the tolerance ({} pixels) ours matches the chain {:.2}%",
                    100.0 * band_share,
                    changed.len(),
                    100.0 * wrong_band_share,
                    defined.len(),
                    100.0 * defined_share
                );
                if band_share < DRAWN_MATCH {
                    failures.push(format!("{model}: ours inside the chain's rounding band over {:.2}% of the pixels the bloom changes, under {:.0}%", 100.0 * band_share, 100.0 * DRAWN_MATCH));
                }
                if defined.len() >= MIN_FEATURE_PIXELS && defined_share < DRAWN_MATCH {
                    failures.push(format!("{model}: where the chain's band is within the tolerance, {:.2}% of {} pixels match the game's chain, under {:.0}%", 100.0 * defined_share, defined.len(), 100.0 * DRAWN_MATCH));
                }
                if control >= DRAWN_MATCH {
                    failures.push(format!("{model}: the chain with one blur matches {:.2}%: the gate cannot tell a wrong chain", 100.0 * control));
                }
                if hologram {
                    // The hologram bloom layer's alpha must matter: the
                    // chain over the input drawn without it must not match.
                    let mut held = input_desc.clone();
                    held.stages.retain(|stage| stage.entry != HOLOGRAM_BLOOM);
                    let (without, _) = draw_scene(gpu, &mut caches, &held, &built, &view);
                    let held_reference = bloom_reference(&without, SHOT_SIZE, built.bloom_parts.0, 4, stepped);
                    let held_match = rgb_match_over(&held_reference, &ours, &changed);
                    eprintln!("NOTE {model}: without the hologram bloom layer the chain matches {:.2}%", 100.0 * held_match);
                    if held_match >= DRAWN_MATCH {
                        failures.push(format!("{model}: without the hologram bloom layer the chain matches {:.2}%: the gate cannot tell the layer", 100.0 * held_match));
                    }
                }
                if failures.is_empty() { Ok(true) } else { Err(failures) }
            }

            /// The bloom gate's objects: the masterchief (no bloom layer:
            /// only the threshold of its highlights, `F` 0), objects whose
            /// shaders have a `bloom` layer (`illum_bloom` and
            /// `tex_bump_illum_bloom` templates: the monitor, the flak
            /// cannon, the news drone; `F` 1), and Tartarus, whose model's
            /// hologram shader (`tartarus_overshield`, a `bloom` layer)
            /// draws while its `hologram control function` is up (the last
            /// round's cortana has none in the kit). Each with whether its
            /// hologram is gated.
            const BLOOM_OBJECTS: [(&str, &str, bool); 5] = [
                ("objects\\characters\\masterchief\\masterchief", "biped", false),
                ("objects\\characters\\monitor\\monitor", "biped", false),
                ("objects\\weapons\\support_high\\flak_cannon\\flak_cannon", "weapon", false),
                ("objects\\cinematics\\news_drone\\news_drone", "scenery", false),
                ("objects\\characters\\brute\\tartarus\\brute_tartarus", "biped", true),
            ];

            /// The object bloom (SW-H2b's port of the game's DXBC chain)
            /// against the game's chain worked on the CPU, on every
            /// [`BLOOM_OBJECTS`] object ([`bloom_gate`]); at least one must
            /// be gated, and the hologram's must be. Skipped, and said,
            /// without the kit's `halo2_tag_test.exe`.
            #[test]
            fn halo2_bloom_matches_the_games_chain() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_bloom_matches_the_games_chain: kit skipped (no Halo 2 kit)");
                    return;
                };
                if kit_library(&source).is_none() {
                    eprintln!("halo2_bloom_matches_the_games_chain: skipped (no halo2_tag_test.exe beside the kit's tags: no bloom chain)");
                    return;
                }
                let Some(gpu) = device::gpu_for("halo2_bloom_matches_the_games_chain") else {
                    return;
                };
                let (mut failures, mut gated) = (Vec::new(), 0);
                for (model, kind, hologram) in BLOOM_OBJECTS {
                    match bloom_gate(&source, gpu, model, kind, hologram) {
                        Ok(true) => gated += 1,
                        Ok(false) if hologram => failures.push(format!("{model}: the hologram bloom changes too few pixels: the gate would see nothing")),
                        Ok(false) => {}
                        Err(why) => {
                            gated += 1;
                            failures.extend(why);
                        }
                    }
                }
                eprintln!("NOTE bloom: {gated} of {} objects gated", BLOOM_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object's bloom changes enough pixels: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// One sprite kind's gate over `candidates` (SW-SP): each shot
            /// with `kind` (an `h2.*` feature path) kept and every other
            /// sprite kind dropped, gated by [`gate_feature`] against the
            /// same scene without the sprite stage, where its quads draw.
            /// Returns the failures and how many objects were gated; an
            /// object whose sprites draw nothing, or change fewer pixels
            /// than the gate can judge (off at rest, hidden), is said and
            /// not gated.
            fn gate_sprites(source: &blam_tags::tag_file_backends::TagSource, gpu: &Gpu, kind: &str, candidates: &[(&str, &str, f32)]) -> (Vec<String>, usize) {
                let (mut failures, mut gated) = (Vec::new(), 0);
                for &(model, group, time) in candidates {
                    let set = |options: &mut ShotOptions| {
                        options.dropped.retain(|path| path != kind);
                        options.time = time;
                    };
                    // SW-H2CE: a candidate the preview cannot load (the last
                    // run's welder: "This object references no model") is
                    // said and skipped before the GL shot, whose load panics.
                    let (look, mut looking) = shot(model, group);
                    set(&mut looking);
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(shot_frame(source, &look, &looking)))).is_err() {
                        eprintln!("NOTE {model}: the preview cannot load it: not gated");
                        continue;
                    }
                    let shot = match feature_shot(source, model, group, &set) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    let Some(sprites) = &shot.built.sprites else {
                        eprintln!("NOTE {model}: no sprites of any kind: not gated");
                        continue;
                    };
                    shot.built.bake(&shot.frame, SHOT_SIZE);
                    let (runs, quads, left_out) = sprites.feed.counts();
                    eprintln!("NOTE {model} {kind}: {runs} runs, {quads} quads, {left_out} runs past the slots at t={time}");
                    if quads == 0 {
                        eprintln!("NOTE {model} {kind}: nothing drawn: not gated");
                        continue;
                    }
                    let features = shot.built.features_sized(&shot.frame, SHOT_SIZE);
                    let off = h2_object_frame_with(shot.frame.background, shot.built.options, &H2FrameFeatures { sprites: false, ..features });
                    let found = gate_feature(gpu, &format!("{model} {kind}"), &shot, Off::Desc(Box::new(off)));
                    if found.iter().any(|why| why.contains("the gate cannot see it")) {
                        eprintln!("NOTE {model} {kind}: too few pixels to judge (hidden or faint): not gated");
                        continue;
                    }
                    gated += 1;
                    failures.extend(found);
                }
                (failures, gated)
            }

            /// Kit objects with a light volume: the underwater caustic
            /// light's, the manacles' emitter and restrictor, the armed flak
            /// bolt's effect, the masterchief's flashlight.
            const LIGHT_VOLUME_OBJECTS: [(&str, &str, f32); 4] = [
                ("objects\\cinematics\\nature\\underwater_caustic_light\\underwater_caustic_light", "scenery", 0.0),
                ("objects\\cinematics\\covenant\\manacles\\manacles", "scenery", 0.0),
                ("objects\\weapons\\support_high\\flak_cannon\\projectiles\\flak_bolt\\flak_bolt", "projectile", 0.5),
                ("objects\\characters\\masterchief\\masterchief", "biped", 0.0),
            ];

            /// The light volumes (SW-SP, `draw_before_antennas`) against the
            /// GL preview on every [`LIGHT_VOLUME_OBJECTS`] object that
            /// draws one (none is a failure: the gate would see nothing).
            #[test]
            fn halo2_light_volumes_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_light_volumes_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_light_volumes_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, gated) = gate_sprites(&source, gpu, "h2.light_volumes", &LIGHT_VOLUME_OBJECTS);
                eprintln!("NOTE light volumes: {gated} of {} objects gated", LIGHT_VOLUME_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object draws a light volume: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects with a lens flare: the caustic light's, cortana's,
            /// the warthog's head and tail lights, the pelican's jets, the
            /// assault bomb's, the energy blade's effects'.
            const FLARE_OBJECTS: [(&str, &str, f32); 6] = [
                ("objects\\cinematics\\nature\\underwater_caustic_light\\underwater_caustic_light", "scenery", 0.0),
                ("objects\\characters\\cortana\\cortana", "biped", 0.0),
                ("objects\\vehicles\\warthog\\warthog", "vehicle", 0.0),
                ("objects\\vehicles\\pelican\\pelican", "vehicle", 0.0),
                ("objects\\weapons\\multiplayer\\assault_bomb\\assault_bomb", "weapon", 0.0),
                ("objects\\weapons\\melee\\energy_blade\\energy_blade", "weapon", 0.5),
            ];

            /// The lens flares (SW-SP, `draw_flares`: the sprites, their
            /// highlight, their two occlusion shares counted against the
            /// frame's depth) against the GL preview on every
            /// [`FLARE_OBJECTS`] object that draws one (none is a failure).
            #[test]
            fn halo2_object_flares_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_object_flares_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_object_flares_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, gated) = gate_sprites(&source, gpu, "h2.flares", &FLARE_OBJECTS);
                eprintln!("NOTE flares: {gated} of {} objects gated", FLARE_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object draws a lens flare: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects with an antenna (SW-H2CE: the kit's three
            /// `.antenna` tags, `warthog_antenna`, `scorpion_short_antenna`
            /// and `scorpion_medium_antenna`, named by these object tags,
            /// a byte search of the kit's `objects\` tags).
            const ANTENNA_OBJECTS: [(&str, &str, f32); 3] = [
                ("objects\\vehicles\\warthog\\warthog", "vehicle", 0.0),
                ("objects\\vehicles\\mongoose\\mongoose", "vehicle", 0.0),
                ("objects\\vehicles\\scorpion\\turrets\\cannon\\cannon", "vehicle", 0.0),
            ];

            /// The antennas (SW-H2CE, `draw_antennas` in the dx9 sprite
            /// pass) against the GL preview on every [`ANTENNA_OBJECTS`]
            /// object that draws one (none is a failure). The feature's
            /// control: the same scene without the sprite stage.
            #[test]
            fn halo2_antennas_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_antennas_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_antennas_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, gated) = gate_sprites(&source, gpu, "antennas", &ANTENNA_OBJECTS);
                eprintln!("NOTE antennas: {gated} of {} objects gated", ANTENNA_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object draws an antenna: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects with particle systems, each shot at a time and,
            /// where its systems' LOD needs it, from an eye that far (world
            /// units) off a point beside it ([`particle_framing`]).
            ///
            /// S4-H2, the last run's cause: no candidate drew anything, in
            /// the GL preview either (ours without the feature matched GL
            /// 100%). The cigar's `constant_smoke` system is "independent of
            /// camera mode", so its LOD gets the near pair (`h2_baked_lod`:
            /// near 0, feather in 1 at its rate), and both its emission rate
            /// and its alpha are multiplied by `system lod` (the emitter's
            /// output modifier input 7, tag read): `calc_lod_amount` (tag_test
            /// `sub_5D7990`) is `distance / 1` under a world unit, and the
            /// default framing of a 0.015-unit cigar puts the eye about 0.03
            /// units off (`eye = 1.1·r / tan 30° / scale`), so lod ≈ 0.03 and
            /// nothing shows, as in the game. Its particles are also tiny
            /// (0.01–0.075 units) and few (rate ≤ 0.5). So the cigar is shot
            /// from 1.2 units, and two effect sceneries whose systems are
            /// bigger are added from 3 units, inside their LOD (feather in 1,
            /// out at 10 − 2.5 and 15 − 5): `fire_basic_large` (fire, 0.5
            /// units, and fiery smoke) and `smoke_thin_medium` (0.2–0.8
            /// units). The masterchief's, Tartarus', the flak cannon's and
            /// the scarab rear gun's systems are their events' (none at
            /// rest): kept, said when they show nothing.
            const PARTICLE_OBJECTS: [(&str, &str, f32, Option<f32>); 7] = [
                ("objects\\characters\\masterchief\\masterchief", "biped", 2.0, None),
                ("objects\\characters\\brute\\tartarus\\brute_tartarus", "biped", 2.0, None),
                ("objects\\weapons\\support_high\\flak_cannon\\flak_cannon", "weapon", 2.0, None),
                ("scenarios\\objects\\covenant\\military\\scarab\\scarab_rear_gun\\scarab_rear_gun", "vehicle", 2.0, None),
                ("objects\\cinematics\\cigar\\cigar", "scenery", 2.0, Some(1.2)),
                ("effects\\scenery\\fires\\fire_basic_large", "scenery", 2.0, Some(3.0)),
                ("effects\\scenery\\smoke\\smoke_thin_medium", "scenery", 3.0, Some(3.0)),
            ];

            /// The scale and focus that put the eye `eye` world units from
            /// the orbit point, and that point a quarter of `eye` beside the
            /// object's centre along model x (S4-H2): the eye's world
            /// distance goes as `1 / scale` (`eye_position`), so a probe at
            /// the default scale gives it; the point is off the centre so the
            /// gate's control, the camera turned 0.3 rad about it, moves a
            /// plume rising through the centre (about the centre it would
            /// stay on the turn's axis).
            fn particle_framing(source: &TagSource, look: &Shot, options: &ShotOptions, eye: f32) -> (f32, [f32; 3]) {
                let probe = shot_frame(source, look, options).frame;
                let center = probe.camera.center;
                let at = eye_position(&probe.camera);
                let fit = (0..3).map(|k| (at[k] - center[k]).powi(2)).sum::<f32>().sqrt();
                eprintln!("NOTE {}: the default framing's eye is {fit} units off; shot from {eye}", look.model);
                (fit / eye.max(1e-3), [center[0] + 0.25 * eye, center[1], center[2]])
            }

            /// The object's particle systems (SW-H2CE, `draw_dx9_particles`)
            /// against the GL preview on every [`PARTICLE_OBJECTS`] object
            /// whose systems show (none is a failure); one whose systems
            /// draw nothing or too little to judge is said and not gated.
            /// The feature's control: the same scene without the particle
            /// stage (and the gate's camera turned 0.3 rad).
            #[test]
            fn halo2_particle_systems_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_particle_systems_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_particle_systems_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, mut gated) = (Vec::new(), 0);
                for (model, kind, time, eye) in PARTICLE_OBJECTS {
                    let base = |options: &mut ShotOptions| {
                        options.dropped.retain(|path| path != "particles");
                        options.time = time;
                    };
                    let framing = eye.map(|eye| {
                        let (look, mut options) = shot(model, kind);
                        base(&mut options);
                        particle_framing(&source, &look, &options, eye)
                    });
                    let set = |options: &mut ShotOptions| {
                        base(options);
                        if let Some((scale, focus)) = framing {
                            options.scale = Some(scale);
                            options.focus = Some(focus);
                        }
                    };
                    let shot = match feature_shot(&source, model, kind, &set) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    let Some(layer) = &shot.built.particles else {
                        eprintln!("NOTE {model}: {} particle systems, none drawn here: not gated", shot.frame.preview.particles.len());
                        continue;
                    };
                    let eye_at = eye_position(&shot.frame.camera);
                    eprintln!("NOTE {model}: {} particle parts, {} systems of {}, eye at {eye_at:?}; {:?}", layer.instances().len(), layer.counts.drawn, layer.counts.systems, layer.notes);
                    let features = shot.built.features_sized(&shot.frame, SHOT_SIZE);
                    let off = h2_object_frame_with(shot.frame.background, shot.built.options, &H2FrameFeatures { particles: false, ..features });
                    let found = gate_feature(gpu, &format!("{model} particles"), &shot, Off::Desc(Box::new(off)));
                    if found.iter().any(|why| why.contains(CANNOT_SEE)) {
                        eprintln!("NOTE {model}: its particles change too few pixels to judge at t={time}: not gated");
                        failures.extend(found.into_iter().filter(|why| !why.contains(CANNOT_SEE)));
                        continue;
                    }
                    gated += 1;
                    failures.extend(found);
                }
                eprintln!("NOTE particle systems: {gated} of {} objects gated", PARTICLE_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object's particle systems show: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Liquids and contrails (SW-SP): no kit object found to show
            /// either at rest (the kit's liquids are fired beams; a contrail
            /// trails motion, and a still shot has none). Each candidate
            /// that does draw one is gated; none drawing is said, not failed
            /// (the gate cannot judge what the kit does not show).
            #[test]
            fn halo2_liquids_and_contrails_match_the_gl_preview_where_shown() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_liquids_and_contrails_match_the_gl_preview_where_shown: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_liquids_and_contrails_match_the_gl_preview_where_shown") else {
                    return;
                };
                let liquids = [("objects\\characters\\sentinel_aggressor\\weapons\\beam\\sentinel_aggressor_beam", "weapon", 1.0)];
                // The welder has no model (the last run's panic); the probe
                // in `gate_sprites` would skip it, said.
                let contrails = [("objects\\vehicles\\banshee\\banshee", "vehicle", 2.0)];
                let (mut failures, liquid_gated) = gate_sprites(&source, gpu, "h2.liquids", &liquids);
                let (contrail_failures, contrail_gated) = gate_sprites(&source, gpu, "h2.contrails", &contrails);
                failures.extend(contrail_failures);
                eprintln!("NOTE liquids: {liquid_gated} of {} gated; contrails: {contrail_gated} of {} gated (none shown is not a failure here)", liquids.len(), contrails.len());
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }
        }
    }
}

// moved from blam-render src/render/views/render_player_view.rs (tests_object_picture::gpu)
#[cfg(test)]
pub mod render_player_view_object_picture_tests {
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::*;
    // The imports the moved code read through `super::*`.
    #[allow(unused_imports)]
    use std::sync::{Arc, RwLock};
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_tags::tag_file_backends::TagSource;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess::PostChainOf as _;
    #[allow(unused_imports)]
    use blam_render::render::render::ModelGpuFrame;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::camera_view_frame;

    #[cfg(target_os = "macos")]
    mod gpu {
        use super::*;
        use blam_sim::tag_files::test_kits::kit_source;
        use crate::app::model_preview::harness::shot::Shot;
        use crate::app::model_preview::harness::shot::ShotOptions;
        use crate::app::model_preview::harness::shot::shot_frame;
        use blam_render::harness::device::gpu_for;
        use crate::app::model_preview::next::harness::object_shot::ObjectRig;
        use blam_tags::game::GameId;

        const SIZE: [u32; 2] = [320, 240];
        const ROOKIE: &str = "objects\\characters\\odst\\odst";

        fn rookie(source: &blam_tags::tag_file_backends::TagSource) -> ModelGpuFrame {
            let shot = Shot { model: ROOKIE.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("biped".to_owned()) };
            shot_frame(source, &shot, &ShotOptions::new(GameId::Halo3Odst)).frame
        }

        fn pixels(ldr: &[u8]) -> impl Iterator<Item = (usize, &[u8; 4])> {
            ldr.as_chunks::<4>().0.iter().enumerate()
        }

        /// VISR over ODST's Rookie, toggled on as the View menu does, three
        /// seconds after it came on: the outline adds light at the
        /// biped's edges and darkens nothing (every class of the kit's
        /// vision mode has alpha 0). The control: off draws the plain
        /// picture, the same before and after VISR was on.
        #[test]
        fn visr_outlines_an_odst_object_only_while_on() {
            let Some(source) = kit_source(GameId::Halo3Odst) else {
                eprintln!("skipping: no ODST kit");
                return;
            };
            let Some(gpu) = gpu_for("visr_outlines_an_odst_object_only_while_on") else { return };
            let mut frame = rookie(&source);
            let vision = frame.preview.h3.vision.clone().expect("ODST's globals name a vision mode");
            assert!(VisrMask::of(&vision).is_some(), "the vision mode's mask reads");
            frame.time = 3.0;
            let mut rig = ObjectRig::build(gpu, Some(&source), &frame).expect("the draws build");
            let off = rig.shoot(gpu, &frame, SIZE);
            let mut on = frame.clone();
            on.visr = true;
            on.time = 0.0;
            rig.shoot(gpu, &on, SIZE);
            on.time = 3.0;
            let visr = rig.shoot(gpu, &on, SIZE);
            assert!(visr.stats.errors.is_empty(), "{:?}", visr.stats.errors);
            let again = rig.shoot(gpu, &frame, SIZE);
            assert_eq!(off.ldr, again.ldr, "off draws the plain picture after VISR was on");
            let mut changed = 0;
            for ((_, before), (_, after)) in pixels(&off.ldr).zip(pixels(&visr.ldr)) {
                if before[..3] != after[..3] {
                    changed += 1;
                    assert!((0..3).all(|k| after[k] >= before[k]), "VISR darkened {before:?} to {after:?}");
                }
            }
            eprintln!("NOTE VISR changed {changed} of {} pixels", SIZE[0] * SIZE[1]);
            assert!(changed > 200, "VISR outlined {changed} pixels");
        }

        /// ODST's stamina effect (`motion suck` 0.15) just ahead of the eye
        /// pulls the view, and the suck smears the picture away from its
        /// centre: pixels change, none in the middle (`center falloff`,
        /// within which the weight is 0). The control: the same effect with
        /// no motion blur loaded (as an object whose effects do not suck)
        /// draws no suck.
        #[test]
        fn the_motion_suck_smears_away_from_the_centre() {
            let Some(source) = kit_source(GameId::Halo3Odst) else {
                eprintln!("skipping: no ODST kit");
                return;
            };
            let Some(gpu) = gpu_for("the_motion_suck_smears_away_from_the_centre") else { return };
            let mut frame = rookie(&source);
            let reader = blam_render::host::loader(&crate::app::model_preview::load::render_host::render_host(), &source);
            let looking = camera_view_frame(&frame.camera);
            let ahead = std::array::from_fn(|k| looking.eye[k] + looking.forward[k] * 0.25);
            let effect = blam_sim::effects::screen_effect::Gen3ScreenEffectAt::sucking_at(&reader, "objects\\characters\\odst_recon\\fx\\stamina_effect\\stamina_effect", ahead).expect("the stamina effect sucks");
            let blur = blam_sim::render::render_hud_camera_view_odst::read_h3_motion_blur(&reader).expect("the globals' motion blur");
            {
                let preview = Arc::make_mut(&mut frame.preview);
                preview.gen3.screen_effects.push(effect);
                preview.h3.motion_blur = None;
            }
            frame.time = 1.0;
            let mut still = ObjectRig::build(gpu, Some(&source), &frame).expect("the draws build");
            let plain = still.shoot(gpu, &frame, SIZE);
            let mut sucking = frame.clone();
            Arc::make_mut(&mut sucking.preview).h3.motion_blur = Some(blur);
            let mut rig = ObjectRig::build(gpu, Some(&source), &sucking).expect("the draws build");
            let sucked = rig.shoot(gpu, &sucking, SIZE);
            assert!(sucked.stats.errors.is_empty(), "{:?}", sucked.stats.errors);
            let falloff = blur.center_falloff.map(f32::sqrt);
            let (mut changed, mut middle) = (0, 0);
            for ((at, before), (_, after)) in pixels(&plain.ldr).zip(pixels(&sucked.ldr)) {
                let place = [(at as u32 % SIZE[0]) as f32 + 0.5, (at as u32 / SIZE[0]) as f32 + 0.5];
                let from = [(place[0] / SIZE[0] as f32 - 0.5) * falloff[0], (place[1] / SIZE[1] as f32 - 0.5) * falloff[1]];
                let near_middle = from[0] * from[0] + from[1] * from[1] < 0.09;
                let differs = (0..3).any(|k| before[k].abs_diff(after[k]) > 1);
                changed += usize::from(differs);
                middle += usize::from(differs && near_middle);
            }
            eprintln!("NOTE the suck changed {changed} pixels, {middle} near the middle");
            assert_eq!(middle, 0, "the middle is left as it was");
            assert!(changed > 200, "the suck smeared {changed} pixels");
        }
    }
}

// moved from blam-render src/rasterizer/rasterizer_shader_definitions_halo2.rs (it builds its frames with the
// object view's kit_frame, which is Baboon's)
#[cfg(all(test, any(target_os = "macos", windows)))]
mod rasterizer_shader_definitions_halo2_kit {
    use blam_render::rasterizer::rasterizer_shader_definitions_halo2::{pass_stages, refused_stage, validate_h2_stages as validate};

    #[test]
    fn kit_object_passes_link_and_validate_in_naga() {
        use blam_render::render::views::object_view_halo2::H2FrameOptions;
        use blam_render::render::views::object_view_halo2::h2_object_layers;
        use blam_sim::tag_files::test_kits::kit_source;
        use blam_tags::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_object_passes_link_and_validate_in_naga: kit skipped (no Halo 2 kit)");
            return;
        };
        let (mut linked, mut refused, mut failures) = (0usize, 0usize, Vec::new());
        let mut seen = std::collections::HashSet::new();
        // The layers the object frame draws (both lighting looks).
        use blam_sim::render::render_layers_dx9::Dx9Layer;
        let mut layers: Vec<_> = h2_object_layers(H2FrameOptions { default_lights: true, prt: false, self_shadow: false }).into_iter().map(|(layer, _)| layer).collect();
        // The object path's lightmap, and SW-H2b's: PRT, the self shadow, the
        // gel lights and the bloom layers.
        layers.extend([
            Dx9Layer::ObjectLightmap,
            Dx9Layer::Prt,
            Dx9Layer::ShadowCaster,
            Dx9Layer::ShadowMask,
            Dx9Layer::GelMask,
            Dx9Layer::LightGel,
            Dx9Layer::LightFrustum,
            Dx9Layer::Bloom,
            Dx9Layer::HologramBloom,
        ]);
        for (model, kind) in blam_render::render::views::object_view_halo2::GATE_OBJECTS {
            let frame = super::object_view_halo2_tests::kit_frame(&source, model, kind);
            for material in frame.textures.as_ref().unwrap().iter() {
                for &layer in &layers {
                    for pass in &material.dx9_layers[layer as usize] {
                        if !seen.insert((pass.stage, pass.fragment.key())) {
                            continue;
                        }
                        if refused_stage(pass.stage).is_some() || pass.vertex_source.is_some() {
                            refused += 1;
                            continue;
                        }
                        match pass_stages(pass).and_then(|stages| validate(&stages)) {
                            Ok(()) => linked += 1,
                            Err(why) => failures.push(format!("{model} {layer:?} {:?}: {why}", pass.stage)),
                        }
                    }
                }
            }
        }
        eprintln!("NOTE halo 2 object passes: {linked} linked and valid, {refused} refused, {} failed", failures.len());
        assert!(linked > 0, "no pass linked");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
