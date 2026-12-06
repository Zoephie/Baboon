//! Halo CE's hooks into the dx9 pipeline, and its state for each slot.

use crate::app::model_preview::dx9::draw::Dx9Batches;
use crate::app::model_preview::common::slots::GameSlots;
use crate::app::model_preview::common::view::ViewFrame;
use crate::app::model_preview::dx9::binds::Dx9Binds;
use crate::app::model_preview::dx9::passes::Dx9Layer;
use crate::app::model_preview::dx9::pipeline::Dx9Game;
use crate::app::model_preview::dx9::sprites::Dx9Sprites;
use crate::app::model_preview::renderer::FrameCx;
use crate::app::model_preview::{frame::ModelGpuFrame, renderer::RenderCore};
use super::draw::{
    CeEffectGl, advance_ce_effects, ce_groups, ce_has_groups,
    ce_sorts_transparents, draw_ce_group, draw_ce_transparents,
};
use super::lights::CePointBinds;
use super::slot::CeSlot;
use crate::app::model_preview::common::sprite_gl::{draw_flare_sprites, sprite_occlusion};
use crate::app::model_preview::common::lazy::Tried;
use eframe::glow::{self, HasContext as _};

/// Halo CE's own part of the dx9 shading: its flags and effects, its
/// transparents in the order the game sorts them, its effects' groups and
/// its lights' flares.
#[derive(Default)]
pub(in crate::app::model_preview) struct CeGame {
    slots: GameSlots<CeSlot>,
    /// The `effect` shader's program, made on first use.
    effect_gl: Tried<CeEffectGl>,
    /// Its passes' point lights.
    points: CePointBinds,
}

impl CeGame {
    /// Whether a played event effect still ran in `slot`, for its
    /// `uploads`th model, when its last frame stepped the effects.
    pub(in crate::app::model_preview) fn events_running(&self, slot: usize, uploads: u64) -> bool {
        self.slots
            .current(slot, uploads)
            .is_some_and(|ce| ce.events_running)
    }
}

impl Dx9Game for CeGame {
    fn binds(&self) -> &dyn Dx9Binds {
        &self.points
    }

    /// A slot that took another model, an H2 or H3 one included, lets go of
    /// this one's sprite sheets and maps: they were deleted only when the
    /// slot next took a Halo CE geometry.
    unsafe fn slot_released(&mut self, gl: &glow::Context, slot: usize) {
        if let Some(ce) = self.slots.held_mut(slot) {
            unsafe { ce.release_textures(gl) };
        }
    }

    unsafe fn prepare(&mut self, cx: &mut FrameCx<'_>) {
        unsafe {
            let (gl, frame, slot) = (cx.gl, cx.frame, cx.slot);
            self.points.now = None;
            let ce = self.slots.of(slot, cx.core.slot_uploads(slot));
            if !frame.preview.ce.flags.is_empty() {
                move_ce_flags(cx.core, gl, frame, slot, ce);
            }
            // Halo CE's effects advance once a frame, here, before anything
            // draws or lights by them.
            ce.frame_lights.clear();
            // Set again if this frame steps effects and a played one runs on.
            ce.events_running = false;
            if !frame.preview.ce.effects.is_empty() {
                let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
                advance_ce_effects(ce, frame, bones);
                ce.frame_lights = ce.simulations.particles.lights(&frame.preview.ce.effects);
                let made: Vec<super::lights::CeLight> =
                    ce.frame_lights.iter().map(|(_, _, light)| light.clone()).collect();
                if !made.is_empty() {
                    self.points.now = Some(frame.ce_point_lights_with(&made));
                }
            }
            // Before anything draws: the transparents and the sprites both
            // draw the effects' groups.
            if cx.core.draws_object_sprites(frame) {
                ce.sync_textures(gl, frame);
            } else {
                ce.release_textures(gl);
            }
        }
    }

    /// Halo CE's renderer has no bloom: only the remaster's does.
    unsafe fn bloom(&mut self, _cx: &mut FrameCx<'_>, _order: Vec<usize>) {}

    /// `render_transparent_geometry`'s sort, when the batches carry it;
    /// else the layer.
    unsafe fn transparents(&mut self, cx: &mut FrameCx<'_>, order: &[usize]) {
        unsafe {
            if ce_sorts_transparents(cx.frame) {
                let ce = self.slots.of(cx.slot, cx.core.slot_uploads(cx.slot));
                draw_ce_transparents(
                    cx.core,
                    cx.gl,
                    cx.frame,
                    cx.slot,
                    ce,
                    &mut self.effect_gl,
                    &self.points,
                );
            } else {
                cx.core.draw_dx9_layer(
                    cx.gl,
                    Dx9Batches { frame: cx.frame, slot: cx.slot, order },
                    Dx9Layer::Transparent,
                    None,
                    &self.points,
                );
            }
        }
    }

    /// The effects' groups, when the transparents did not sort them in.
    unsafe fn draw_own_sprites(&mut self, cx: &mut Dx9Sprites<'_>) {
        let Dx9Sprites {
            gl,
            frame,
            flares,
            view,
            bones,
            program,
            slot,
            uploads,
            ..
        } = *cx;
        if !ce_has_groups(&frame.preview) || ce_sorts_transparents(frame) {
            return;
        }
        let ce = self.slots.of(slot, uploads);
        unsafe {
            for group in ce_groups(gl, ce, frame, bones, view) {
                draw_ce_group(
                    gl,
                    &mut self.effect_gl,
                    program,
                    flares,
                    ce,
                    &frame.camera,
                    group,
                );
            }
            gl.use_program(Some(flares.program));
            gl.bind_vertex_array(Some(flares.vertex_array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(flares.buffer));
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
        }
    }

    /// The lights' flares, and those of the lights the effects make.
    unsafe fn draw_flares(&mut self, cx: &mut Dx9Sprites<'_>) {
        let Dx9Sprites {
            gl,
            frame,
            flares,
            view,
            bones,
            slot,
            uploads,
            ..
        } = *cx;
        let view: &ViewFrame = view;
        let camera = &frame.camera;
        let ce = self.slots.of(slot, uploads);
        // One light's flare: its occlusion asked for first, then drawn with
        // `textures` where it has them.
        let flare = |light: &super::lights::CeLight,
                     textures: Option<&[Option<glow::NativeTexture>]>| {
            let (outputs, colors) = frame.ce.state_of(light.object);
            let Some(patch) = light.occlusion_patch(&outputs, &colors, bones, view) else {
                return;
            };
            let Some(occlusion) = light.flare_seen(|| unsafe {
                sprite_occlusion(gl, flares, camera, view, &patch)
            }) else {
                return;
            };
            let sprites = light.sprites(&outputs, &colors, bones, view, frame.time, occlusion);
            let Some(textures) = textures else {
                return;
            };
            unsafe { draw_flare_sprites(gl, flares, camera, view, &sprites, textures) };
        };
        for (index, light) in frame.preview.ce.lights.iter().enumerate() {
            flare(light, ce.textures.light_flares.get(index).map(Vec::as_slice));
        }
        for (effect, def, light) in &ce.frame_lights {
            let textures = ce
                .textures
                .effect_flares
                .get(effect)
                .and_then(|lights| lights.get(*def))
                .map(Vec::as_slice);
            flare(light, textures);
        }
    }

    #[cfg(all(test, any(target_os = "macos", windows)))]
    fn each_simulation(
        &self,
        slot: usize,
        uploads: u64,
        visit: &mut dyn FnMut(&str, &dyn std::fmt::Debug),
    ) {
        if let Some(ce) = self.slots.current(slot, uploads) {
            ce.simulations.each(visit);
        }
    }
}

/// `flag_render_proper` builds its mesh from where the sheet is now.
pub(in crate::app::model_preview) unsafe fn move_ce_flags(
    core: &mut RenderCore,
    gl: &glow::Context,
    frame: &ModelGpuFrame,
    slot: usize,
    ce: &mut CeSlot,
) {
    let uploaded = &mut core.slots[slot];
    let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
    let ground = ce.ground(&frame.preview);
    let written = ce
        .simulations
        .flags
        .advance(&frame.preview.ce.flags, bones, ground, frame.time, frame.geometry_id);
    for (first, moved) in written {
        let moved = moved
            .into_iter()
            .map(|(position, normal)| (position, normal, None));
        unsafe { uploaded.rewrite_vertices(gl, frame, first, moved) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether played event effects run on is kept by slot, for the model
    /// the slot holds: another slot, or the slot's next model, has none
    /// running, so no closed model or other view keeps the viewport drawing.
    #[test]
    fn running_events_are_kept_by_slot_and_go_with_its_model() {
        let mut game = CeGame::default();
        assert!(!game.events_running(0, 1), "nothing has run");
        game.slots.of(0, 1).events_running = true;
        assert!(game.events_running(0, 1));
        assert!(!game.events_running(1, 1), "another slot");
        assert!(!game.events_running(0, 2), "the slot's next model");
        game.slots.of(0, 2);
        assert!(!game.events_running(0, 2), "taking the next model starts over");
        assert!(!game.events_running(0, 1));
    }
}
