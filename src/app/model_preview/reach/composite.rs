//! Reach's final composite: the lit scene, its bloom and the screen noise
//! onto the frame, with no tone curve.

use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};
use eframe::glow::{self, HasContext};

use crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings;
use crate::app::model_preview::gen3::pipeline::HALF_LENS;
use crate::app::model_preview::gen3::render::Gen3Cx;
use super::render::ReachGame;
use crate::app::model_preview::common::fields::elements;
use crate::app::model_preview::common::image::Sampler;
use crate::app::model_preview::gl::pass_state::{PassState, TextureUnit};
use crate::app::model_preview::gl::screen::{premultiplied_over, screen_program};
use crate::app::model_preview::gl::texture::upload_image_linear;
use crate::app::model_preview::load::TagReader;
use crate::core::shader_translate::SamplerKind;

impl ReachGame {
    /// Reach's `final_composite`: see [`REACH_COMPOSITE_FRAGMENT`].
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
        screen: Gen3ScreenSettings,
    ) {
        let (gl, core) = (cx.gl, &mut *cx.core);
        let state = &mut *cx.state;
        let noise = cx.frame.preview.reach.screen_noise.as_ref();
        unsafe {
            let held = self.noise.as_ref().map(|(image, _)| std::sync::Arc::as_ptr(image));
            if held != noise.map(|(image, ..)| std::sync::Arc::as_ptr(image)) {
                if let Some((_, Some(texture))) = self.noise.take() {
                    gl.delete_texture(texture);
                }
                // Sampler 7: wrapped, point.
                let sampler = Sampler {
                    address: [BitmapAddressMode::Wrap; 2],
                    filter: BitmapFilterMode::Point,
                };
                self.noise = noise.map(|(image, texels, mips)| {
                    let uploaded = upload_image_linear(gl, image, *texels, mips.as_deref(), Some(sampler));
                    (std::sync::Arc::clone(image), uploaded)
                });
            }
            let noise_texture = self.noise.as_ref().and_then(|(_, texture)| *texture);
            if self.composite_program.is_none() {
                self.composite_program = screen_program(gl, REACH_COMPOSITE_FRAGMENT)
                    .map(crate::app::model_preview::gl::program::Linked::new);
            }
            let Some(linked) = self.composite_program.as_ref() else {
                return;
            };
            let program = linked.program;
            let at = |name: &str| linked.location(gl, name);
            PassState::new()
                .use_program(program)
                .sampler(TextureUnit(0), glow::TEXTURE_2D, Some(accumulation), at("accumulation"))
                .sampler(TextureUnit(1), glow::TEXTURE_2D, bloom.or(core.black_flat), at("bloom"))
                .sampler(TextureUnit(2), glow::TEXTURE_2D, depth, at("scene_depth"))
                .sampler(
                    TextureUnit(3),
                    glow::TEXTURE_2D,
                    noise_texture.or(core.black_flat),
                    at("noise"),
                )
                .active_texture(TextureUnit(0))
                .apply(gl);
            let matrix = screen.color_matrix();
            let columns: [f32; 16] = std::array::from_fn(|at| matrix[at % 4][at / 4]);
            gl.uniform_matrix_4_f32_slice(
                at("hue_saturation").as_ref(),
                false,
                &columns,
            );
            let gamma = reach_composite_gamma(screen.gamma());
            gl.uniform_1_f32(at("gamma").as_ref(), gamma);
            // With no map to read, no noise.
            let [bright, dark] = if noise_texture.is_some() {
                screen.noise()
            } else {
                [0.0; 2]
            };
            let params = reach_noise_params(bright, dark);
            gl.uniform_4_f32_slice(
                at("noise_params").as_ref(),
                &params,
            );
            // `real_random`'s two draws, new each frame.
            self.noise_frame = self.noise_frame.wrapping_add(1);
            let frame_number = self.noise_frame as f32;
            let random =
                [0, 1].map(|salt| crate::app::model_preview::common::random::hashed_real(frame_number, salt));
            let [x, y] = reach_noise_offset(self.noise_frame, random);
            gl.uniform_2_f32(
                at("noise_offset").as_ref(),
                x,
                y,
            );
            gl.uniform_1_f32(
                at("dark_multiplier").as_ref(),
                REACH_DARK_MULTIPLIER,
            );
            core.set_composite_window(gl, linked, screen.view_scale(HALF_LENS));
            premultiplied_over(state.empty_array(gl)).apply(gl);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            PassState::new().enable(glow::DEPTH_TEST).apply(gl);
        }
    }
}

/// `final_composite_base`'s factor on the lit target and on the bloom.
pub(crate) const REACH_DARK_MULTIPLIER: f32 = 8.0;

/// `rasterizer_globals`' `default bitmaps` element the final composite's
/// noise reads: `monochrome noise for screen effect` (its element label).
pub(crate) const REACH_SCREEN_NOISE_BITMAP: usize = 15;

/// `postprocess_player_view`'s `gamma` constant's `.z` (MCC
/// `sub_1408428C0`): half the screen effects' gamma, which the composite
/// raises the light to (`convert_to_gamma2_and_apply_color_adjustments`).
pub(in crate::app::model_preview) fn reach_composite_gamma(gamma: f32) -> f32 {
    gamma * 0.5
}

/// `noise_params` (MCC `sub_1408428C0` into `sub_140841DE0`): from the area
/// screen effects' bright and dark noise, `(2·bright, dark, 1 − bright, 0)`.
/// No noise leaves the picture as it was.
pub(in crate::app::model_preview) fn reach_noise_params(bright: f32, dark: f32) -> [f32; 4] {
    [bright + bright, dark, 1.0 - bright, 0.0]
}

/// The noise's offset for a frame (MCC `sub_1408428C0`): a half texel step
/// that turns over every other frame, plus `real_random`'s two draws
/// (`random`, each in [0, 1)), halved.
pub(in crate::app::model_preview) fn reach_noise_offset(frame: u32, random: [f32; 2]) -> [f32; 2] {
    let step = |frame: u32| (frame & 2) as f32 * 0.5;
    [
        (step(frame) + random[0]) * 0.5,
        (step(frame.wrapping_add(1)) + random[1]) * 0.5,
    ]
}

/// `final_composite`, as MCC runs it: the lit target and bloom brought back
/// up, `pow(x, gamma.z)` (0.5 at the default gamma, `convert_output_gamma2`),
/// the colour matrix, then `apply_noise`. The tone curve's call is commented
/// out in the source.
pub(in crate::app::model_preview) const REACH_COMPOSITE_FRAGMENT: &str =
    include_str!("shaders/composite.frag");

/// `rasterizer_globals`' default bitmap that Reach's final composite reads
/// its bright and dark noise from (sampler 7 of MCC `sub_140841DE0`).
pub(in crate::app::model_preview) fn read_reach_screen_noise(
    reader: &TagReader,
) -> Option<crate::app::model_preview::gen3::materials::Gen3Bitmap> {
    let globals = reader
        .load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg")
        .ok()?;
    let defaults = elements(globals.root(), "default bitmaps");
    let noise = defaults.get(REACH_SCREEN_NOISE_BITMAP)?;
    let path = noise
        .read_tag_ref_path("default bitmaps")
        .filter(|path| !path.is_empty())?;
    crate::app::model_preview::gen3::materials::read_gen3_bitmap(reader, &path, 0, SamplerKind::Texture2D)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `gamma.z` is half the screen effects' gamma: 0.5, the square root, at rest.
    #[test]
    fn reachs_composite_raises_to_half_the_gamma() {
        assert_eq!(reach_composite_gamma(1.0), 0.5);
        assert_eq!(reach_composite_gamma(3.0), 1.5);
    }

    /// `apply_noise`'s `noise_params`: none leaves the colour alone; bright
    /// scales about 1, dark only adds.
    #[test]
    fn reachs_noise_scales_by_bright_and_adds_dark() {
        assert_eq!(reach_noise_params(0.0, 0.0), [0.0, 0.0, 1.0, 0.0]);
        let [scale, add, base, _] = reach_noise_params(0.25, 0.1);
        let apply = |noise: f32| (noise * scale + base, noise * add);
        assert_eq!(apply(0.0), (0.75, 0.0));
        assert_eq!(apply(1.0), (1.25, 0.1));
    }

    /// The offset steps half a texel every other frame, each axis a frame
    /// apart, plus half of each random draw.
    #[test]
    fn reachs_noise_offset_steps_by_frame_and_random() {
        assert_eq!(reach_noise_offset(0, [0.0, 0.0]), [0.0, 0.0]);
        assert_eq!(reach_noise_offset(1, [0.0, 0.0]), [0.0, 0.5]);
        assert_eq!(reach_noise_offset(2, [0.0, 0.0]), [0.5, 0.5]);
        assert_eq!(reach_noise_offset(3, [0.0, 0.0]), [0.5, 0.0]);
        assert_eq!(reach_noise_offset(0, [0.5, 0.25]), [0.25, 0.125]);
    }

    /// Reach's composite with its gamma and noise, as the particle program
    /// is checked.
    #[test]
    fn reachs_composite_compiles_under_glslang() {
        crate::app::model_preview::gl::glslang::assert_compiles_under_glslang(
            "reach_composite",
            &[("frag", REACH_COMPOSITE_FRAGMENT)],
        );
    }
}
