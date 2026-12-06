//! Halo 4's end of the frame: its colour grading, final composite, full camo
//! drawn after it, and shield.

use crate::app::model_preview::gen3::render::Gen3Cx;
use crate::app::model_preview::gen3::shield::ShieldDraw;
use crate::app::model_preview::gen3::state::Gen3State;
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};

use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gen3::pipeline::{HALF_LENS, SHIELD_DAMAGE};
use crate::app::model_preview::renderer::RenderCore;
use super::render::H4Game;
use crate::app::model_preview::common::image::{ImageTexels, Sampler};
use crate::app::model_preview::gl::pass_state::{PassState, TextureUnit};
use crate::app::model_preview::gl::screen::{premultiplied_over, screen_program};
use crate::app::model_preview::gl::texture::upload_image_linear;
use eframe::glow::{self, HasContext};

impl H4Game {
    /// Halo 4's `c_render_shield::render_object_internal`: every part that
    /// takes the shield through explicit 61, added (`ONE, ONE`) over what
    /// lies behind, no depth written, no face culled. The pass applies its
    /// own exposure.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(super) unsafe fn draw_shield(
        &mut self,
        core: &mut RenderCore,
        state: &mut Gen3State,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
    ) {
        let Some(shield) = frame.preview.h4.shield.clone() else {
            return;
        };
        let damage = frame
            .function_values
            .as_ref()
            .and_then(|values| values.get(SHIELD_DAMAGE))
            .copied()
            .unwrap_or(0.0);
        if !shield.settings.showing(damage) {
            return;
        }
        let parts = crate::app::model_preview::gen3::shield::shield_parts(core, frame);
        if parts.is_empty() {
            return;
        }
        let (low, high) = (frame.preview.bounds_min, frame.preview.bounds_max);
        let center = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
        let values = shield.values(damage, frame.time, frame.function_values.as_ref(), center);
        let draw = ShieldDraw {
            parts: &parts,
            pass: &shield.pass,
            values,
        };
        unsafe { state.draw_shield_parts(core, gl, frame, slot, &draw) }
    }

    /// Halo 4's colour grading lookup, uploaded once per preview, and how a
    /// pass reads its texel centres (`SetColorGradingParameters`).
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(super) unsafe fn grading_texture(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
    ) -> Option<super::bloom::H4BloomGrading> {
        unsafe {
            let grading = frame.preview.h4.color_grading.as_ref();
            let image = grading.map(|(image, ..)| image);
            // Sampler 8: bilinear, clamped.
            let sampler = Sampler {
                address: [BitmapAddressMode::Clamp; 2],
                filter: BitmapFilterMode::Bilinear,
            };
            // A failed upload keeps its image with no texture, so it is not
            // tried again every frame.
            self.pane.grading.get_or_upload(
                image,
                |image| upload_image_linear(gl, image, ImageTexels::Linear, None, Some(sampler)),
                |old| {
                    if let Some(texture) = old {
                        gl.delete_texture(texture);
                    }
                },
            );
            let size = match grading.map(|(image, ..)| &**image) {
                Some(Image::Volume {
                    width,
                    height,
                    depth,
                    ..
                }) => [*width, *height, *depth],
                _ => return None,
            };
            let (scale, offset) = super::composite::h4_grading_scale_offset(size);
            self.pane.grading
                .get()
                .copied()
                .flatten()
                .map(|texture| super::bloom::H4BloomGrading {
                    texture,
                    scale,
                    offset,
                })
        }
    }

    /// Halo 4's `final_composite`: see `h4::composite::H4_COMPOSITE_FRAGMENT`.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(super) unsafe fn draw_composite(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        accumulation: glow::NativeTexture,
        bloom: Option<glow::NativeTexture>,
        depth: Option<glow::NativeTexture>,
        screen: crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings,
    ) {
        use super::lighting::H4_DARK_MULTIPLIER;
        let (gl, frame, core) = (cx.gl, cx.frame, &mut *cx.core);
        let state = &mut *cx.state;
        unsafe {
            let grading = self.grading_texture(gl, frame);
            if self.composite_program.is_none() {
                self.composite_program = screen_program(gl, H4_COMPOSITE_FRAGMENT)
                    .map(crate::app::model_preview::gl::program::Linked::new);
            }
            let Some(linked) = self.composite_program.as_ref() else {
                return;
            };
            let program = linked.program;
            let at = |name: &str| linked.location(gl, name);
            let grading_texture = grading
                .as_ref()
                .map(|grading| grading.texture)
                .or(core.white_volume);
            PassState::new()
                .use_program(program)
                .sampler(TextureUnit(0), glow::TEXTURE_2D, Some(accumulation), at("accumulation"))
                .sampler(TextureUnit(1), glow::TEXTURE_2D, bloom.or(core.black_flat), at("bloom"))
                .sampler(TextureUnit(2), glow::TEXTURE_2D, depth, at("scene_depth"))
                .sampler(TextureUnit(3), glow::TEXTURE_3D, grading_texture, at("grading"))
                .active_texture(TextureUnit(0))
                .apply(gl);
            let (scale, offset) = grading.as_ref().map_or(([1.0; 3], [0.0; 3]), |grading| {
                (grading.scale, grading.offset)
            });
            gl.uniform_3_f32_slice(
                at("grading_scale").as_ref(),
                &scale,
            );
            gl.uniform_3_f32_slice(
                at("grading_offset").as_ref(),
                &offset,
            );
            gl.uniform_1_f32(
                at("dark_multiplier").as_ref(),
                H4_DARK_MULTIPLIER,
            );
            let filmic = super::lighting::h4_filmic_params(super::lighting::H4_FILMIC_CURVE, false);
            gl.uniform_1_f32_slice(at("filmic").as_ref(), &filmic);
            core.set_composite_window(gl, linked, screen.view_scale(HALF_LENS));
            premultiplied_over(state.empty_array(gl)).apply(gl);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            PassState::new().enable(glow::DEPTH_TEST).apply(gl);
        }
    }
}

/// `final_composite` (`postprocess/final_composite_shared.fxh`), at the
/// preview's camera fx: the HDR target brought back up (`× (8, 8, 8, 32)`)
/// and the bloom added unscaled; hue, saturation and contrast are off (not
/// on PC); the filmic curve ([`h4_filmic_params`]); then `sqrt` and
/// `apply_color_grading` with one lookup, which is
/// what reaches the screen. The lookup is uploaded as its bytes stand, so
/// that its output is the displayed value [inferred: the back buffer's
/// format, O7, decides whether the game's view decodes it, and either way
/// the default lookup's output displays as sRGB(x²)]. Coverage is Reach's:
/// what the object drew covers what lies behind it.
pub(in crate::app::model_preview) const H4_COMPOSITE_FRAGMENT: &str =
    include_str!("shaders/composite.frag");

/// `SetColorGradingParameters` (X360 0x829B78E0): a lookup of `size` texels
/// a side is read at `x (size - 1) / size + 0.5 / size`, its texel centres.
pub(in crate::app::model_preview) fn h4_grading_scale_offset(
    size: [usize; 3],
) -> ([f32; 3], [f32; 3]) {
    let scale = size.map(|side| (side.max(1) as f32 - 1.0) / side.max(1) as f32);
    let offset = size.map(|side| 0.5 / side.max(1) as f32);
    (scale, offset)
}
