//! Halo 4's object self shadow on the GPU (`c_lightmap_shadows_view::render`,
//! X360 0x829C7E18): the object's depth from the light through its materials'
//! `shadow_generate`, blurred into a variance map (explicit 85
//! `shadow_generate_variance`), then `shadow_apply_variance` (explicit 84, or
//! 87 without its normal test) into the mask the static pass reads. See
//! `docs/h4-preview-research/shadow-camo-shields.md` §1.

use eframe::glow::{self, HasContext};

use super::super::gen3::render::Gen3Batch;
use super::super::gen3::render::Gen3Cx;
use super::super::gen3::shadow::shadow_casters;
use super::super::gen3::state::Gen3State;
use super::super::gl::target::{Made, Sampling, Texels};
use super::super::renderer::RenderCore;
use super::pass_hooks::h4_matrix;
use super::render::H4Game;
use super::shadow::{DEPTH_BIAS, FADE, H4ShadowCamera, SLOPE_BIAS, VSM};
use crate::app::model_preview::gl::screen::screen_program;

/// `HorizontalBlurVariancePS`: five depths across, weighted by
/// `ps_gaussian_parameters[0]`, and their squares.
const HORIZONTAL_FRAGMENT: &str = include_str!("shaders/shadow_horizontal.frag");

/// `VerticalBlurVariancePS`: four filtered reads down at
/// `ps_gaussian_parameters[1]`, weighted (2, 6, 6, 2) / 16.
const VERTICAL_FRAGMENT: &str = include_str!("shaders/shadow_vertical.frag");

/// `shadow_apply.fx`'s `default_ps` with `shadow_apply_variance.fx`'s
/// `ComputeVarianceAttenuation` (`FASTER_SHADOWS`, `VARIANCE`). The pixels it
/// touches are the scene's inside the shadow's box, which the game finds
/// with a stencil over the box's faces. It returns `(darken, knockout +
/// darken, darken, 0)`, of which the game keeps G and B, the least of each.
const APPLY_FRAGMENT: &str = include_str!("shaders/shadow_apply.frag");

/// The depth map, its two blurs, and the mask, kept between frames.
pub(in crate::app::model_preview) struct H4ShadowTargets {
    map_size: i32,
    depth: glow::NativeTexture,
    depth_framebuffer: glow::NativeFramebuffer,
    blurs: [(glow::NativeTexture, glow::NativeFramebuffer); 2],
    mask_size: [i32; 2],
    mask: glow::NativeTexture,
    mask_framebuffer: glow::NativeFramebuffer,
}

impl H4ShadowTargets {
    unsafe fn new(gl: &glow::Context, map_size: i32, mask_size: [i32; 2]) -> Option<Self> {
        let mut made = Made::new(gl);
        unsafe {
            let square = [map_size, map_size];
            let depth = made.depth(
                square,
                Texels::DEPTH24,
                Sampling::NEAREST,
                glow::DEPTH_ATTACHMENT,
            )?;
            // Both blurs read filtered: the vertical one, and the apply.
            let mut blur = || made.color(square, Texels::RG32F, Sampling::LINEAR_CLAMPED);
            let [first, second] = [blur()?, blur()?];
            let mask = made.color(mask_size, Texels::RGBA8, Sampling::NEAREST_CLAMPED)?;
            let framebuffers = [
                depth.framebuffer,
                first.framebuffer,
                second.framebuffer,
                mask.framebuffer,
            ];
            if !made.complete(&framebuffers) {
                return None;
            }
            made.keep();
            Some(Self {
                map_size,
                depth: depth.texture,
                depth_framebuffer: depth.framebuffer,
                blurs: [
                    (first.texture, first.framebuffer),
                    (second.texture, second.framebuffer),
                ],
                mask_size,
                mask: mask.texture,
                mask_framebuffer: mask.framebuffer,
            })
        }
    }

    pub(in crate::app::model_preview) unsafe fn delete(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_framebuffer(self.depth_framebuffer);
            gl.delete_texture(self.depth);
            for (texture, framebuffer) in self.blurs {
                gl.delete_framebuffer(framebuffer);
                gl.delete_texture(texture);
            }
            gl.delete_framebuffer(self.mask_framebuffer);
            gl.delete_texture(self.mask);
        }
    }
}

impl H4Game {
    /// The object's shadow into its mask, if it casts one: the mask, or none.
    /// Reads the depth and normals the albedo pass left.
    pub(super) unsafe fn draw_shadow(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        batches: &[Gen3Batch],
    ) -> Option<glow::NativeTexture> {
        let (gl, frame, slot) = (cx.gl, cx.frame, cx.slot);
        let core: &mut RenderCore = cx.core;
        let state: &mut Gen3State = cx.state;
        let caster = frame.preview.h4.shadow_caster?;
        let (size, albedo_framebuffer, normal, depth_copy, depth_copy_framebuffer) =
            state.targets.as_ref().map(|targets| {
                (
                    targets.size,
                    targets.albedo_framebuffer,
                    targets.normal,
                    targets.depth_copy,
                    targets.depth_copy_framebuffer,
                )
            })?;
        let (low, high) = (frame.preview.bounds_min, frame.preview.bounds_max);
        let center: [f32; 3] = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
        let radius = (0..3)
            .map(|axis| (high[axis] - center[axis]).powi(2))
            .sum::<f32>()
            .sqrt();
        let camera = H4ShadowCamera::new(H4ShadowCamera::DOWN, center, radius);
        let casters = shadow_casters(batches);
        if casters.is_empty() {
            return None;
        }
        // What can fail is settled before any state changes: a failure later
        // would leave depth testing and culling off and the mask's
        // framebuffer bound.
        let screen_to_world = Gen3State::shadow_screen_to_world(frame, size)?;
        let axis: [f32; 9] = h4_matrix(frame, "ps_worldspace_normal_axis")?
            .try_into()
            .ok()?;
        unsafe {
            let stale = self.pane.shadow.as_ref().is_some_and(|targets| {
                targets.map_size != camera.pixels || targets.mask_size != size
            });
            if stale && let Some(old) = self.pane.shadow.take() {
                old.delete(gl);
            }
            if self.pane.shadow.is_none() {
                self.pane.shadow = H4ShadowTargets::new(gl, camera.pixels, size);
            }
            let targets = self.pane.shadow.as_ref()?;
            let (depth, depth_framebuffer, blurs, mask, mask_framebuffer) = (
                targets.depth,
                targets.depth_framebuffer,
                targets.blurs,
                targets.mask,
                targets.mask_framebuffer,
            );
            if self.shadow_programs.is_none() {
                self.shadow_programs = Some(
                    [HORIZONTAL_FRAGMENT, VERTICAL_FRAGMENT, APPLY_FRAGMENT]
                        .map(|fragment| screen_program(gl, fragment)),
                );
            }
            let [Some(horizontal), Some(vertical), Some(apply)] = self.shadow_programs? else {
                return None;
            };
            // `render_shadow_generate` (X360 0x83A99FA0): depth alone, biased.
            let view_projection = camera.view_projection;
            let bias = [SLOPE_BIAS, DEPTH_BIAS];
            state.generate_shadow_depth(
                core,
                gl,
                frame,
                slot,
                &casters,
                depth_framebuffer,
                camera.pixels,
                view_projection,
                bias,
            );
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.bind_vertex_array(Some(state.empty_array(gl)));
            // Explicit 85: the horizontal blur from the depth, then the vertical.
            let gaussian = camera.gaussian();
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(blurs[0].1));
            gl.use_program(Some(horizontal));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(depth));
            gl.uniform_1_i32(gl.get_uniform_location(horizontal, "depth_map").as_ref(), 0);
            gl.uniform_4_f32_slice(
                gl.get_uniform_location(horizontal, "gaussian").as_ref(),
                &gaussian[0],
            );
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(blurs[1].1));
            gl.use_program(Some(vertical));
            gl.bind_texture(glow::TEXTURE_2D, Some(blurs[0].0));
            gl.uniform_1_i32(gl.get_uniform_location(vertical, "source_map").as_ref(), 0);
            gl.uniform_4_f32_slice(
                gl.get_uniform_location(vertical, "offsets").as_ref(),
                &gaussian[1],
            );
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            Gen3State::copy_scene_depth(gl, size, albedo_framebuffer, depth_copy_framebuffer);
            // `setup_targets_shadow_mask`'s white, then the apply.
            let textures = [
                ("scene_depth", depth_copy),
                ("normals", normal),
                ("variance", blurs[1].0),
            ];
            Gen3State::begin_shadow_apply(
                gl,
                mask_framebuffer,
                [1.0; 4],
                apply,
                textures,
                &view_projection,
                &screen_to_world,
            );
            let at = |name: &str| gl.get_uniform_location(apply, name);
            gl.uniform_3_f32_slice(at("shadow_direction").as_ref(), &camera.direction_in(&axis));
            // `min(1, 2·fade)` with the fade byte full at a preview's framing
            // [inferred: its H4 formula is not read].
            gl.uniform_1_f32(at("shadow_alpha").as_ref(), 1.0);
            gl.uniform_2_f32_slice(at("fade").as_ref(), &FADE);
            gl.uniform_3_f32_slice(at("vsm").as_ref(), &VSM);
            // No level puts the object in no sun.
            gl.uniform_1_f32(at("knockout").as_ref(), 0.0);
            gl.uniform_1_i32(at("normal_test").as_ref(), i32::from(!caster.hires));
            // Green and blue alone.
            state.draw_shadow_apply(core, gl, slot, [false, true, true, false]);
            Some(mask)
        }
    }
}
