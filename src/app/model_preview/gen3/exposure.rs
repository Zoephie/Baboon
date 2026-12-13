//! The later engines' exposure model (Reach's, which Halo 4's effects and
//! the cheap particles share): the default light probe sample as effects
//! light by it, and the render target's exposure, `g_exposure` and
//! `g_alt_exposure`.

/// `c_geometry_sampler::m_default_lightprobe_sample` (MCC 0x14201E920, the
/// 360's 0x8527C000, the same floats): its dual vMF, as
/// `set_lightmap_vmf_constants` copies it into `p_lighting_constant_0..3`.
/// Each lobe is a direction with its analytical mask, then a colour with its
/// bandwidth, the lookup table's row.
pub(in crate::app::model_preview) const DEFAULT_DUAL_VMF: [[f32; 4]; 4] = [
    [-0.045971, -0.25616, 0.965541, 1.0],
    [1.754306, 1.543852, 2.033247, 0.294311],
    [-0.174406, -0.984354, 0.025111, 1.0],
    [0.289907, 0.122187, 0.0, 0.996935],
];

/// The same sample's analytical light (+76), directional: the light
/// `convert_light_for_object_lighting` hands on with no level.
#[allow(
    clippy::approx_constant,
    reason = "a sampled direction, not 1/√2; the constant's bits differ"
)]
pub(in crate::app::model_preview) const DEFAULT_LIGHT_DIRECTION: [f32; 3] =
    [-0.122788, -0.696364, 0.707107];
pub(in crate::app::model_preview) const DEFAULT_LIGHT_COLOR: [f32; 3] =
    [4.659558, 3.947189, 3.600812];

/// `effect_lightprobe_setup_lighting_constants` (the 360's 0x82ED2E90, MCC
/// sub_1405CE3C0) of the default sample, which
/// `effect_lightprobe_get_geometry_sample` returns with no level: what a lit
/// particle's `v_lighting_constant_0..3` and `p_lighting_constant_0..3` hold.
/// Effects sample the probe, so the preview's turning of the object's light
/// does not reach them [inferred: with no level, the default sample unturned].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ProbeParticleLight {
    /// `get_bright_direction` (0x8273F890): the analytical light's direction.
    pub(crate) direction: [f32; 3],
    /// `get_bright_color` (0x8273F8C0): `(c1·c1.w + c3 + c2.w²·L) / π`.
    pub(crate) bright: [f32; 3],
    /// `get_dark_color` (0x8273FA00): `(c3 + c1·(1 − c1.w)) / π`.
    pub(crate) dark: [f32; 3],
    /// `convert_to_ambient(…, true)` (0x8273FAF8): `(c1 + c3 + c2.w·L) · 0.5 / π`.
    pub(crate) ambient: [f32; 3],
}

impl ProbeParticleLight {
    /// A geometry sample's, from its dual vMF's colours (`c1`, `c3`), their
    /// masks and its analytical light (`direction`, colour `L`).
    pub(crate) fn of_sample(dual_vmf: &[[f32; 4]; 4], direction: [f32; 3], light: [f32; 3]) -> Self {
        use std::f32::consts::PI;
        let [_, first, second, third] = *dual_vmf;
        Self {
            direction,
            bright: std::array::from_fn(|at| {
                (first[at] * first[3] + third[at] + second[3] * second[3] * light[at]) / PI
            }),
            dark: std::array::from_fn(|at| (third[at] + first[at] * (1.0 - first[3])) / PI),
            ambient: std::array::from_fn(|at| {
                (first[at] + third[at] + second[3] * light[at]) * 0.5 / PI
            }),
        }
    }

    /// `effect_lightprobe_get_lightmap_tint_rgbe` (the 360's 0x82ED2F38, MCC
    /// sub_1405CE1B0), as `tint from lightmap` comes out in `default_vs`:
    /// the ambient over its exponent in 255ths of a stop (of at most one),
    /// back up by it as `initial.rgb · exp2(initial.w)`. The colour goes out
    /// as an `argb_color`, so it holds at most 1 \[inferred\].
    /// `s_lightmap_sample::get_intensity(…, true)` (the 360's 0x8273F820):
    /// the ambient's luminance, `0.3 r + 0.59 g + 0.11 b`, which a cheap
    /// emitter's lighting packs (`effects_submit_cheap_attachments`).
    pub(crate) fn intensity(&self) -> f32 {
        self.ambient[0] * 0.3 + self.ambient[1] * 0.59 + self.ambient[2] * 0.11
    }

    pub(crate) fn lightmap_tint(&self) -> [f32; 3] {
        let ambient = self.ambient;
        let brightest = ambient[0].max(ambient[1]).max(ambient[2]).max(1e-4);
        let exponent = (brightest.log2().clamp(0.0, 1.0) * 255.0).floor() / 255.0;
        ambient.map(|channel| (channel * 2f32.powf(-exponent)).min(1.0) * 2f32.powf(exponent))
    }
}

/// The default sample's [`ProbeParticleLight`].
pub(crate) fn probe_particle_light() -> ProbeParticleLight {
    ProbeParticleLight::of_sample(&DEFAULT_DUAL_VMF, DEFAULT_LIGHT_DIRECTION, DEFAULT_LIGHT_COLOR)
}

/// The default sample's [`ProbeParticleLight::lightmap_tint`].
#[cfg(test)]
pub(crate) fn probe_lightmap_tint() -> [f32; 3] {
    probe_particle_light().lightmap_tint()
}

/// What marks a set's ten lighting constants as an effect lightprobe's
/// [`ProbeParticleLight`] ([`pack_probe_lighting`]) rather than a Halo 3
/// probe's `ravi_constants`: row 9's w, a value no packed SH coefficient
/// takes (bits compared, -3.4e38).
const PROBE_MARK: u32 = 0xFF7F_BEEF;

/// An effect lightprobe's light as a set's ten lighting constants (rows 0–3:
/// direction, bright, dark, ambient; row 9's w the mark), so it reaches both
/// the vertices (`ParticleDraw::lighting`) and the level's particle block.
pub(crate) fn pack_probe_lighting(light: &ProbeParticleLight) -> [[f32; 4]; 10] {
    let row = |v: [f32; 3]| [v[0], v[1], v[2], 0.0];
    let mut rows = [[0.0; 4]; 10];
    rows[0] = row(light.direction);
    rows[1] = row(light.bright);
    rows[2] = row(light.dark);
    rows[3] = row(light.ambient);
    rows[9][3] = f32::from_bits(PROBE_MARK);
    rows
}

/// The lightprobe a set's constants carry ([`pack_probe_lighting`]), else the
/// default sample's (an object with no level around it).
pub(crate) fn probe_of_lighting(lighting: &[[f32; 4]; 10]) -> ProbeParticleLight {
    if lighting[9][3].to_bits() != PROBE_MARK {
        return probe_particle_light();
    }
    let xyz = |row: [f32; 4]| [row[0], row[1], row[2]];
    ProbeParticleLight { direction: xyz(lighting[0]), bright: xyz(lighting[1]), dark: xyz(lighting[2]), ambient: xyz(lighting[3]) }
}

/// `c_camera_fx_values::g_HDR_target_stops`: the lit target holds light this
/// many stops down, and the final composite brings it back.
const HDR_TARGET_STOPS: f32 = 3.0;

/// `2^HDR_TARGET_STOPS`, what the lit target divides light by. The stops are
/// whole, so the power is a shift.
const HDR_TARGET_DARK: f32 = (1u32 << (HDR_TARGET_STOPS as u32)) as f32;

/// Reach's `get_render_exposure` at the default `camera_fx_settings`' 0 stops
/// and a white point of 1 (the 360's 0x8272B0F8; MCC's not located).
pub(in crate::app::model_preview) const DEFAULT_RENDER_EXPOSURE: f32 = 1.0;

/// `globals\defaults\default.camera_fx_settings`' `self illum preferred` and
/// `self illum scale`, both fixed.
const SELF_ILLUM_PREFERRED: f32 = 0.0;
const SELF_ILLUM_SCALE: f32 = 0.3;

/// `get_render_exposure` (the 360's 0x8272B0F8) with an area screen effect's
/// `stops` (boost less deboost), which `c_player_view::render` hands
/// `setup_camera_fx_parameters` before the scene draws: `2^stops` up on the
/// default's, with no adaptation.
fn render_exposure(stops: f32) -> f32 {
    DEFAULT_RENDER_EXPOSURE * 2f32.powf(stops)
}

/// `get_illum_render_scale` (the 360's 0x8272B198): self-illumination moves
/// by `self illum scale` of the stops, so it scales by
/// `2^(illum − stops)`. 1 at no stops.
fn illum_render_scale(stops: f32) -> f32 {
    let illum = (stops - SELF_ILLUM_PREFERRED) * SELF_ILLUM_SCALE + SELF_ILLUM_PREFERRED;
    2f32.powf(illum - stops)
}

/// `restore_render_target_globals_with_exposure` (the 360's 0x82666F08):
/// `g_exposure`, and the vertex shaders' `v_exposure` alike. Exposure brought
/// down by the target's stops, the stops' factor, exposure, alpha. `stops`
/// is what the area screen effects come to; 0 without one.
pub(crate) fn stops_exposure(stops: f32) -> [f32; 4] {
    let exposure = render_exposure(stops);
    [exposure / HDR_TARGET_DARK, HDR_TARGET_DARK, exposure, 1.0]
}

/// The same's `g_alt_exposure` and `v_alt_exposure`: self-illumination's
/// scale, and it under the same. That `.x` is the illum scale itself is
/// lighting.md's reading of 0x82666F08, not re-read with stops on.
pub(crate) fn stops_alt_exposure(stops: f32) -> [f32; 4] {
    let (illum, exposure) = (illum_render_scale(stops), render_exposure(stops));
    [illum, illum * exposure / HDR_TARGET_DARK, exposure, 0.0]
}

#[cfg(test)]
mod tests {
    use crate::app::model_preview::reach::screen_noise::REACH_DARK_MULTIPLIER;
    use super::*;

    /// `get_render_exposure` and `get_illum_render_scale` at the screen
    /// effects' stops: everything lit by `2^s`, self-illumination by
    /// `2^(0.3s)`; at none, as before.
    #[test]
    fn reach_exposure_moves_by_the_stops_and_illumination_by_less() {
        assert_eq!(stops_exposure(0.0), [1.0 / 8.0, 8.0, 1.0, 1.0]);
        assert_eq!(stops_alt_exposure(0.0), [1.0, 1.0 / 8.0, 1.0, 0.0]);
        assert_eq!(stops_exposure(1.0), [2.0 / 8.0, 8.0, 2.0, 1.0]);
        let alt = stops_alt_exposure(1.0);
        assert!((alt[0] - 2f32.powf(-0.7)).abs() < 1e-6, "{alt:?}");
        assert!((alt[1] - 2f32.powf(0.3) / 8.0).abs() < 1e-6, "{alt:?}");
        assert_eq!(alt[2], 2.0);
        assert!(
            stops_alt_exposure(-2.0)[1] < stops_alt_exposure(0.0)[1],
            "a deboost darkens"
        );
    }
    #[test]
    fn the_lit_target_is_three_stops_down_and_comes_back_up_by_as_much() {
        assert_eq!(HDR_TARGET_DARK, 2f32.powf(HDR_TARGET_STOPS));
        assert_eq!(HDR_TARGET_DARK, REACH_DARK_MULTIPLIER);
    }
}

#[cfg(test)]
mod probe_tests {
    use super::*;

    /// REACH-FX-AUDIT: an effect lightprobe packed into a set's lighting
    /// constants comes back whole, and the default sample's is the preview's
    /// probe. A darker sample (a shaded object's: its colours a tenth) lights
    /// a particle a tenth as bright, ambient and lightmap tint alike.
    /// Control: unmarked constants (a Halo 3 probe's `ravi_constants`, or
    /// none) read as the default sample.
    #[test]
    fn a_packed_lightprobe_comes_back_and_unmarked_constants_are_the_default() {
        let default = probe_particle_light();
        let mut dark = DEFAULT_DUAL_VMF;
        for row in [1, 3] {
            for channel in 0..3 {
                dark[row][channel] *= 0.1;
            }
        }
        let shaded = ProbeParticleLight::of_sample(&dark, DEFAULT_LIGHT_DIRECTION, DEFAULT_LIGHT_COLOR.map(|c| c * 0.1));
        assert_eq!(probe_of_lighting(&pack_probe_lighting(&shaded)), shaded);
        for channel in 0..3 {
            assert!((shaded.ambient[channel] - default.ambient[channel] * 0.1).abs() < 1e-6);
        }
        assert!(shaded.lightmap_tint()[0] < default.lightmap_tint()[0]);
        assert_eq!(ProbeParticleLight::of_sample(&DEFAULT_DUAL_VMF, DEFAULT_LIGHT_DIRECTION, DEFAULT_LIGHT_COLOR), default);
        assert_eq!(probe_of_lighting(&[[0.0; 4]; 10]), default, "the control: unmarked constants");
        let luminance = default.ambient[0] * 0.3 + default.ambient[1] * 0.59 + default.ambient[2] * 0.11;
        assert!((default.intensity() - luminance).abs() < 1e-6 && (shaded.intensity() - luminance * 0.1).abs() < 1e-5, "`get_intensity`: the ambient's luminance");
        let mut sh = [[0.5; 4]; 10];
        sh[9][3] = -3.0e38;
        assert_eq!(probe_of_lighting(&sh), default, "the control: a near value is not the mark");
    }
}
