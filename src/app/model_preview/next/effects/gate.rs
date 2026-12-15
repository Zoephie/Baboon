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

use super::layer::{EffectsLayer, particle_stage};
use super::systems::ParticleSet;
use crate::app::model_preview::common::camera::{PERSPECTIVE_FOV_Y, preview_center_radius};
use crate::app::model_preview::common::view::camera_view_frame;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::gen3::probe::gen3_lighting_constants;
use crate::app::model_preview::harness::kit::kit_source;
use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::object_frame::{CompositeSettings, composite_stage, halo3_object_frame, halo3_object_scene};
use crate::app::model_preview::next::games::halo3::shaders::Halo3Shaders;
use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
use crate::app::model_preview::next::harness::device;
use crate::app::model_preview::next::harness::shot::shoot_into;
use crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM;
use crate::app::model_preview::next::scene::{Scene, VisibleSet};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{FrameDesc, FrameStats, run_frame};
use crate::app::model_preview::common::grid::particle_ground;
use crate::core::game::GameId;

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

fn compare_object(gpu: &Gpu, source: &crate::core::source::TagSource, model: &str) -> Result<Outcome, String> {
    let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("effect_scenery".to_owned()) };
    let mut options = ShotOptions::new(GameId::Halo3);
    options.no_prt = true;
    options.time = TIME;
    // A system's detail is nothing at its place and past 20 wu (unset LOD),
    // and the fit puts the eye 1.1·r / tan(fov / 2) from the focus: a null
    // model's radius is a hundredth of a unit, the eye inside the emitter.
    // Zoomed out to EYE_DISTANCE from a focus two units up the plume.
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
                materials: built.materials.iter().map(|(_, material)| crate::app::model_preview::next::scene::MaterialEntry { passes: material.clone() }).collect(),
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
    let view = View::from_model_camera(&frame.camera, SHOT_SIZE);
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
    let (control, _) = draw_scene(gpu, &mut caches, &desc, &scene, &visible, &View::from_model_camera(&turned.camera, SHOT_SIZE));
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
