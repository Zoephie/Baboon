//! Kit gates of `blam_render::render::views::object_view_halo1`, read through the preview's harness and kits, so they stay with it.

/// The gate: CE objects drawn by the GL preview and by this frame from the
/// same loaded frame and camera, with Game Shaders and the default lights,
/// every CE feature dropped from both (lights, effects, antennas, flags,
/// light volumes, lightning, glows, particle systems, contrails), compared
/// as B-5's and R-B's gates compare: a pixel matches when every channel is
/// within one 8-bit step; over the pixels either picture draws, at least
/// [`DRAWN_MATCH`] must match. The control, which must fail, is the frame
/// from a camera turned 0.3 radians.
#[cfg(all(test, target_os = "macos"))]
mod gate {
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit_halo1::materials::{DECAL, OPAQUE, TRANSPARENT};
    use blam_render::render::render::ModelGpuFrame;
    #[allow(unused_imports)]
    use blam_render::render::render_lens_flares_halo1::object::CE_OBJECT_FLARES_STAGE;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
    #[allow(unused_imports)]
    use blam_sim::models::models::RenderModelVertex;
    use blam_render::render::views::object_view_halo1::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::gates::compare;
    use blam_render::harness::shot::shoot_into;
    use blam_sim::camera::orbiting_camera::PERSPECTIVE_FOV_Y;
    use blam_sim::camera::orbiting_camera::model_center_radius as preview_center_radius;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_tags::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;

    const OBJECTS: [(&str, &str); 2] = [("characters\\cyborg\\cyborg", "biped"), ("vehicles\\scorpion\\scorpion", "vehicle")];

    const DROPPED: [&str; 9] =
        ["ce.lights", "ce.antennas", "ce.effects", "ce.contrails", "ce.light_volumes", "ce.lightning", "ce.glows", "ce.flags", "ce.particle_systems"];

    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, built: &CeObjectScene, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let visible = built.visible();
        let scene = &built.scene;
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

    #[test]
    fn ce_objects_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("ce_objects_match_the_gl_preview: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("ce_objects_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        for (model, kind) in OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::HaloCe);
            options.dropped = DROPPED.iter().map(|feature| (*feature).to_owned()).collect();
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let built = match ce_object_scene(frame) {
                Ok(built) => built,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            for note in &built.notes {
                eprintln!("NOTE {model}: {note}");
            }
            let entries = |entry| built.materials.iter().filter(|(_, material)| material.entry() == entry).count();
            eprintln!(
                "NOTE {model}: {} pass materials ({} opaque, {} decal, {} transparent), {} parts",
                built.materials.len(),
                entries(OPAQUE),
                entries(DECAL),
                entries(TRANSPARENT),
                built.scene.meshes[0].desc.parts.len()
            );
            built.bake(frame);
            let background = frame.background;
            let view = View::of_orbit(&frame.camera, SHOT_SIZE);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            built.register(&mut caches.shaders);
            let desc = ce_object_frame(background);
            let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
            let gl = golden_pixels("ce_objects", &shot, &options, &ours);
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
            built.bake(&turned);
            let (control, _) = draw_scene(gpu, &mut caches, &desc, &built, &View::of_orbit(&turned.camera, SHOT_SIZE));
            built.bake(frame);
            let (control_union, control_matched) = drawn_match(&gl, &control, background_bytes);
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

    /// A pixel's channels all within [`TOLERANCE`].
    fn mismatched(gl: &[u8], wgpu: &[u8]) -> usize {
        gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()).filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 > TOLERANCE)).count()
    }

    /// One feature gate: `model` shot by the GL preview with `keep` among
    /// [`DROPPED`] kept (and `tweak`'s options), against this frame with
    /// the object's features (`ce_object_scene_with_features`, baked by
    /// `bake_at`) and, the control, `control`'s scene with the feature off.
    /// Passes when at least [`DRAWN_MATCH`] of the drawn pixels match and
    /// the control mismatches at least 50 pixels and twice as many as the
    /// feature picture does. Returns the failures, and whether there was
    /// anything to judge (SF-H2CE): the control or ours at least 50 pixels
    /// off the GL picture; with neither, both pictures show the same
    /// featureless frame.
    fn feature_gate(
        source: &blam_tags::tag_file_backends::TagSource,
        gpu: &Gpu,
        (model, kind): (&str, &str),
        keep: &[&str],
        tweak: impl Fn(&mut ShotOptions),
        control: impl Fn(&ModelGpuFrame) -> Result<CeObjectScene, String>,
    ) -> (Vec<String>, bool) {
        let mut failures = Vec::new();
        let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
        let mut options = ShotOptions::new(GameId::HaloCe);
        options.dropped = DROPPED.iter().filter(|feature| !keep.contains(feature)).map(|feature| (*feature).to_owned()).collect();
        tweak(&mut options);
        let loaded = shot_frame(source, &shot, &options);
        let frame = &loaded.frame;
        let label = format!("{model} {keep:?}");
        let built = match ce_object_scene_with_features(frame) {
            Ok(built) => built,
            Err(why) => return (vec![format!("{label}: the scene did not build: {why}")], true),
        };
        for note in &built.notes {
            eprintln!("NOTE {label}: {note}");
        }
        let background = frame.background;
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let desc = ce_object_frame(background);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        built.bake_at(frame, SHOT_SIZE);
        let (runs, sprites, left_out) = built.sprites.as_ref().map_or((0, 0, 0), |slots| slots.feed.counts());
        let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
        let gl = golden_pixels("ce_object_features", &shot, &options, &ours);
        eprintln!(
            "NOTE {label}: {runs} sprite runs ({sprites} sprites, {left_out} past the slots), {} draws, {} failed, errors {:?}",
            stats.draws, stats.pipelines_failed, stats.errors
        );
        let off = match control(frame) {
            Ok(off) => off,
            Err(why) => return (vec![format!("{label}: the control scene did not build: {why}")], true),
        };
        off.register(&mut caches.shaders);
        off.bake(frame);
        let (without, _) = draw_scene(gpu, &mut caches, &desc, &off, &view);
        let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
        let (union, matched) = drawn_match(&gl, &ours, background_bytes);
        let drawn = matched as f64 / union.max(1) as f64;
        let (ours_off, control_off) = (mismatched(&gl, &ours), mismatched(&gl, &without));
        eprintln!("NOTE {label}: drawn {matched} of {union} ({:.2}%); {ours_off} pixels off; the feature off: {control_off} pixels off", 100.0 * drawn);
        if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
            failures.push(format!("{label}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
        }
        if drawn < DRAWN_MATCH {
            failures.push(format!("{label}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            misses(&label, &gl, &ours, background_bytes);
        }
        if control_off < 50 || control_off < 2 * ours_off {
            failures.push(format!("{label}: the feature off is {control_off} pixels off against {ours_off}: the gate cannot see the feature"));
        }
        (failures, control_off >= 50 || ours_off >= 50)
    }

    /// Where the misses are, for the next round (SF-H2CE): the pixels only
    /// the GL picture draws, only ours draws, and both draw but differ,
    /// with the mean ours − GL in steps over those last, and how far the
    /// worst is.
    fn misses(label: &str, gl: &[u8], ours: &[u8], background: [u8; 3]) {
        let drawn = |pixel: &[u8; 4]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut gl_only, mut ours_only, mut both, mut worst) = (0usize, 0usize, 0usize, 0u8);
        let mut sum = [0i64; 4];
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(ours.as_chunks::<4>().0.iter()) {
            let steps = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
            if f32::from(steps) / 255.0 <= TOLERANCE {
                continue;
            }
            worst = worst.max(steps);
            match (drawn(a), drawn(b)) {
                (true, false) => gl_only += 1,
                (false, true) => ours_only += 1,
                _ => {
                    both += 1;
                    for (total, (x, y)) in sum.iter_mut().zip(a.iter().zip(b)) {
                        *total += i64::from(*y) - i64::from(*x);
                    }
                }
            }
        }
        let mean = sum.map(|total| total as f64 / both.max(1) as f64);
        eprintln!("NOTE {label}: misses: {gl_only} only the GL preview draws, {ours_only} only ours, {both} both (mean ours−GL {mean:.2?} steps), worst {worst} steps");
    }

    /// The eye's least distance from the focus for the particle systems'
    /// candidates, in world units (SF-H2CE).
    const PARTICLE_EYE: f32 = 4.0;

    /// Kit objects that attach a particle system (`blam-tag-shell find` of
    /// `attachments[*]/type` naming a `.particle_system` over the kit's
    /// tags), each at the time it is shot: the steam jets (a null model),
    /// the tube wire's constant steam, the plasma flame's and the
    /// non-dynamic burning flame's smoke.
    const PARTICLE_OBJECTS: [((&str, &str), f32); 4] = [
        (("scenery\\emitters\\steam jets\\steam jets", "scenery"), 3.0),
        (("scenery\\tubewire\\tubewire", "scenery"), 3.0),
        (("scenery\\emitters\\plasma_flame\\plasma_flame", "scenery"), 3.0),
        (("scenery\\emitters\\burning_flame_nondynamic\\burning_flame_nondynamic", "scenery"), 3.0),
    ];

    /// Kit objects that each show one feature, against the GL preview: an
    /// antenna (the scorpion's), a glow (the energy sword's), a light volume
    /// (the baton's), lightning and an effect (the monitor's tendril and
    /// glow rings), attached particle systems (every [`PARTICLE_OBJECTS`]
    /// object that shows them); and Active Camo (the cyborg). The control of
    /// each is the same frame with the feature off. The flag's cloth is not
    /// here: still air folds the kit's only flag flat (SF-H2CE; see
    /// [`ce_flag_cloth_steps_into_the_mesh`]).
    #[test]
    fn ce_object_features_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("ce_object_features_match_the_gl_preview: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("ce_object_features_match_the_gl_preview") else {
            return;
        };
        let at = |time: f32| move |options: &mut ShotOptions| options.time = time;
        let mut failures = Vec::new();
        let features: [((&str, &str), &str, f32); 5] = [
            (("vehicles\\scorpion\\scorpion", "vehicle"), "ce.antennas", 0.0),
            (("weapons\\energy sword\\energy sword", "weapon"), "ce.glows", 2.0),
            (("scenery\\baton\\baton", "scenery"), "ce.light_volumes", 0.0),
            (("characters\\monitor\\monitor", "biped"), "ce.lightning", 0.5),
            (("characters\\monitor\\monitor", "biped"), "ce.effects", 2.0),
        ];
        for (object, feature, time) in features {
            failures.extend(feature_gate(&source, gpu, object, &[feature], at(time), ce_object_scene).0);
        }
        // Attached particle systems (SF-H2CE): the steam jets' null model
        // (radius 0.014) put the fitted eye 0.03 from its emitter, the jet
        // out of view: 0 of 0 drawn in both pictures. Each candidate is
        // framed from at least `PARTICLE_EYE` (the effects gate's way with
        // a null model), and those whose particles show are gated; none
        // shown is a failure.
        let mut particles_gated = 0;
        for ((model, kind), time) in PARTICLE_OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let probe = shot_frame(&source, &shot, &ShotOptions::new(GameId::HaloCe));
            let (_, radius) = preview_center_radius(&probe.frame.preview);
            let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
            let scale = fit / fit.max(PARTICLE_EYE);
            let framed = move |options: &mut ShotOptions| {
                options.time = time;
                options.scale = Some(scale);
            };
            let (found, seen) = feature_gate(&source, gpu, (model, kind), &["ce.particle_systems"], framed, ce_object_scene);
            if !seen {
                // Neither ours nor the control is 50 pixels off the GL
                // picture: nothing to judge (a share of a near-empty
                // picture would only judge noise); a failed pipeline still
                // counts.
                eprintln!("NOTE {model}: no particle shows at t={time} from {:.2} wu (fit {fit:.3}): not gated", fit / scale);
                failures.extend(found.into_iter().filter(|why| why.contains("pipelines failed")));
                continue;
            }
            particles_gated += 1;
            failures.extend(found);
        }
        eprintln!("NOTE particle systems: {particles_gated} of {} objects gated", PARTICLE_OBJECTS.len());
        if particles_gated == 0 {
            failures.push("no candidate object shows its particle systems: the gate saw nothing".to_owned());
        }
        // Active Camo: the camo layer in place of the opaque one; the control
        // draws the frame uncamouflaged.
        let camo = |options: &mut ShotOptions| options.camo = true;
        let uncamouflaged = |frame: &ModelGpuFrame| {
            let mut plain = frame.clone();
            plain.active_camo = false;
            ce_object_scene(&plain)
        };
        failures.extend(feature_gate(&source, gpu, ("characters\\cyborg\\cyborg", "biped"), &[], camo, uncamouflaged).0);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// Halo CE's flag cloth (SW-CE's `move_ce_flags` port), checked where
    /// it goes rather than in pixels (SF-H2CE). The kit's only flag
    /// (`weapons\flag\flag`, its one `.flag` tag) hangs in still air folded
    /// flat against its pole: the last round's pixel gate read the GL
    /// picture, ours and the model with the loaded sheet all alike (0 pixels
    /// off each), as `gates/pixels.rs` says of the GL preview ("still air
    /// hangs it out of sight"). So the scene built with the object's
    /// features must hold, at the flag's vertices, the cloth a fresh
    /// `CeFlagField` steps to the frame (the GL preview's own simulation,
    /// with `particle_ground` as its ground); the model alone (the control)
    /// holds the loaded sheet, which must differ. The sheet's area as it
    /// hangs is printed: the method behind "out of sight".
    #[test]
    fn ce_flag_cloth_steps_into_the_mesh() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("ce_flag_cloth_steps_into_the_mesh: kit skipped (no Halo CE kit)");
            return;
        };
        let shot = Shot { model: "weapons\\flag\\flag".to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("weapon".to_owned()) };
        let mut options = ShotOptions::new(GameId::HaloCe);
        options.dropped = DROPPED.iter().filter(|feature| **feature != "ce.flags").map(|feature| (*feature).to_owned()).collect();
        options.time = 1.0;
        let frame = shot_frame(&source, &shot, &options).frame;
        let flags = &frame.preview.ce.flags;
        eprintln!("NOTE flag: {} flags", flags.len());
        assert!(!flags.is_empty(), "the flag weapon's flag");
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let ground = blam_sim::effects::particles::particle_ground(&frame.preview);
        let moved = blam_sim::objects::flags_halo1::CeFlagField::default().advance(flags, bones, ground, frame.time, frame.geometry_id);
        let mut expected = frame.preview.vertices.clone();
        for (first, cloth) in &moved {
            for (vertex, (position, normal)) in expected[*first..].iter_mut().zip(cloth) {
                vertex.position = *position;
                vertex.normal = *normal;
            }
        }
        let built = ce_object_scene_with_features(&frame).unwrap_or_else(|why| panic!("{why}"));
        let plain = ce_object_scene(&frame).unwrap_or_else(|why| panic!("{why}"));
        let expected = object_vertices(&expected).unwrap();
        assert!(*built.scene.meshes[0].desc.vertices == *expected.as_slice(), "the featured scene's mesh holds the stepped cloth");
        assert!(*plain.scene.meshes[0].desc.vertices != *expected.as_slice(), "the control (the model alone) holds the loaded sheet, not the cloth");
        // The sheet's area as it hangs: its batch's triangles over the
        // stepped places.
        let place = |index: u32| expected_place(&moved, &frame.preview.vertices, index as usize);
        let mut area = 0.0f32;
        for batch in frame.preview.batches.iter().filter(|batch| batch.permutation_name == "flag") {
            let indices = &frame.preview.indices[batch.index_start as usize..(batch.index_start + batch.index_count) as usize];
            for triangle in indices.as_chunks::<3>().0 {
                let [a, b, c] = triangle.map(place);
                let (ab, ac): ([f32; 3], [f32; 3]) = (std::array::from_fn(|k| b[k] - a[k]), std::array::from_fn(|k| c[k] - a[k]));
                let cross = [ab[1] * ac[2] - ab[2] * ac[1], ab[2] * ac[0] - ab[0] * ac[2], ab[0] * ac[1] - ab[1] * ac[0]];
                area += 0.5 * cross.iter().map(|k| k * k).sum::<f32>().sqrt();
            }
        }
        eprintln!("NOTE flag: the hanging sheet's area {area:.6} wu² (flat it would be about 0.1)");
    }

    /// Vertex `index`'s place with the stepped cloth over the loaded ones.
    fn expected_place(moved: &[blam_render::render::render_transparents_halo1::MovedFlag], vertices: &[RenderModelVertex], index: usize) -> [f32; 3] {
        for (first, cloth) in moved {
            if (*first..*first + cloth.len()).contains(&index) {
                return cloth[index - first].0;
            }
        }
        vertices.get(index).map_or([0.0; 3], |vertex| vertex.position)
    }

    /// One flare candidate: the object, the time it is shot at, the opened
    /// object's four inputs, and whether it is a null model framed from
    /// [`PARTICLE_EYE`] (as the particle systems' candidates are).
    struct FlareObject {
        object: (&'static str, &'static str),
        time: f32,
        inputs: Option<[f32; 4]>,
        framed: bool,
    }

    /// Kit objects whose `light` attachments name a lens flare (SW-SP),
    /// each shot where its light is lit (SW-H2CE: the last run read every
    /// one dark at t=0, "0 flare runs"; the tags, read with `blam-tag-shell
    /// export`, say why):
    /// - the landing beacons: the light's `primary scale` is `A out`, a
    ///   period-1 cosine (`function` 2) from the lower colour (red, blue) at
    ///   0 to black at 1, and it reads 1 at t=0. At t=0.7 the table's
    ///   cosine (0.7 of a cycle a second, `PERIODIC_RATE`·`PERIODIC_CYCLES`
    ///   / 1024) is near its trough: the light near its lower colour.
    /// - the banshee: its cockpit and wing lights' `A out` is `one` scaled
    ///   by input A (`scale function by` 1): black at rest, their upper
    ///   colour with the inputs at 1.
    /// - `light lens flare green`: no `primary scale` (it reads 1), green
    ///   both bounds, on a single-marker model (framed from afar).
    const FLARE_OBJECTS: [FlareObject; 4] = [
        FlareObject { object: ("scenery\\landing beacon\\landing beacon", "scenery"), time: 0.7, inputs: None, framed: false },
        FlareObject { object: ("scenery\\blue landing beacon\\blue landing beacon", "scenery"), time: 0.7, inputs: None, framed: false },
        FlareObject { object: ("vehicles\\banshee\\banshee", "vehicle"), time: 0.0, inputs: Some([1.0; 4]), framed: false },
        FlareObject { object: ("scenery\\light lens flare\\light lens flare green", "scenery"), time: 0.0, inputs: None, framed: true },
    ];

    /// The fewest pixels the flares must change for their gate to judge
    /// them.
    const MIN_FLARE_PIXELS: usize = 100;

    /// The share of `pixels` where `ours` is within [`TOLERANCE`] of `gl`.
    fn match_over(gl: &[u8], ours: &[u8], pixels: &[usize]) -> f64 {
        let within = |at: usize| gl[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE);
        pixels.iter().filter(|&&at| within(at)).count() as f64 / pixels.len().max(1) as f64
    }

    /// One object's flare gate: the GL preview's picture with its lights
    /// kept (every other CE feature dropped) against this frame with the
    /// flares (`ce_object_scene_with_features`, `bake_at`). Passes when at
    /// least [`DRAWN_MATCH`] of the drawn pixels match, and over the pixels
    /// the flares change (ours against the same frame without the flare
    /// stage, at least [`MIN_FLARE_PIXELS`]) ours match at least as well and
    /// the flare-less control does not, nor the picture from a camera turned
    /// 0.3 radians and moved aside ([`moved_camera`]). `Ok(false)` when the object draws no flare to judge
    /// (none lit, or all hidden), said.
    fn flare_gate(source: &blam_tags::tag_file_backends::TagSource, gpu: &Gpu, candidate: &FlareObject) -> Result<bool, Vec<String>> {
        let FlareObject { object: (model, kind), time, inputs, framed } = *candidate;
        let label = format!("{model} flares");
        let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
        let mut options = ShotOptions::new(GameId::HaloCe);
        options.dropped = DROPPED.iter().filter(|feature| **feature != "ce.lights").map(|feature| (*feature).to_owned()).collect();
        options.time = time;
        options.inputs = inputs;
        if framed {
            let probe = shot_frame(source, &shot, &ShotOptions::new(GameId::HaloCe));
            let (_, radius) = preview_center_radius(&probe.frame.preview);
            let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
            options.scale = Some(fit / fit.max(PARTICLE_EYE));
        }
        let loaded = shot_frame(source, &shot, &options);
        let frame = &loaded.frame;
        let built = ce_object_scene_with_features(frame).map_err(|why| vec![format!("{label}: the scene did not build: {why}")])?;
        built.bake_at(frame, SHOT_SIZE);
        let (runs, quads, left_out) = built.flares.as_ref().map_or((0, 0, 0), |flares| flares.feed.counts());
        eprintln!("NOTE {label}: {} lights, {runs} flare runs ({quads} sprites, {left_out} past the slots)", frame.preview.ce.lights.len());
        if quads == 0 {
            // Where each light stops (SW-H2CE): no flare, dark or first
            // person (no occlusion patch), or no sprite with alpha.
            let view = blam_sim::render::render_view::camera_view_frame(&frame.camera);
            let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
            for (index, light) in frame.preview.ce.lights.iter().enumerate() {
                let (outputs, colors) = frame.ce.state_of(light.object);
                let patch = light.occlusion_patch(&outputs, &colors, bones, &view).is_some();
                let sprites = light.sprites(&outputs, &colors, bones, &view, frame.time, 1.0).len();
                eprintln!("NOTE {label}: light {index}: flare {}, outputs {outputs:?}, lit (patch) {patch}, {sprites} sprites", light.flare.is_some());
            }
            eprintln!("NOTE {label}: no flare sprite at t={time}: not gated");
            return Ok(false);
        }
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let desc = ce_object_frame(frame.background);
        let mut off = desc.clone();
        off.stages.retain(|stage| stage.name != CE_OBJECT_FLARES_STAGE);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
        let gl = golden_pixels("ce_object_flares", &shot, &options, &ours);
        let (without, _) = draw_scene(gpu, &mut caches, &off, &built, &view);
        let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
        let (union, matched) = drawn_match(&gl, &ours, background);
        let drawn = matched as f64 / union.max(1) as f64;
        let tolerance = (TOLERANCE * 255.0).floor() as u8;
        let feature: Vec<usize> =
            (0..ours.len() / 4).filter(|&at| ours[at * 4..at * 4 + 4].iter().zip(&without[at * 4..at * 4 + 4]).any(|(x, y)| x.abs_diff(*y) > tolerance)).collect();
        let (on_match, off_match) = (match_over(&gl, &ours, &feature), match_over(&gl, &without, &feature));
        // The control: the camera turned 0.3 radians and its centre moved
        // 0.15 of the eye's distance along the view's right (F3-H2CE: the
        // last run's `light lens flare green`, a single marker at the orbit's
        // centre, kept its place under the turn alone, a screen-facing
        // sprite on the same pixels: the turned control matched 99.49%).
        let turned = moved_camera(frame);
        built.bake_at(&turned, SHOT_SIZE);
        let (control, _) = draw_scene(gpu, &mut caches, &desc, &built, &View::of_orbit(&turned.camera, SHOT_SIZE));
        built.bake_at(frame, SHOT_SIZE);
        let (control_union, control_matched) = drawn_match(&gl, &control, background);
        let control_drawn = control_matched as f64 / control_union.max(1) as f64;
        eprintln!(
            "NOTE {label}: {} draws, {} failed, errors {:?}; drawn {matched} of {union} ({:.2}%); the flares change {} pixels: ours {:.2}%, without them {:.2}%; turned and moved control {:.2}%",
            stats.draws,
            stats.pipelines_failed,
            stats.errors,
            100.0 * drawn,
            feature.len(),
            100.0 * on_match,
            100.0 * off_match,
            100.0 * control_drawn
        );
        if feature.len() < MIN_FLARE_PIXELS {
            eprintln!("NOTE {label}: the flares change only {} pixels, under {MIN_FLARE_PIXELS} (hidden or faint): not gated", feature.len());
            return Ok(false);
        }
        let mut failures = Vec::new();
        if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
            failures.push(format!("{label}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
        }
        if drawn < DRAWN_MATCH {
            failures.push(format!("{label}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
        }
        if on_match < DRAWN_MATCH {
            failures.push(format!("{label}: {:.2}% of the pixels the flares change match, under {:.0}%", 100.0 * on_match, 100.0 * DRAWN_MATCH));
        }
        if off_match >= DRAWN_MATCH {
            failures.push(format!("{label}: without the flares {:.2}% of their pixels match: the gate cannot tell them", 100.0 * off_match));
        }
        if control_drawn >= DRAWN_MATCH {
            failures.push(format!("{label}: the turned and moved control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control_drawn));
        }
        if failures.is_empty() { Ok(true) } else { Err(failures) }
    }

    /// `frame` from the flare gate's control camera: turned 0.3 radians
    /// about its centre, and the centre moved 0.15 of the eye's distance
    /// along the view's right, so even what sits at the orbit's centre (a
    /// screen-facing flare there keeps its pixels under a turn) leaves its
    /// place, by about a sixth of the picture's width.
    fn moved_camera(frame: &ModelGpuFrame) -> ModelGpuFrame {
        use blam_sim::camera::orbiting_camera::eye_position;
        let mut moved = frame.clone();
        let right = blam_sim::render::render_view::camera_view_frame(&frame.camera).right;
        let eye = eye_position(&frame.camera);
        let distance = eye.iter().zip(&frame.camera.center).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt();
        moved.camera.yaw += 0.3;
        for (centre, along) in moved.camera.center.iter_mut().zip(right) {
            *centre += along * 0.15 * distance;
        }
        moved
    }

    /// The object lights' lens flares (SW-SP, `draw_flares`) against the GL
    /// preview, on every [`FLARE_OBJECTS`] object that draws one (none is a
    /// failure: the gate would see nothing).
    #[test]
    fn ce_object_flares_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("ce_object_flares_match_the_gl_preview: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("ce_object_flares_match_the_gl_preview") else {
            return;
        };
        let (mut failures, mut gated) = (Vec::new(), 0);
        for candidate in &FLARE_OBJECTS {
            match flare_gate(&source, gpu, candidate) {
                Ok(true) => gated += 1,
                Ok(false) => {}
                Err(why) => {
                    gated += 1;
                    failures.extend(why);
                }
            }
        }
        eprintln!("NOTE flares: {gated} of {} objects gated", FLARE_OBJECTS.len());
        if gated == 0 {
            failures.push("no candidate object draws a lens flare: the gate saw nothing".to_owned());
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
