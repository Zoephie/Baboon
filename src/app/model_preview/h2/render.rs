//! Halo 2's hooks into the dx9 pipeline, and its state for each slot.

use crate::app::model_preview::dx9::draw::Dx9Batches;
use eframe::glow::{self, HasContext as _};

use crate::app::model_preview::cloth::ClothGame;
use crate::app::model_preview::common::features::paths;
use crate::app::model_preview::common::slots::GameSlots;
use crate::app::model_preview::common::sprites::{draw_sprite_quad, draw_sprite_quad_colored};
use crate::app::model_preview::dx9::binds::Dx9Binds;
use crate::app::model_preview::dx9::passes::Dx9Layer;
use crate::app::model_preview::dx9::pipeline::Dx9Game;
use crate::app::model_preview::dx9::sprites::Dx9Sprites;
use crate::app::model_preview::gen3::pipeline::gen3_set_blend;
use crate::app::model_preview::gen3::shaders::Gen3Blend;
use crate::app::model_preview::gl::pass_state::PassState;
use crate::app::model_preview::renderer::FrameCx;
use super::lights::AttachmentDraw;
use super::prt::H2Binds;
use super::slot::H2Slot;
use crate::app::model_preview::common::sprite_gl::{draw_flare_sprites, sprite_occlusion};

/// Halo 2's own part of the dx9 shading: its cloth, its gel lights' maps,
/// its light volumes, liquids and contrails, and its flares.
#[derive(Default)]
pub(in crate::app::model_preview) struct H2Game {
    slots: GameSlots<H2Slot>,
    /// The bloom's targets and programs, made on first use; `Some(Err)`
    /// once making them failed, so a driver that cannot is not asked again
    /// and the panel can say why.
    bloom: Option<Result<super::bloom::H2Bloom, String>>,
}

impl Dx9Game for H2Game {
    fn binds(&self) -> &dyn Dx9Binds {
        &H2Binds
    }

    /// A slot that took another model, a Halo CE or gen3 one included, or
    /// this one again with Game Shaders turned off, lets go of the last
    /// one's sprite maps and gels: they were deleted only when the slot next
    /// synced a different Halo 2 geometry.
    unsafe fn slot_released(&mut self, gl: &glow::Context, slot: usize) {
        if let Some(h2) = self.slots.held_mut(slot) {
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            unsafe { h2.release_textures(gl) };
        }
    }

    /// `cloth_update`, before anything draws the cloth's vertices; then the
    /// sprites' maps.
    unsafe fn prepare(&mut self, cx: &mut FrameCx<'_>) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            if cx
                .frame
                .preview
                .cloth
                .first()
                .is_some_and(|cloth| cloth.game() == ClothGame::Halo2)
            {
                cx.core.move_cloth(cx.gl, cx.frame, cx.slot);
            }
            let h2 = self.slots.of(cx.slot, cx.core.slot_uploads(cx.slot));
            if cx.core.draws_object_sprites(cx.frame) {
                h2.sync_textures(cx.gl, cx.frame);
            }
        }
    }

    /// `sub_6C18F0`'s shield shaders, each while its value is above nothing:
    /// `object_overshield_amount` is the vitality past 1.
    unsafe fn shields(&mut self, cx: &mut FrameCx<'_>, order: &[usize]) {
        let frame = cx.frame;
        let value = |name: &str| {
            frame
                .function_values
                .as_ref()
                .and_then(|values| values.get(name))
                .copied()
                .unwrap_or(0.0)
        };
        for (layer, name) in [
            (Dx9Layer::ShieldDamaged, "current_shield_damage"),
            (Dx9Layer::Overshield, "object_overshield_amount"),
        ] {
            if value(name) > 0.0 {
                // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
                unsafe {
                    cx.core
                        .draw_dx9_layer(cx.gl, Dx9Batches { frame, slot: cx.slot, order }, layer, None, &H2Binds)
                };
            }
        }
    }

    /// `rasterizer_postprocess_scene`'s bloom over the finished frame.
    unsafe fn bloom(&mut self, cx: &mut FrameCx<'_>, order: Vec<usize>) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            PassState::new()
                .use_program(cx.core.program)
                .bind_vertex_array(cx.core.slots[cx.slot].vertex_array)
                .apply(cx.gl);
            super::bloom::draw_h2_bloom(cx.core, &mut self.bloom, cx.gl, cx.frame, cx.slot, &order);
        }
    }

    /// `render_lights`' sphere lights, then the gel lights with their maps.
    unsafe fn lights(&mut self, cx: &mut FrameCx<'_>, order: &[usize]) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            super::lighting::draw_h2_point_lights(cx.core, cx.gl, cx.frame, cx.slot, order);
            let h2 = self.slots.of(cx.slot, cx.core.slot_uploads(cx.slot));
            let gels = h2.gels(cx.gl, cx.frame);
            super::lighting::draw_h2_gel_lights(cx.core, cx.gl, cx.frame, cx.slot, order, gels);
        }
    }

    /// The light volumes, liquids and contrails, under the widgets' depth
    /// state.
    unsafe fn draw_before_antennas(&mut self, cx: &mut Dx9Sprites<'_>) {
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
        let camera = &frame.camera;
        let h2 = self.slots.of(slot, uploads);
        let values = |object: u8| frame.function_values_of_object(object);
        h2.contrails
            .advance(&frame.preview.h2.contrails, values, bones, frame.time, frame.geometry_id);
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let volumes = frame
                .preview
                .h2
                .light_volumes
                .iter()
                .zip(&h2.textures.light_volumes);
            for (index, (at, textures)) in volumes.enumerate() {
                if !frame.shown.is(paths::H2_LIGHT_VOLUMES, index) {
                    continue;
                }
                let values = frame.function_values_of_object(at.object);
                let onset = cx.onsets.of(at.object, at.scale_name(), values, frame.time);
                for (volume, texture) in at.volumes().iter().zip(textures) {
                    let Some(texture) = texture else {
                        continue;
                    };
                    gl.bind_texture(glow::TEXTURE_2D, Some(*texture));
                    gen3_set_blend(
                        gl,
                        if volume.fuzzy() {
                            Gen3Blend::Additive
                        } else {
                            Gen3Blend::PreMultiplied
                        },
                    );
                    let colors = frame.change_colors_of_object(at.object);
                    let draw = AttachmentDraw {
                        values,
                        change_colors: &colors,
                        bones,
                        view,
                        time: frame.time,
                        onset,
                    };
                    let quads = &mut h2.scratch.volume_quads;
                    at.quads(volume, draw, quads);
                    for quad in quads.iter() {
                        draw_sprite_quad(gl, flares, camera, quad.corners, quad.color);
                    }
                }
            }
            let liquids = frame.preview.h2.liquids.iter().zip(&h2.textures.liquids);
            for (index, (at, textures)) in liquids.enumerate() {
                if !frame.shown.is(paths::H2_LIQUIDS, index) {
                    continue;
                }
                let values = frame.function_values_of_object(at.object);
                for (arc, texture) in at.arcs().iter().zip(textures) {
                    let Some(texture) = texture else {
                        continue;
                    };
                    gl.bind_texture(glow::TEXTURE_2D, Some(*texture));
                    gen3_set_blend(gl, Gen3Blend::PreMultiplied);
                    let scratch = &mut h2.scratch.liquid;
                    at.quads(arc, values, bones, view, frame.time, scratch);
                    for quad in &scratch.quads {
                        draw_sprite_quad(gl, flares, camera, quad.corners, quad.color);
                    }
                }
            }
            let contrails = frame
                .preview
                .h2
                .contrails
                .iter()
                .zip(&h2.textures.contrails);
            let quads = &mut h2.scratch.contrail_quads;
            for (index, (at, textures)) in contrails.enumerate() {
                if !frame.shown.is(paths::H2_CONTRAILS, index) {
                    continue;
                }
                let image = h2.contrails.image(index, at);
                let Some(texture) = textures.get(image).copied().flatten() else {
                    continue;
                };
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gen3_set_blend(gl, at.blend());
                let colors = frame.change_colors_of_object(at.object);
                h2.contrails.quads(index, at, view, &colors, quads);
                // Each corner in its own colour, as the vertex builder writes
                // one per vertex: the ends fade and the states blend along it.
                for quad in quads.iter() {
                    draw_sprite_quad_colored(gl, flares, camera, quad.corners, quad.colors);
                }
            }
        }
    }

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
        let camera = &frame.camera;
        let h2 = self.slots.of(slot, uploads);
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            for (index, at) in frame.preview.h2.flares.iter().enumerate() {
                if !frame.shown.is(paths::H2_FLARES, index) {
                    continue;
                }
                let occlusion = match at.occlusion_patches(bones, view) {
                    None => [1.0; 2],
                    Some((outer, inner)) => {
                        let Some(outer) = sprite_occlusion(gl, flares, camera, view, &outer) else {
                            continue;
                        };
                        let inner = inner.map_or(Some(1.0), |inner| {
                            sprite_occlusion(gl, flares, camera, view, &inner)
                        });
                        [outer * inner.unwrap_or(0.0), outer]
                    }
                };
                let values = frame.function_values_of_object(at.object);
                let colors = frame.change_colors_of_object(at.object);
                let onset = cx.onsets.of(at.object, at.scale_name(), values, frame.time);
                let draw = AttachmentDraw {
                    values,
                    change_colors: &colors,
                    bones,
                    view,
                    time: frame.time,
                    onset,
                };
                let sprites = &mut h2.scratch.flare_sprites;
                at.sprites(draw, occlusion, sprites);
                let Some(textures) = h2.textures.flares.get(index) else {
                    continue;
                };
                draw_flare_sprites(gl, flares, camera, view, sprites, textures);
            }
        }
    }

    #[cfg(all(test, any(target_os = "macos", windows)))]
    fn each_simulation(
        &self,
        slot: usize,
        uploads: u64,
        visit: &mut dyn FnMut(&str, &dyn std::fmt::Debug),
    ) {
        if let Some(h2) = self.slots.current(slot, uploads) {
            visit("h2_contrails", &h2.contrails);
        }
    }
}
