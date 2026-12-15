//! Halo 4's particles on the wgpu object frame (SW-H4b): the GL preview's
//! object sprites (`Gen3State::draw_sprites` with `H4Game::draw_own_sprite`'s
//! `Gen3Sprite::System`, `c_particle_emitter_gpu::render`, X360 0x82A88A30,
//! MCC 0x1408E5560) through FX's two paths, as FX-4's object gate draws them
//! (`effects::halo4_material`'s `halo4_effect_particles_match_the_gl_preview`):
//! the gen3 quads of `effects::layer` for systems without a material of
//! their own, Halo 4's own materials (`H4ParticleParts`) for the rest, in one
//! particle stage over the accumulation, the scene's depth attached read
//! only for the soft fade.
//!
//! - **The set** ([`h4_object_particle_set`]): the preview's systems at the
//!   identity, its owners' function values, pose, ground, lighting constants
//!   and load, run to the frame's time from its eye (the GL preview's
//!   particle field, `effects::gate`'s `frame_set`).
//! - **Each bake** runs the set to the frame's time from its eye (a time
//!   before the last starts afresh, as the GL preview's field does) and
//!   hands every own-material slot the frame's values (the view's matrices,
//!   the engine's globals by `h4_frame_values`, the owner's functions).
//! - **Order** (`Gen3State::draw`): the sprites not drawn among the blended
//!   parts draw after the shield, before the bloom; here the whole stage
//!   draws there `[inferred: a sprite farther than a blended part draws
//!   before it in the GL preview; one stage draws one entry, so they are not
//!   interleaved: the level's same limit, `games::halo4::effects`]`.
//!
//! Not carried: a gen3 quad system's corners are kept per view by the
//! layer's `SetFeed`, so a bake at a later time from the same view keeps
//! the earlier corners until the view moves (Halo 4's own-material slots
//! are rebuilt: `H4Feed::invalidate`); the lead's line in notes-sw-h4b.md.
//! Light volumes and point-to-point tracers draw in this stage too
//! (`super::object_strips`, S2-H4); cheap emitters and gen3 strips are not
//! drawn (their GL steps are not ported).

use std::collections::HashMap;

use super::shaders::H4Shaders;
use crate::app::model_preview::common::view::camera_view_frame;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::gen3::frame_values::{camera_to_world, view_projection};
use crate::app::model_preview::gen3::probe::gen3_lighting_constants;
use crate::app::model_preview::h4::lighting::h4_frame_values;
use crate::app::model_preview::next::cache::shaders::ShaderCache;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::effects::halo4_material::H4ParticleParts;
use crate::app::model_preview::next::effects::layer::{EffectsLayer, particle_stage};
use crate::app::model_preview::next::effects::systems::ParticleSet;
use crate::app::model_preview::next::games::halo4::materials::H4ObjectValues;
use crate::app::model_preview::next::scene::Scene;
use crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM;
use crate::app::model_preview::next::stages::{StageDesc, TargetRef};

/// The owners' function values the set's systems read.
fn owner_values(frame: &ModelGpuFrame) -> HashMap<u8, FunctionValues> {
    frame.preview.particles.iter().filter_map(|system| frame.function_values_of_object(system.object).map(|values| (system.object, values.clone()))).collect()
}

/// The object's particle systems as one set at the identity, run as the
/// GL preview runs them for `frame` (module doc). `None` without systems.
pub(in crate::app::model_preview) fn h4_object_particle_set(frame: &ModelGpuFrame) -> Option<ParticleSet> {
    if frame.preview.particles.is_empty() {
        return None;
    }
    let mut set = ParticleSet::new("halo4 object".to_owned(), frame.preview.particles.clone(), IDENTITY_TRANSFORM);
    set.values = owner_values(frame);
    set.set_shown(frame.shown.list(crate::app::model_preview::common::features::paths::PARTICLES));
    set.ground = crate::app::model_preview::common::grid::particle_ground(&frame.preview);
    set.lighting = gen3_lighting_constants(frame);
    set.bones.clone_from(&frame.bones);
    set.load = frame.geometry_id;
    set.advance_to(frame.time, camera_view_frame(&frame.camera).eye);
    Some(set)
}

/// The particles' stage: over the accumulation, the scene's depth read only.
pub fn object_particle_stage() -> StageDesc {
    particle_stage(TargetRef::Hdr, TargetRef::Depth)
}

/// The object's particles in its scene: the layer's quads and the Halo 4
/// own-material slots.
pub struct H4ObjectParticles {
    pub layer: EffectsLayer,
    pub parts: H4ParticleParts,
}

impl H4ObjectParticles {
    /// `frame`'s particles attached to `scene`, sized from its camera, the
    /// own-material passes translated through `shaders` for `depth`, their
    /// soft fade reading the scene's depth. `None` (said in `notes`) without
    /// systems or with none drawn.
    pub(in crate::app::model_preview) fn attach(frame: &ModelGpuFrame, scene: &mut Scene, shaders: &mut H4Shaders, depth: DepthConvention, notes: &mut Vec<String>) -> Option<Self> {
        let set = h4_object_particle_set(frame)?;
        // The view sizes and sorts the slots from the load's eye; its pixel
        // size plays no part (a set's quads follow the view's frame alone).
        let view = View::from_model_camera(&frame.camera, [1, 1]);
        let layer = EffectsLayer::attach(vec![set], scene, &view, Some(TargetRef::Depth));
        let parts = H4ParticleParts::attach(&layer, scene, shaders, &view, Some(TargetRef::Depth), depth);
        notes.extend(layer.notes.iter().cloned());
        notes.extend(parts.notes.iter().cloned());
        notes.push(format!("particles: {:?}, {:?}", layer.counts, parts.counts));
        if layer.instances().is_empty() && parts.instances().is_empty() {
            notes.push("no particle system draws".to_owned());
            return None;
        }
        Some(Self { layer, parts })
    }

    /// Every drawn slot's instance, whole.
    pub fn instances(&self) -> Vec<(u32, f32)> {
        let mut instances = self.layer.instances();
        instances.extend(self.parts.instances());
        instances
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        self.parts.register(cache);
    }

    /// The set run to `frame`'s time from its eye, and every own-material
    /// slot's values for `frame` drawn at `size` (module doc).
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        let eye = camera_view_frame(&frame.camera).eye;
        for feed in &self.layer.feeds {
            feed.with_set(|set| {
                set.values = owner_values(frame);
                // Only the shown permutations' systems draw (the GL
                // preview's `draw_system`): Spartan armor effects sit on the
                // `armor_fx` region's markers, which a variant naming no
                // permutation the render model has leaves off.
                set.set_shown(frame.shown.list(crate::app::model_preview::common::features::paths::PARTICLES));
                set.bones.clone_from(&frame.bones);
            });
            // Through the feed, which drops the quads it kept for the last
            // view: a still camera would otherwise keep the first frame's.
            feed.advance_to(frame.time, eye);
        }
        for feed in &self.parts.feeds {
            feed.invalidate();
        }
        let size = size.map(|side| side as i32);
        let (view_projection, camera_to_world) = (view_projection(&frame.camera), camera_to_world(frame));
        for material in self.parts.materials() {
            let globals = material.uniform_names().into_iter().filter_map(|name| h4_frame_values(frame, name, size, 0.0).map(|value| (name.to_owned(), value))).collect();
            material.set_object(H4ObjectValues {
                view_projection,
                camera_to_world,
                globals,
                time: frame.time,
                owner: material.object(),
                functions: frame.function_values_of_object(material.object()).cloned(),
                ..H4ObjectValues::default()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::stages::{DrawOrder, PassFilter};

    /// The particles draw over the accumulation, tested against the scene's
    /// depth attached read only (the soft fade samples it), far to near,
    /// the particle tag alone (the control: the object's tag is not it).
    #[test]
    fn the_object_particles_draw_over_the_accumulation() {
        let stage = object_particle_stage();
        assert_eq!(stage.targets.color, [TargetRef::Hdr]);
        assert_eq!(stage.targets.depth, Some(TargetRef::Depth));
        assert!(stage.depth_read_only);
        assert_eq!(stage.order, DrawOrder::BackToFront);
        assert_eq!(stage.select.pass, PassFilter::Transparent);
        assert_ne!(stage.select.tags, crate::app::model_preview::next::scene::DrawableTags::OBJECT);
    }
}
