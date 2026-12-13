//! Halo 4's bloom settings: a camera fx's bloom fields, the preview's view
//! and the hologram camera fx's.

/// What a chain runs on: a camera fx's bloom fields.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct H4BloomSettings {
    pub(in crate::app::model_preview::h4) highlight: f32,
    pub(in crate::app::model_preview::h4) inherent: f32,
    pub(in crate::app::model_preview::h4) self_illum: f32,
    pub(in crate::app::model_preview::h4) intensity: f32,
    pub(in crate::app::model_preview::h4) large: [f32; 3],
    pub(in crate::app::model_preview::h4) medium: [f32; 3],
    pub(in crate::app::model_preview::h4) small: [f32; 3],
    /// `GenerateBloomSource`'s entry 4, "no color grading, no self-illum,
    /// with alpha preservation (used for Hologram)": intensity by luminance,
    /// the source's alpha kept, and the chain's output read before its last
    /// `kernel_5` (MCC hands the final composite surface 19, which then holds
    /// `blur_11_horizontal` of the result; `holograms.md` §3).
    pub(in crate::app::model_preview::h4) hologram: bool,
}

/// The preview camera fx's bloom (`h4::lighting::H4_PREVIEW_STOPS` says
/// whose): `bloom_highlight`, `bloom_inherent`, `bloom_self_illum`,
/// `bloom_intensity` and the three colours of `m80_cam_fx_global`.
pub(in crate::app::model_preview) const VIEW_BLOOM: H4BloomSettings = H4BloomSettings {
    highlight: 0.05,
    inherent: 0.0,
    self_illum: 5.0,
    intensity: 3.0,
    large: [1.0; 3],
    medium: [1.0; 3],
    small: [1.0; 3],
    hologram: false,
};

/// `rasterizer_globals`' `Hologram Camera FX`,
/// `globals\defaults\hologram.camera_fx_settings`.
const HOLOGRAM_BLOOM: H4BloomSettings = H4BloomSettings {
    highlight: 0.1,
    inherent: 0.0,
    self_illum: 0.0,
    intensity: 0.7,
    large: [0.0; 3],
    medium: [0.1, 0.2, 0.3],
    small: [0.1, 0.2, 0.3],
    hologram: true,
};

impl H4BloomSettings {
    /// A camera fx tag's bloom fields, to check the constants against.
    #[cfg(test)]
    pub(in crate::app::model_preview) fn read(root: blam_tags::TagStruct<'_>) -> Self {
        let real = |holder: &str, name: &str| {
            root.descend(holder)
                .and_then(|holder| holder.read_real(name))
                .unwrap_or(0.0)
        };
        let color = |holder: &str, name: &str| {
            let color = root
                .descend(holder)
                .and_then(|holder| holder.field(name))
                .and_then(|field| field.value());
            match color {
                Some(blam_tags::TagFieldData::RealRgbColor(color)) => {
                    [color.red, color.green, color.blue]
                }
                _ => [0.0; 3],
            }
        };
        Self {
            highlight: real("bloom_highlight", "highlight bloom"),
            inherent: real("bloom_inherent", "inherent bloom"),
            self_illum: real("bloom_self_illum", "self-illum bloom bloom"),
            intensity: real("bloom_intensity", "bloom intensity"),
            large: color("bloom_large_color", "large color"),
            medium: color("bloom_medium_color", "medium color"),
            small: color("bloom_small_color", "small color"),
            hologram: false,
        }
    }

    /// The hologram chain, its highlight and inherent bloom scaled by
    /// `GetHologramBloomIntensityScale` (`RenderHolograms`, X360 0x829B63C8).
    pub(in crate::app::model_preview) fn hologram(distance_scale: f32) -> Self {
        Self {
            highlight: HOLOGRAM_BLOOM.highlight * distance_scale,
            inherent: HOLOGRAM_BLOOM.inherent * distance_scale,
            ..HOLOGRAM_BLOOM
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_root;
    use crate::core::game::GameId;

    /// The hologram's chain scales only highlight and inherent bloom by its
    /// distance, and keeps its own camera fx's intensity and colours.
    #[test]
    fn a_hologram_scales_highlight_and_inherent_bloom_by_distance() {
        let far = H4BloomSettings::hologram(3.0);
        assert!((far.highlight - 0.3).abs() < 1e-6);
        assert_eq!(far.inherent, 0.0);
        assert_eq!((far.intensity, far.small), (0.7, [0.1, 0.2, 0.3]));
        assert!(far.hologram && !VIEW_BLOOM.hologram);
    }

    /// With `BLAM_TEST_H4EK`: the view's bloom is `m80_cam_fx_global`'s and the
    /// hologram's is the hologram camera fx's.
    #[test]
    fn the_bloom_settings_are_their_tags() {
        let Some(root) = kit_root(GameId::Halo4) else {
            return;
        };
        let read =
            |path: &str| blam_tags::TagFile::read(std::path::Path::new(&root).join(path)).unwrap();
        let m80 = read("environments/solo/m80_delta/m80_cam_fx_global.camera_fx_settings");
        assert_eq!(H4BloomSettings::read(m80.root()), VIEW_BLOOM);
        let hologram = read("globals/defaults/hologram.camera_fx_settings");
        assert_eq!(
            H4BloomSettings {
                hologram: true,
                ..H4BloomSettings::read(hologram.root())
            },
            HOLOGRAM_BLOOM
        );
    }
}
