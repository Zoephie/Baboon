//! Halo 3's (and ODST's) object distortion on the wgpu renderer (OF-H3):
//! the GL preview's `begin_transparents` (`submit_distortions`) and
//! `apply_distortions` (`gen3/pipeline/stages.rs`, `finish.rs`), through the
//! shared distortion stages ([`crate::app::model_preview::next::effects::distortion`]).
//!
//! - **Accumulate.** When the frame draws its object's sprites and any of
//!   its particle systems bends the scene (`look.shader.distortion`), the GL
//!   clears its `RG16F` distortion target (the frame's size) and draws those
//!   systems into it (`SpriteStage::Distortions`), before the camo and the
//!   blended parts. Here: the effects layer's distortion materials (which
//!   answer `DISTORTION_ENTRY`, so the particle stage skips them) added
//!   into the shared distortion target at the frame's size
//!   ([`distortion_stage`]), placed before the first blended stage.
//! - **Apply.** After the last of the sprites drawn among the blended parts
//!   (`FartherThan(−∞)`), with the camo's light first when the camo drew
//!   with bloom (it leans as the scene does, so the bloom takes it out
//!   where it now lies), then the accumulation: the colour copied, then
//!   each pixel the distortions leaned reading the copy from where they
//!   leaned it (`distortion.frag`: `texelFetch` of the full-size target,
//!   so [`DistortionResolution::Full`]: the apply's bilinear read at a
//!   pixel's centre is that texel). Both clear to the half-float rest
//!   (`setup_targets_distortion`'s `0x00808000`) and subtract it, so a push
//!   rounds in the target as the game's does, and both read the copy
//!   bilinear and clamped (`draw_full_window_displacement`'s samplers). Until
//!   F7-DIST the GL cleared to 0 and read the copy nearest and repeating.
//! - **Place.** The wgpu frame draws its particle stage after the
//!   transparents and the shield impact (the featured frame's module doc),
//!   so the apply follows the particle stage: a shield impact under a
//!   distortion is bent here and not in the GL (the GL applies before
//!   `shield_impact`). Both on at once is the only case that differs.

use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::next::effects::distortion::{DistortionResolution, DistortionTargets, apply_shader, apply_stages, distortion_stage, distortion_target};
use crate::app::model_preview::next::gpu::targets::HDR_FORMAT;
use crate::app::model_preview::next::stages::{FrameDesc, StageDesc, TargetDesc, TargetRef};

/// The copy the apply reads (`scene_copy`): the accumulation's format.
const COPY_NAME: &str = "distortion scene copy";

/// Whether `frame` draws a distortion (`begin_transparents`): any of its
/// particle systems bends the scene. The frame must draw its sprites too
/// (`draws_object_sprites`, Game Shaders on), which the featured frame's
/// particles feature already says.
pub(in crate::app::model_preview) fn halo3_object_distorts(frame: &ModelGpuFrame) -> bool {
    frame.preview.particles.iter().any(|system| system.look.shader.distortion.is_some())
}

/// Where in `frame`'s stages the first stage named any of `names` is.
fn first_of(frame: &FrameDesc, names: &[&str]) -> Option<usize> {
    frame.stages.iter().position(|stage| names.contains(&stage.name))
}

/// The distortion's targets, stages and apply program into `frame` (module
/// doc), the camo's light bent too where the frame has one (the featured
/// frame's "camo light", when the camo draws with bloom). The targets go
/// after the frame's own, so call it after every other target is added
/// (the bloom's included).
pub fn add_halo3_distortion(frame: &mut FrameDesc) {
    let camo_light = frame.target_named("camo light");
    let distortion = TargetRef::Frame(frame.targets.len() as u32);
    frame.targets.push(distortion_target());
    let copy = TargetRef::Frame(frame.targets.len() as u32);
    frame.targets.push(TargetDesc { name: COPY_NAME, format: HDR_FORMAT, size: None });
    // `submit_distortions`: before the camo and the blended parts.
    let accumulate = first_of(frame, &["transparents behind camo", "camo behind", "transparents"]).unwrap_or(frame.stages.len());
    frame.stages.insert(accumulate, distortion_stage(distortion));
    // `apply_distortions`: after the sprites among the blended parts.
    let after = first_of(frame, &["particles"]).or_else(|| first_of(frame, &["transparents"])).map_or(frame.stages.len(), |at| at + 1);
    let mut applies: Vec<StageDesc> = Vec::new();
    if let Some(light) = camo_light {
        let [copied, applied] = apply_stages(&DistortionTargets { color: light, copy, distortion }, DistortionResolution::Full);
        applies.push(StageDesc { name: "fx distortion camo copy", ..copied });
        applies.push(StageDesc { name: "fx distortion camo apply", ..applied });
    }
    applies.extend(apply_stages(&DistortionTargets { color: TargetRef::Hdr, copy, distortion }, DistortionResolution::Full));
    for (offset, stage) in applies.into_iter().enumerate() {
        frame.stages.insert(after + offset, stage);
    }
    let shader = apply_shader(DistortionResolution::Full);
    if !frame.shaders.iter().any(|known| known.id() == shader.id()) {
        frame.shaders.push(shader);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::effects::distortion::{DISTORTION_ENTRY, DISTORTION_FORMAT};
    use crate::app::model_preview::next::games::halo3::object_features::{Halo3ObjectFeatures, halo3_featured_object_frame};
    use crate::app::model_preview::next::games::halo3::object_frame::CompositeSettings;
    use crate::app::model_preview::next::stages::StageKind;

    const SIZE: [u32; 2] = [800, 600];

    fn names(frame: &FrameDesc) -> Vec<&'static str> {
        frame.stages.iter().map(|stage| stage.name).filter(|name| !name.starts_with("halo3 bloom ")).collect()
    }

    /// The accumulate before the blended parts, the copy and apply after
    /// the particles, before the bloom; the targets after the frame's
    /// own, the copy in the accumulation's format, the program in the
    /// frame. Control: the frame without it has none of them.
    #[test]
    fn the_distortion_takes_the_gl_places() {
        let features = Halo3ObjectFeatures { particles: true, bloom: true, ..Halo3ObjectFeatures::default() };
        let plain = halo3_featured_object_frame(&features, &CompositeSettings::default(), [0.0; 3], SIZE);
        let mut frame = plain.clone();
        add_halo3_distortion(&mut frame);
        assert_eq!(names(&frame), ["albedo", "static lighting", "fx distortion", "transparents", "particles", "fx distortion copy", "fx distortion apply", "composite"]);
        let first_bloom = frame.stages.iter().position(|stage| stage.name.starts_with("halo3 bloom ")).unwrap();
        let apply = frame.stages.iter().position(|stage| stage.name == "fx distortion apply").unwrap();
        assert!(apply < first_bloom, "the bloom takes the bent scene");
        let at = |name: &str| frame.target_named(name).unwrap();
        assert_eq!(at("fx distortion"), TargetRef::Frame(plain.targets.len() as u32));
        assert_eq!(frame.targets[plain.targets.len()].format, DISTORTION_FORMAT);
        assert_eq!(frame.targets[plain.targets.len() + 1].format, HDR_FORMAT);
        let accumulate = &frame.stages[2];
        assert_eq!(accumulate.entry, DISTORTION_ENTRY);
        let StageKind::FullScreen(id) = frame.stages[apply].kind else { panic!("full screen") };
        assert!(frame.shaders.iter().any(|shader| shader.id() == id));
        assert_eq!(frame.stages[apply].targets.color, [TargetRef::Hdr]);
        assert!(!names(&plain).iter().any(|name| name.starts_with("fx distortion")), "the control");
    }

    /// With camo and bloom the camo's light is bent first, then the scene;
    /// the accumulate goes before the camo's stages.
    #[test]
    fn the_camo_light_is_bent_before_the_scene() {
        let features = Halo3ObjectFeatures { particles: true, bloom: true, camo: true, ..Halo3ObjectFeatures::default() };
        let mut frame = halo3_featured_object_frame(&features, &CompositeSettings::default(), [0.0; 3], SIZE);
        add_halo3_distortion(&mut frame);
        let at = |name: &str| frame.stages.iter().position(|stage| stage.name == name).unwrap();
        assert!(at("fx distortion") < at("transparents behind camo"));
        assert!(at("fx distortion camo apply") < at("fx distortion apply"));
        assert_eq!(frame.stages[at("fx distortion camo apply")].targets.color, [frame.target_named("camo light").unwrap()]);
    }
}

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
/// (`View::from_model_camera`) is the clip offset's share: 0 for this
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
mod gate {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::super::object_features::halo3_object_particles;
    use super::super::object_volumes::sprite_gate::{Attached, SpriteCase, run_sprite_cases_split, with_particle_stage};
    use super::*;
    use crate::app::model_preview::common::camera::eye_position;
    use crate::app::model_preview::common::view::camera_view_frame;
    use crate::app::model_preview::gen3::pipeline::SKIP_DISTORTION_APPLY;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, oracle, shoot};
    use crate::app::model_preview::next::camera::View;
    use crate::app::model_preview::next::effects::layer::EffectsLayer;
    use crate::app::model_preview::next::effects::material::distorts;
    use crate::app::model_preview::next::harness::gl_oracle::from_goldens;
    use crate::core::game::GameId;
    use crate::core::source::TagSource;

    fn nothing(_: &ModelGpuFrame) -> Vec<String> {
        Vec::new()
    }

    fn attach(built: &mut super::super::object_frame::Halo3ObjectScene, frame: &ModelGpuFrame) -> Result<Attached, String> {
        let set = halo3_object_particles(frame).ok_or_else(|| "the object has no particle systems".to_owned())?;
        let view = View::from_model_camera(&frame.camera, SHOT_SIZE);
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

    /// Puts the GL preview's `apply_distortions` back when dropped.
    struct ApplyRestored;

    impl Drop for ApplyRestored {
        fn drop(&mut self) {
            SKIP_DISTORTION_APPLY.with(|skip| skip.set(false));
        }
    }

    /// The GL picture without the distortion: the same shot with
    /// `apply_distortions` left out ([`SKIP_DISTORTION_APPLY`]; the shimmer
    /// draws nothing else), live only: a blessing run would file it under
    /// the shot's own key, and recorded pictures have none.
    fn gl_without_the_distortion(source: &TagSource, shot: &Shot, options: &ShotOptions) -> Option<Vec<u8>> {
        if from_goldens() || oracle::blessing() {
            return None;
        }
        SKIP_DISTORTION_APPLY.with(|skip| skip.set(true));
        let _restored = ApplyRestored;
        Some(shoot(source, &[(shot.clone(), options.clone())]).remove(0).pixels)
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
