//! Colour arithmetic the themes and icons share: relative luminance, WCAG
//! contrast and OKLab. Colour text and packed integers live in
//! `crate::core::color`.

use eframe::egui::{Color32, Rgba};

/// Relative luminance of a `Color32`, 0 for black and 1 for white, through
/// egui's own sRGB-to-linear conversion.
pub(in crate::app) fn relative_luminance(color: Color32) -> f32 {
    let linear = Rgba::from(color);
    0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b()
}

/// One sRGB channel out of 255 (it may be fractional, as a blend is) as linear
/// light, by the sRGB formula.
pub(in crate::app) fn srgb_channel_to_linear(channel: f32) -> f32 {
    let value = channel / 255.0;
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

/// Linear light back to an sRGB byte, rounded and clamped.
pub(in crate::app) fn linear_to_srgb_byte(value: f32) -> u8 {
    let value = if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.max(0.0).powf(1.0 / 2.4) - 0.055
    };
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Relative luminance of an sRGB colour with channels out of 255.
pub(in crate::app) fn relative_luminance_srgb(rgb: [f32; 3]) -> f32 {
    0.2126 * srgb_channel_to_linear(rgb[0])
        + 0.7152 * srgb_channel_to_linear(rgb[1])
        + 0.0722 * srgb_channel_to_linear(rgb[2])
}

/// The WCAG contrast ratio between two relative luminances, 1 to 21.
pub(in crate::app) fn wcag_ratio(one: f32, other: f32) -> f32 {
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

/// The WCAG contrast ratio between two opaque sRGB colours.
pub(in crate::app) fn srgb_contrast(one: [u8; 3], other: [u8; 3]) -> f32 {
    let luminance = |rgb: [u8; 3]| relative_luminance_srgb(rgb.map(f32::from));
    wcag_ratio(luminance(one), luminance(other))
}

/// An sRGB colour in OKLab: lightness, then the a and b axes.
pub(in crate::app) fn to_oklab(rgb: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|channel| srgb_channel_to_linear(f32::from(channel)));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// An OKLab colour back to sRGB, each channel rounded and clamped.
pub(in crate::app) fn from_oklab([lightness, a, b]: [f32; 3]) -> [u8; 3] {
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        linear_to_srgb_byte(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s),
        linear_to_srgb_byte(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s),
        linear_to_srgb_byte(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_and_white_are_the_ends_of_every_scale() {
        assert_eq!(relative_luminance(Color32::BLACK), 0.0);
        assert!((relative_luminance(Color32::WHITE) - 1.0).abs() < 1e-6);
        assert_eq!(relative_luminance_srgb([0.0; 3]), 0.0);
        assert!((relative_luminance_srgb([255.0; 3]) - 1.0).abs() < 1e-6);
        assert!((srgb_contrast([0; 3], [255; 3]) - 21.0).abs() < 1e-4);
        assert_eq!(srgb_contrast([12, 34, 56], [12, 34, 56]), 1.0);
    }

    #[test]
    fn oklab_round_trips_an_srgb_colour() {
        for rgb in [[0, 0, 0], [255, 255, 255], [200, 30, 90], [17, 140, 250]] {
            assert_eq!(from_oklab(to_oklab(rgb)), rgb);
        }
    }
}
