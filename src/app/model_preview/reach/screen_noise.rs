//! What Reach's final composite reads beside its passes: the dark multiplier,
//! the screen effects' gamma, and the bright and dark noise with its map.

use crate::app::model_preview::common::fields::elements;
use crate::app::model_preview::load::TagReader;
use crate::core::shader_translate::SamplerKind;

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
}
