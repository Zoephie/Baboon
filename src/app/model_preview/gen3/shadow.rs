//! What Reach's and Halo 4's object self shadows share around their own maps
//! and applies: the casters, `render_shadow_generate`'s biased depth, the
//! scene's depth, and an apply blended by its least into the mask.

use crate::app::model_preview::gl::pass_state::{PassState, TextureUnit};
use crate::app::model_preview::{
    frame::ModelGpuFrame, renderer::RenderCore, data::RenderModelPreviewBatch,
};
use super::shaders::{Gen3Material, Gen3Pass};
use super::state::Gen3State;
use crate::app::model_preview::gen3;
use eframe::glow::{self, HasContext as _};
use std::sync::Arc;

/// A batch that casts, its material, and that material's `shadow_generate`.
pub(in crate::app::model_preview) type ShadowCaster<'a> = (
    &'a RenderModelPreviewBatch,
    &'a Arc<Gen3Material>,
    Arc<Gen3Pass>,
);

/// The batches that cast: opaque, no decal, and with a `shadow_generate`.
pub(in crate::app::model_preview) fn shadow_casters(
    batches: &[super::render::Gen3Batch],
) -> Vec<ShadowCaster<'_>> {
    batches
        .iter()
        .filter(|(_, material)| {
            material.blend == gen3::shaders::Gen3Blend::Opaque && !material.decal
        })
        .filter_map(|(batch, material)| {
            Some((
                &**batch,
                material,
                Arc::clone(material.shadow_generate.as_ref()?),
            ))
        })
        .collect()
}

/// The shadow map a light's casters are drawn into: its `framebuffer`, a
/// square of `pixels`, seen through `view_projection`, with its `bias` (the
/// slope's, then the depth's in depth units).
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct ShadowDepthMap {
    pub(in crate::app::model_preview) framebuffer: glow::NativeFramebuffer,
    pub(in crate::app::model_preview) pixels: i32,
    pub(in crate::app::model_preview) view_projection: [f32; 16],
    pub(in crate::app::model_preview) bias: [f32; 2],
}

impl Gen3State {
    /// `render_shadow_generate`: `casters`' depth alone into `map`'s
    /// framebuffer, seen through its view projection, biased by its slope
    /// and depth bias, culled as ever. Leaves depth testing on and every
    /// channel writable.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn generate_shadow_depth(
        &mut self,
        core: &mut RenderCore,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
        casters: &[ShadowCaster<'_>],
        map: ShadowDepthMap,
    ) {
        let ShadowDepthMap {
            framebuffer,
            pixels,
            view_projection,
            bias: [slope, depth],
        } = map;
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.viewport(0, 0, pixels, pixels);
            PassState::new()
                .disable(glow::BLEND)
                .enable(glow::DEPTH_TEST)
                .depth_func(glow::LEQUAL)
                .depth_mask(true)
                .color_mask([false; 4])
                .apply(gl);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            PassState::new()
                .enable(glow::POLYGON_OFFSET_FILL)
                .polygon_offset(slope, depth * crate::app::model_preview::common::camera::DEPTH_UNITS)
                .cull_back_unless(frame.show_backfaces)
                .bind_vertex_array(core.slots[slot].vertex_array)
                .apply(gl);
            self.shadow_view_projection = Some(view_projection);
            for (batch, material, pass) in casters {
                self.draw_pass(core, crate::app::model_preview::gen3::pipeline::FrameSlot { gl, frame, slot }, batch, material, pass, None);
            }
            self.shadow_view_projection = None;
            PassState::new()
                .disable(glow::POLYGON_OFFSET_FILL)
                .color_mask([true; 4])
                .apply(gl);
        }
    }

    /// The scene's depth and stencil, `size` of them, from `scene` (a pass's
    /// framebuffer that holds them) into `depth_copy`, to find each pixel's
    /// place in the world. Leaves the viewport at `size`.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn copy_scene_depth(
        gl: &glow::Context,
        size: [i32; 2],
        scene: glow::NativeFramebuffer,
        depth_copy: glow::NativeFramebuffer,
    ) {
        unsafe {
            gl.viewport(0, 0, size[0], size[1]);
            crate::app::model_preview::gl::blit::blit_depth(gl, scene, depth_copy, size);
        }
    }

    /// The frame's `screen_to_world` for the apply, or none for a view it
    /// cannot be undone from. The shadow passes take it before they change
    /// any state, so failing here leaves nothing to put back.
    pub(in crate::app::model_preview) fn shadow_screen_to_world(
        frame: &ModelGpuFrame,
        size: [i32; 2],
    ) -> Option<[[f32; 4]; 4]> {
        super::screen_lights::screen_to_relative_world(
            &super::pipeline::view_projection(&frame.camera),
            size,
            [0.0; 3],
        )
    }

    /// The apply's start: `mask` cleared to `clear` (`setup_targets_shadow_mask`),
    /// `program` bound with `textures` on units 0 up, and the frame's
    /// `screen_to_world` (from [`Self::shadow_screen_to_world`]) and the
    /// light's `shadow_view_projection` set.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn begin_shadow_apply(
        gl: &glow::Context,
        mask: glow::NativeFramebuffer,
        clear: [f32; 4],
        program: glow::NativeProgram,
        textures: [(&str, glow::NativeTexture); 3],
        view_projection: &[f32; 16],
        screen_to_world: &[[f32; 4]; 4],
    ) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(mask));
            gl.clear_color(clear[0], clear[1], clear[2], clear[3]);
            gl.clear(glow::COLOR_BUFFER_BIT);
            let at = |name: &str| gl.get_uniform_location(program, name);
            let samplers = textures.into_iter().enumerate().fold(
                PassState::new().use_program(program),
                |state, (unit, (name, texture))| {
                    state.sampler(TextureUnit(unit as u32), glow::TEXTURE_2D, Some(texture), at(name))
                },
            );
            samplers.active_texture(TextureUnit(0)).apply(gl);
            gl.uniform_matrix_4_f32_slice(
                at("screen_to_world").as_ref(),
                true,
                screen_to_world.as_flattened(),
            );
            gl.uniform_matrix_4_f32_slice(
                at("shadow_view_projection").as_ref(),
                false,
                view_projection,
            );
        }
    }

    /// The apply's triangle, kept to `channels` and the least of each, then
    /// the state the scene draws with again and the slot's vertex array.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn draw_shadow_apply(
        &mut self,
        core: &mut RenderCore,
        gl: &glow::Context,
        slot: usize,
        [red, green, blue, alpha]: [bool; 4],
    ) {
        unsafe {
            PassState::new()
                .disable(glow::DEPTH_TEST)
                .disable(glow::CULL_FACE)
                .enable(glow::BLEND)
                .blend_equation(glow::MIN)
                .blend_func(glow::ONE, glow::ONE)
                .color_mask([red, green, blue, alpha])
                .bind_vertex_array(self.empty_array(gl))
                .apply(gl);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            PassState::new()
                .blend_equation(glow::FUNC_ADD)
                .color_mask([true; 4])
                .disable(glow::BLEND)
                .enable(glow::DEPTH_TEST)
                .bind_vertex_array(core.slots[slot].vertex_array)
                .apply(gl);
        }
    }
}
