//! A decoded map of any shape a pass samples, what its texels mean to the
//! card, and how it is sampled: shared by every game's drawing.

use crate::app::model_preview::materials::{TextureImage, Texels};
use std::sync::Arc;
use blam_tags::bitmap::{BitmapCurve, BitmapFormat};
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};
use crate::core::game::GameId;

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
    /// The mip levels the level of detail is clamped to, finest first
    /// (Direct3D 11's `MinLOD`, `MaxLOD`; `None`: unclamped). Only Halo 4
    /// and H2AMP materials set them (`h4::materials::options::h4_sampler`).
    pub(crate) mips: [Option<u8>; 2],
}

/// A texture sampler's mip-LOD bias as the MCC renderers pack it: a mode,
/// `MipLODBias = 2 − 0.25 × mode` (H2AMP sapien 0x140C96E60, Halo 3
/// 0x140858450, Reach haloreach.dll 0x1802A19C4; 8 is none). The
/// translated stages read it as `<texture>_lod_bias`
/// (`TranslateOptions::lod_bias`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LodBias {
    pub(crate) mode: u8,
    /// Reach's submit (haloreach.dll 0x1802637F4) moves the mode of a bitmap
    /// whose usage is 5 by `(int)(−4 · log2(window height / 720))`, clamped
    /// to 0..12.
    pub(crate) by_height: bool,
}

impl LodBias {
    /// No bias (mode 8): what every sampler starts with (H2AMP sapien
    /// 0x140C74060, Halo 3 sapien 0x140809B10: 0x10000 / 0x80000).
    pub(crate) const NONE: Self = Self { mode: 8, by_height: false };

    /// The bias for a window `height` pixels tall.
    pub(crate) fn at(self, height: u32) -> f32 {
        let mut mode = i32::from(self.mode);
        if self.by_height {
            let shift = ((height.max(1) as f32 / 720.0).ln() / std::f32::consts::LN_2 * -4.0) as i32;
            mode = (mode + shift).clamp(0, 12);
        }
        2.0 - 0.25 * mode as f32
    }
}

impl Sampler {
    /// This sampler with its stored filter mode as `game`'s renderer
    /// samples it ([`mcc_sampler_filter`]).
    pub(crate) fn sampled_by(self, game: Option<GameId>) -> Self {
        Self { filter: mcc_sampler_filter(game, self.filter), ..self }
    }
}

/// A performance throttle's `anisotropy level` (under 1 off, 1 is 4×, over
/// 1 is 8×; Halo 3 +0x38, Reach +0x48, Halo 4 and H2AMP +0x44). Every
/// Halo 3, ODST, Reach, Halo 4 and H2AMP kit throttle, the defaults' among
/// them, sets 1 for one player (the element a one-player view takes:
/// H2AMP sapien `update_current_performance_throttles` 0x140C098A0, Halo 3
/// sapien 0x1408090B0), so the preview takes 1.
pub(crate) const MCC_ANISOTROPY_LEVEL: f32 = 1.0;

/// One entry of an MCC renderer's sampler filter table: what the D3D11
/// filter samples like, and `MaxAnisotropy` for the anisotropic ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum McFilter {
    Point,
    Bilinear,
    Trilinear,
    Anisotropic(u16),
}

/// A game's filter table by stored index, the throttle's cap and whether
/// index 9 falls to 8 under a lower cap, as its sampler builder reads them:
/// Halo 3 sapien 0x140858450 (table 0x141052A90; 8 and 9 are the
/// comparison filters 0x80 and 0x94, sampled here without the
/// comparison), ODST sapien 0x1408E2960 (0x141102140), Reach sapien
/// 0x140BDE520 (0x141B531E0), Halo 4 sapien 0x140C93BE0 and H2AMP sapien
/// 0x140C96E60 (the same entries as Reach). The caps are the highest index
/// an anisotropic entry keeps at a level under, at and over 1
/// ([`mcc_capped_filter_index`]).
fn mcc_filter_table(game: GameId) -> Option<([McFilter; 10], [u8; 3], bool)> {
    use McFilter::{Anisotropic as A, Bilinear as B, Point as P, Trilinear as T};
    Some(match game {
        GameId::Halo3 => ([T, P, B, A(1), A(4), A(8), A(16), B, P, B], [3, 4, 5], false),
        GameId::Halo3Odst => ([T, P, B, A(1), A(2), A(3), A(4), A(8), A(16), B], [3, 6, 7], false),
        GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp => ([T, P, B, A(1), A(4), A(8), A(16), B, T, A(4)], [3, 4, 5], true),
        _ => return None,
    })
}

/// The stored filter index after the throttle's cap at anisotropy `level`:
/// an anisotropic entry past the cap (the table's caps for a level under,
/// at and over 1) takes the cap's index; in Reach, Halo 4 and H2AMP index
/// 9 instead falls to 8 when the cap's anisotropy is under its own.
fn mcc_capped_filter_index(game: GameId, index: u8, level: f32) -> u8 {
    let Some((table, caps, nine_falls)) = mcc_filter_table(game) else { return index };
    if !matches!(table.get(usize::from(index)), Some(McFilter::Anisotropic(_))) {
        return index;
    }
    let cap = caps[if level == 1.0 { 1 } else if level > 1.0 { 2 } else { 0 }];
    if index <= cap {
        index
    } else if index == 9 && nine_falls {
        let anisotropy = |i: u8| match table[usize::from(i)] {
            McFilter::Anisotropic(n) => n,
            _ => 1,
        };
        if anisotropy(cap) < anisotropy(9) { 8 } else { 9 }
    } else {
        cap
    }
}

/// A stored `bitmap filter mode` (`stored`: its index, as
/// `BitmapFilterMode::from_index` decodes it by Halo 3's positions) as
/// `game`'s renderer samples it, after the cap at
/// [`MCC_ANISOTROPY_LEVEL`], in the shared enum's meanings: point,
/// bilinear, trilinear (anisotropic with a limit of 1 among it), or
/// anisotropic 2, 3 or 4 (`Anisotropic2Expensive`..`Anisotropic4Expensive`,
/// as the samplers map them). A game without such a table keeps `stored`.
pub(crate) fn mcc_sampler_filter(game: Option<GameId>, stored: BitmapFilterMode) -> BitmapFilterMode {
    let index = stored as u32;
    let (Some(game), Ok(index)) = (game, u8::try_from(index)) else { return stored };
    let Some((table, _, _)) = mcc_filter_table(game).filter(|_| index < 10) else { return stored };
    match table[usize::from(mcc_capped_filter_index(game, index, MCC_ANISOTROPY_LEVEL))] {
        McFilter::Point => BitmapFilterMode::Point,
        McFilter::Bilinear => BitmapFilterMode::Bilinear,
        McFilter::Trilinear | McFilter::Anisotropic(1) => BitmapFilterMode::Trilinear,
        McFilter::Anisotropic(2) => BitmapFilterMode::Anisotropic2Expensive,
        McFilter::Anisotropic(3) => BitmapFilterMode::Anisotropic3Expensive,
        // Past the cap at level 1 no entry is over 4.
        McFilter::Anisotropic(_) => BitmapFilterMode::Anisotropic4Expensive,
    }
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

#[cfg(test)]
mod mcc_filter_tests {
    use super::*;

    /// Each game's stored filter index after the throttle's cap, as its
    /// sampler builder makes it (the tables and caps in
    /// [`mcc_filter_table`]). At level 1: Halo 3, Reach, Halo 4 and H2AMP
    /// cap anisotropy at index 4 (4×), ODST at 6 (4×); Reach's 9 stays. The
    /// controls: level 0 caps every game at 3 and turns Reach's 9 into 8;
    /// level 2 lets one more step through; Halo 3's 8 and 9 (comparison)
    /// are never capped.
    #[test]
    fn mcc_filter_indices_take_the_throttles_anisotropy_cap() {
        let at = |game: GameId, level: f32| (0u8..10).map(|i| mcc_capped_filter_index(game, i, level)).collect::<Vec<_>>();
        assert_eq!(at(GameId::Halo3, 1.0), [0, 1, 2, 3, 4, 4, 4, 7, 8, 9]);
        assert_eq!(at(GameId::Halo3Odst, 1.0), [0, 1, 2, 3, 4, 5, 6, 6, 6, 9]);
        assert_eq!(at(GameId::HaloReach, 1.0), [0, 1, 2, 3, 4, 4, 4, 7, 8, 9]);
        assert_eq!(at(GameId::Halo4, 1.0), at(GameId::HaloReach, 1.0));
        assert_eq!(at(GameId::HaloReach, 0.0), [0, 1, 2, 3, 3, 3, 3, 7, 8, 8], "control: anisotropy off");
        assert_eq!(at(GameId::Halo3, 0.0), [0, 1, 2, 3, 3, 3, 3, 7, 8, 9], "control: Halo 3's 9 is no anisotropic entry");
        assert_eq!(at(GameId::Halo3Odst, 2.0), [0, 1, 2, 3, 4, 5, 6, 7, 7, 9], "control: 8×");
        assert_eq!(mcc_capped_filter_index(GameId::Halo2, 6, 1.0), 6, "control: a game without the table");
    }

    /// The stored modes as the samplers take them at level 1. Halo 3's
    /// "anisotropic (2) expensive" (4) is 4×, not 2×; its "(1)" is
    /// trilinear; ODST's 4 is 2×; Reach's 9 (texture array
    /// quadanisotropic) is 4×. The control: Halo 2 keeps the stored mode.
    #[test]
    fn stored_filter_modes_sample_as_each_games_table_says() {
        use BitmapFilterMode as M;
        let modes = |game: GameId| (0..10).map(|i| mcc_sampler_filter(Some(game), M::from_index(i).expect("a mode"))).collect::<Vec<_>>();
        let a4 = M::Anisotropic4Expensive;
        assert_eq!(modes(GameId::Halo3), [M::Trilinear, M::Point, M::Bilinear, M::Trilinear, a4, a4, a4, M::Bilinear, M::Point, M::Bilinear]);
        assert_eq!(modes(GameId::Halo3Odst), [M::Trilinear, M::Point, M::Bilinear, M::Trilinear, M::Anisotropic2Expensive, M::Anisotropic3Expensive, a4, a4, a4, M::Bilinear]);
        assert_eq!(modes(GameId::HaloReach), [M::Trilinear, M::Point, M::Bilinear, M::Trilinear, a4, a4, a4, M::Bilinear, M::Trilinear, a4]);
        assert_eq!(mcc_sampler_filter(Some(GameId::Halo2), M::Anisotropic2Expensive), M::Anisotropic2Expensive, "control: no table");
        assert_eq!(mcc_sampler_filter(None, M::Point), M::Point, "control: no game");
    }
}

#[cfg(test)]
mod lod_bias_tests {
    use super::LodBias;

    /// `2 − 0.25 × mode`: none at 8, Reach's default 10 is −0.5, a
    /// sharpen mode of 12 is −1. A self-illum bitmap's mode moves by
    /// `(int)(−4 · log2(height / 720))`: none at 720, −2 at 1080 (so mode 10
    /// samples unbiased), +2 at 360, clamped to 0..12. The control: the same
    /// modes not by height do not move.
    #[test]
    fn lod_bias_modes_and_the_height_shift() {
        assert_eq!(LodBias::NONE.at(1080), 0.0);
        assert_eq!(LodBias { mode: 10, by_height: false }.at(1080), -0.5);
        assert_eq!(LodBias { mode: 12, by_height: false }.at(1080), -1.0);
        let lit = LodBias { mode: 10, by_height: true };
        assert_eq!(lit.at(720), -0.5);
        assert_eq!(lit.at(1080), 0.0);
        assert_eq!(lit.at(360), -1.0);
        assert_eq!(LodBias { mode: 12, by_height: true }.at(180), -1.0, "clamped at 12");
        assert_eq!(LodBias { mode: 0, by_height: true }.at(4320), 2.0, "clamped at 0");
    }
}
