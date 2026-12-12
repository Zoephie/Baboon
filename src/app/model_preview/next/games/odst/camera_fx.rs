//! ODST's camera effects: Halo 3's (`games::halo3::camera_fx`) with the two
//! differences ODST's `c_camera_fx_values::update` (`0x14091C830`, against
//! Ares `render/camera_fx_settings.cpp:616`) shows, 1-odst-level.md 4.6:
//!
//! - a fifth source: `choose_valid_parameter` (`0x14091B950`) walks script →
//!   **the vision mode's `camera fx overlay`** → cluster palette tag →
//!   scenario → globals default. The overlay is passed only while the
//!   screen effect's vision mode is above 0.9
//!   (`c_player_view::setup_camera_fx_parameters(boost, vision > 0.9)`,
//!   `0x14093A8F0`); the tag is the scenario's `vision mode override`, else
//!   `rasterizer_globals`' `Vision Mode Settings` (`visr::vision_mode_path`).
//! - the palette entry's `override inherent bloom` / `bloom intensity` are
//!   never read (Ares `:681`, `:693` apply them in Halo 3).
//!
//! ODST's tag has no SSAO, colour grading or light shafts, which the Halo 3
//! frame does not draw either. The exposure maths, the bloom chain and the
//! still view's clamp are Halo 3's (the same `2^S / 1.4938016`).

use crate::app::model_preview::next::games::halo3::camera_fx::{CameraFxLayer, CameraFxValues, PaletteOverride, Param, camera_fx_values};

/// `choose_valid_parameter` over `levels` in order: the first whose struct
/// does not say `use default`, else the last level present.
fn choose<T: Copy>(levels: &[Option<&CameraFxLayer>], get: impl Fn(&CameraFxLayer) -> Param<T>) -> Option<Param<T>> {
    let mut chosen = None;
    for layer in levels.iter().flatten() {
        let p = get(layer);
        chosen = Some(p);
        if !p.use_default {
            break;
        }
    }
    chosen
}

/// The palette entry as ODST applies it: its bloom override dropped.
pub fn odst_palette(palette: &PaletteOverride) -> PaletteOverride {
    PaletteOverride { override_inherent_bloom: false, ..*palette }
}

/// ODST's `c_camera_fx_values::update` for a still view: `overlay` (the
/// vision mode's tag, `Some` only while vision mode is on) before the
/// cluster's, scenario's and default levels; then the palette's exposure
/// overrides, its bloom override never.
pub fn odst_camera_fx_values(
    overlay: Option<&CameraFxLayer>,
    cluster: Option<&CameraFxLayer>,
    scenario: Option<&CameraFxLayer>,
    default: Option<&CameraFxLayer>,
    palette: Option<&PaletteOverride>,
) -> CameraFxValues {
    let palette = palette.map(odst_palette);
    // Halo 3's selection over the three levels and its palette rules: what
    // the overlay does not decide.
    // ODST's engine has no SSAO, colour grading or lightshafts (module doc).
    let Some(overlay) = overlay else { return camera_fx_values(cluster, scenario, default, palette.as_ref()).without_halo3_post() };
    let engine = CameraFxLayer::engine_defaults();
    let levels = [Some(overlay), cluster, scenario, default.or(Some(&engine))];
    let pick = |get: fn(&CameraFxLayer) -> Param<f32>| choose(&levels, get).map_or(0.0, |p| p.value);
    let mut exposure = choose(&levels, |l| l.exposure).map_or(engine.exposure.value, |p| p.value);
    if let Some(palette) = &palette {
        if palette.force_exposure {
            exposure.stops = palette.forced_exposure;
            exposure.auto = false;
        }
        if palette.force_auto_exposure {
            exposure.auto = true;
            exposure.brightness = palette.forced_exposure;
        }
        if palette.override_exposure_bounds {
            exposure.min = palette.exposure_min;
            exposure.max = palette.exposure_max;
        }
    }
    let color = |i: usize| choose(&levels, |l| l.bloom_colors[i]).map_or([1.0; 3], |p| p.value);
    CameraFxValues {
        exposure,
        anti_bloom: pick(|l| l.anti_bloom),
        bloom_point: pick(|l| l.bloom_point),
        bloom_inherent: pick(|l| l.bloom_inherent),
        bloom_intensity: pick(|l| l.bloom_intensity),
        bloom_colors: [color(0), color(1), color(2)],
        self_illum_preferred: pick(|l| l.self_illum_preferred),
        self_illum_scale: pick(|l| l.self_illum_scale),
        ..CameraFxValues::default().without_halo3_post()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ODST has none of Halo 3's three later passes, whatever its levels
    /// say: the engine defaults (SSAO `enable`) and a Halo 3-style layer with
    /// grading and lightshafts on both come out off; the control is Halo 3's
    /// own selection, which keeps them.
    #[test]
    fn odst_turns_off_halo3_post() {
        use crate::app::model_preview::next::games::halo3::camera_fx::{ColorGrading, Lightshafts};
        let mut l = CameraFxLayer::engine_defaults();
        l.grading = Param::new(false, ColorGrading { enabled: true, ..ColorGrading::OFF });
        l.lightshafts = Param::new(false, Lightshafts::defaults(true));
        let halo3 = camera_fx_values(Some(&l), None, None, None);
        assert!(halo3.grading.enabled && halo3.lightshafts.enabled && halo3.ssao.enabled, "the control");
        for v in [odst_camera_fx_values(None, Some(&l), None, None, None), odst_camera_fx_values(Some(&l), None, None, None, None)] {
            assert!(!v.grading.enabled && !v.lightshafts.enabled && !v.ssao.enabled);
        }
    }
    use crate::app::model_preview::next::games::halo3::camera_fx::Exposure;

    fn layer(stops: f32, bloom_point: f32) -> CameraFxLayer {
        let mut l = CameraFxLayer::engine_defaults();
        l.exposure = Param::new(false, Exposure { auto: false, stops, min: -6.0, max: 6.0, brightness: 0.0, blend_speed: 0.05, delay: 0.5 });
        l.bloom_point = Param::new(false, bloom_point);
        l
    }

    /// The overlay wins over every other level while it is passed; a
    /// parameter it leaves at `use default` falls through to the cluster;
    /// without it the values are Halo 3's selection less Halo 3's later
    /// passes (the control; `odst_turns_off_halo3_post` gates those).
    #[test]
    fn the_vision_overlay_comes_before_the_cluster() {
        let cluster = layer(2.0, 3.0);
        let scenario = layer(1.0, 1.5);
        let mut overlay = layer(-1.0, 9.0);
        overlay.bloom_point.use_default = true;
        let on = odst_camera_fx_values(Some(&overlay), Some(&cluster), Some(&scenario), None, None);
        assert_eq!(on.exposure.stops, -1.0, "the overlay's exposure");
        assert_eq!(on.bloom_point, 3.0, "its use-default bloom point falls to the cluster");
        let off = odst_camera_fx_values(None, Some(&cluster), Some(&scenario), None, None);
        assert_eq!(off.exposure.stops, 2.0);
        assert_eq!(off, camera_fx_values(Some(&cluster), Some(&scenario), None, None).without_halo3_post());
    }

    /// ODST never applies the palette's bloom override, Halo 3 does (the
    /// control); its exposure overrides still apply.
    #[test]
    fn the_palette_bloom_override_is_not_applied() {
        let base = layer(0.0, 1.2);
        let underwater = PaletteOverride::from_bits(0x09, -3.0, (0.0, 0.0), 1.5, 0.0);
        let halo3 = camera_fx_values(None, Some(&base), None, Some(&underwater));
        assert_eq!((halo3.bloom_inherent, halo3.bloom_intensity), (1.5, 0.0));
        for overlay in [None, Some(&base)] {
            let odst = odst_camera_fx_values(overlay, None, Some(&base), None, Some(&underwater));
            assert_eq!((odst.bloom_inherent, odst.bloom_intensity), (base.bloom_inherent.value, base.bloom_intensity.value));
            assert_eq!(odst.exposure.stops, -3.0, "force exposure still applies");
        }
    }
}
