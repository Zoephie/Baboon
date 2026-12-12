//! A decoded map of any shape a pass samples, what its texels mean to the
//! card, and how it is sampled: shared by every game's drawing.

use crate::app::model_preview::materials::{TextureImage, Texels};
use std::sync::Arc;
use blam_tags::bitmap::{BitmapCurve, BitmapFormat};
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};

/// A decoded map of any shape a pass samples.
#[derive(Debug, Clone)]
pub(crate) enum Image {
    Flat(TextureImage),
    /// Six RGBA faces of `size` texels a side, in +X -X +Y -Y +Z -Z order.
    /// Each decoded when first read, shared as a flat's texels are
    /// ([`Texels`]; H4-WARTHOG).
    Cube {
        size: usize,
        faces: [Arc<Texels>; 6],
    },
    Volume {
        width: usize,
        height: usize,
        depth: usize,
        rgba: Arc<Texels>,
    },
}

impl Image {
    /// A cube of `faces`, decoded already.
    pub(crate) fn cube_of(size: usize, faces: [Vec<u8>; 6]) -> Self {
        Self::Cube { size, faces: faces.map(Texels::shared) }
    }

    /// A volume of `rgba`, decoded already.
    pub(crate) fn volume_of(width: usize, height: usize, depth: usize, rgba: Vec<u8>) -> Self {
        Self::Volume { width, height, depth, rgba: Texels::shared(rgba) }
    }

    /// Whether its pixels fill its size, which is how much GL reads.
    pub(crate) fn whole(&self) -> bool {
        use crate::app::model_preview::materials::rgba_fills;
        match self {
            Self::Flat(image) => image.whole(),
            Self::Cube { size, faces } => {
                faces.iter().all(|face| rgba_fills(face, &[*size, *size]))
            }
            Self::Volume {
                width,
                height,
                depth,
                rgba,
            } => rgba_fills(rgba, &[*width, *height, *depth]),
        }
    }
}

/// A texture's address and filter modes, from the bake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Sampler {
    pub(crate) address: [BitmapAddressMode; 2],
    pub(crate) filter: BitmapFilterMode,
}

/// What a texel means to the card, from the bitmap's format and curve as
/// `bitmap_format_to_hardware_format_pc_unchecked` chooses its DXGI format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ImageTexels {
    Linear,
    /// The card decodes the `sRGB` curve as it samples.
    Srgb,
    /// `_SNORM`: the shaders read -1..1 directly, and DirectX 11's
    /// `BUMP_CONVERT` does nothing to them.
    Signed,
}

impl ImageTexels {
    pub(crate) fn of(format: BitmapFormat, srgb_curve: bool) -> Self {
        match format {
            BitmapFormat::DxnSnorm
            | BitmapFormat::V8u8
            | BitmapFormat::Q8w8v8u8
            | BitmapFormat::V16u16
            | BitmapFormat::Signedr16g16b16a16 => Self::Signed,
            _ if srgb_curve => Self::Srgb,
            _ => Self::Linear,
        }
    }

    /// Halo 4's MCC upload (`halo4_tag_test` 0x1408D93B0, sRGB views
    /// 0x1408D9510). Only the five formats with an sRGB twin can read
    /// sRGB, when the curve is xRGB, sRGB or unknown; `dxn` is BC5_SNORM.
    pub(crate) fn of_halo4(format: BitmapFormat, curve: BitmapCurve) -> Self {
        match format {
            BitmapFormat::Dxn
            | BitmapFormat::DxnSnorm
            | BitmapFormat::V8u8
            | BitmapFormat::Q8w8v8u8
            | BitmapFormat::V16u16
            | BitmapFormat::Signedr16g16b16a16 => Self::Signed,
            BitmapFormat::X8r8g8b8
            | BitmapFormat::A8r8g8b8
            | BitmapFormat::Dxt1
            | BitmapFormat::Dxt3
            | BitmapFormat::Dxt5
                if matches!(
                    curve,
                    BitmapCurve::Unknown | BitmapCurve::XrgbGamma2 | BitmapCurve::Srgb
                ) =>
            {
                Self::Srgb
            }
            _ => Self::Linear,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image short of its size is not whole: a cube is square, so a face
    /// as wide as the image but shorter would be read past its end.
    #[test]
    fn an_image_short_of_its_size_is_not_whole() {
        let face = |side: usize| vec![0u8; side * side * 4];
        let cube = |last: Vec<u8>| Image::cube_of(4, [face(4), face(4), face(4), face(4), face(4), last]);
        assert!(cube(face(4)).whole());
        assert!(!cube(vec![0; 4 * 2 * 4]).whole());
        let volume = |bytes: usize| Image::volume_of(2, 2, 3, vec![0; bytes]);
        assert!(volume(48).whole());
        assert!(!volume(47).whole());
        let huge = Image::volume_of(usize::MAX, 2, 1, Vec::new());
        assert!(
            !huge.whole(),
            "a size past the address space is never whole"
        );
    }
}

#[cfg(test)]
mod texel_tests {
    use super::*;
    use blam_tags::bitmap::{BitmapCurve, BitmapFormat};

    #[test]
    fn the_dxgi_tables_signed_formats_read_signed_whatever_the_curve() {
        for format in [
            BitmapFormat::DxnSnorm,
            BitmapFormat::V8u8,
            BitmapFormat::Q8w8v8u8,
            BitmapFormat::V16u16,
        ] {
            assert_eq!(ImageTexels::of(format, false), ImageTexels::Signed);
            assert_eq!(ImageTexels::of(format, true), ImageTexels::Signed);
        }
    }

    #[test]
    fn unsigned_formats_follow_the_curve() {
        assert_eq!(
            ImageTexels::of(BitmapFormat::A8r8g8b8, true),
            ImageTexels::Srgb
        );
        assert_eq!(
            ImageTexels::of(BitmapFormat::A8r8g8b8, false),
            ImageTexels::Linear
        );
        assert_eq!(
            ImageTexels::of(BitmapFormat::Dxn, false),
            ImageTexels::Linear
        );
    }

    #[test]
    fn halo4_reads_srgb_only_through_formats_with_an_srgb_twin() {
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::Dxt1, BitmapCurve::Srgb),
            ImageTexels::Srgb
        );
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::A8r8g8b8, BitmapCurve::Unknown),
            ImageTexels::Srgb,
            "unknown curve, colour format"
        );
        // Halo 3's rule would read these sRGB; Halo 4 has no sRGB view for them.
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::Dxt5a, BitmapCurve::Srgb),
            ImageTexels::Linear
        );
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::A4r4g4b4, BitmapCurve::XrgbGamma2),
            ImageTexels::Linear
        );
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::Dxt5, BitmapCurve::Gamma2),
            ImageTexels::Linear,
            "gamma 2.0 is never sRGB"
        );
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::Dxt5, BitmapCurve::Linear),
            ImageTexels::Linear,
            "nor linear"
        );
        assert_eq!(
            ImageTexels::of_halo4(BitmapFormat::Dxn, BitmapCurve::Unknown),
            ImageTexels::Signed,
            "dxn is BC5_SNORM"
        );
        assert_eq!(
            ImageTexels::of(BitmapFormat::Dxn, false),
            ImageTexels::Linear,
            "Halo 3 reads its `dxn` differently"
        );
    }

    #[test]
    fn an_unknown_curve_falls_back_on_the_format() {
        assert!(BitmapFormat::Dxt1.is_default_srgb());
        assert!(BitmapFormat::A8r8g8b8.is_default_srgb());
        assert!(!BitmapFormat::DxnSnorm.is_default_srgb());
        assert!(!BitmapFormat::Abgrfp16.is_default_srgb());
    }

    /// The half-float, 16-bit and normal-map formats are linear, as the
    /// engine's list has them, and a signed 16-bit format reads signed.
    #[test]
    fn high_precision_and_normal_map_formats_are_not_srgb() {
        for format in [BitmapFormat::F16Mono, BitmapFormat::F16Red, BitmapFormat::L16, BitmapFormat::R16g16, BitmapFormat::Dxt5nm] {
            assert!(!format.is_default_srgb(), "{format:?}");
        }
        assert_eq!(ImageTexels::of(BitmapFormat::Signedr16g16b16a16, false), ImageTexels::Signed);
    }
}
