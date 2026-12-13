//! Halo 3's camera effects for a still view: which `camera_fx_settings`
//! each parameter comes from, the exposure the lit passes multiply by, and
//! the post chain (bloom threshold, three bloom levels, composite, tone
//! curve) as full-screen stages. Owned by B-6.
//!
//! Sources (1-h3-level.md part C):
//! - Selection: `c_camera_fx_values::update` with `choose_valid_parameter`
//!   per parameter struct (MCC `sub_1802877EC`, `sub_180287798`; Ares
//!   `camera_fx_settings.cpp:585-614`): script → cluster palette entry →
//!   scenario `camera effects` → `globals\default`, each level skipped while
//!   the struct says `use default`; the last level reached wins. The script
//!   level never wins in the shipped game (C.2.1), so it is left out.
//! - Palette overrides (C.2.2): force exposure, force auto-exposure (whose
//!   brightness is the entry's `forced exposure`), exposure bounds, inherent
//!   bloom with bloom intensity.
//! - Exposure (C.2.6): `g_exposure.x = 2^stops / 1.4938016` (white point 1,
//!   so 0.66943 × 2^stops); `g_exposure.y = 2^g_HDR_target_stops = 128`;
//!   `g_alt_exposure = (illum, illum × exposure, 0, 0)` with
//!   `illum = 2^((S − preferred)·scale + preferred − S)`
//!   (`setup_render_target_globals_with_exposure`, MCC `sub_180278EE0`).
//! - Post chain (C.4, C.6): threshold `C × max(I·inherent, I − T)/I` with
//!   `T = max(2^(S·anti_bloom), 1) × bloom_point / 1.4938016`; bloom
//!   `G(I′·S·B0 + up(G(I′·M·B1 + up(G(I·L·B2)))))` with the 11-tap binomial
//!   blur; composite `c = min(LDR + bloom, 1)`, `1.5c − 0.5c³`, × 15/16 (the
//!   identity grading LUT), sRGB.
//!
//! A still view has no metering: an auto-exposure level is held at the
//! exposure the engine approaches from its initial 0 stops, the target
//! clamped into the tag's `[min, max]` (C.3.1: "the engine can only ever be
//! in that range") [inferred: the metered target is not computed].
//!
//! The frame's targets are all the scene's size (B-2's `TargetDesc`), so
//! each quarter-, sixteenth- and sixty-fourth-resolution bloom level is kept
//! block-constant in a full-size target: texel `i` of a level `s` pixels a
//! texel is the `s`×`s` block from pixel `i·s`. Every pass reads the levels
//! bilinearly at level coordinates, as the game reads its smaller surfaces,
//! and each level is blurred in its own texels ([`BloomChain`]).
//!
//! W4 adds the three parameter structs MCC's tag carries past self-illum
//! (the kit's HLSL under `tags/shaders/*_hlsl.hlsl_include` is the source of
//! each pass; Ares `render/screen_postprocess.cpp`, `render/color_grading.cpp`;
//! MCC `halo3.dll` read where it differs):
//!
//! - **SSAO** (`c_screen_postprocess::render_ssao`, MCC `sub_18029B650`):
//!   after the albedo pass, `ssao` (depth + normal) → `ssao_blur` → `ssao_blur`
//!   multiplied into the albedo target. MCC gates it on the console global
//!   `ssao_enable` (`dword_1846BBA18`), which starts at 0 (zero-filled
//!   `.data`; only the `ssao_enable` script function writes it), so the tag's
//!   `enable` bit is read only after `ssao_enable -1`: [`SsaoConsole`]
//!   defaults to [`SsaoConsole::Off`]. MCC writes all three normal rows to
//!   the one register `k_ps_ssao_mv_1` (5177346), so only the last row (the
//!   negated camera up) survives; the other two are taken as zero
//!   [inferred: never written]. This frame's lit passes compute their own
//!   albedo, so the multiplied albedo target is not read back (module doc of
//!   `level_frame`): the pass runs, the picture does not change.
//! - **Colour grading** (`update_color_grading`, Ares `color_grading.cpp:681`):
//!   a 16³ LUT built on the CPU from the chosen struct (curves, brightness and
//!   contrast, colour balance, HSL + vibrance, colorize, selective colour),
//!   stored as truncated bytes, sampled trilinearly by the composite at
//!   `c·15/16 + 1/32` ([`grading_lut`], [`grade`]). A still view's blend
//!   factor has reached 1, so the new LUT alone is read. MCC leaves
//!   `color_grading_enable` on (`byte_1808AD092` = 1).
//! - **Lightshafts** (`render_lightshafts`, MCC `sub_18029BA94`): after the
//!   composite (which then writes the albedo target instead of the screen),
//!   `lightshafts` (colour + depth) → `downsample_4x4_gaussian` → two
//!   `radial_blur`s → added to the composite. MCC leaves
//!   `lightshafts_enable` on (`byte_1808AD02C` = 1). The pass reads the
//!   depth target itself (surface 3, `depth_stencil`, as `render_water`
//!   binds it): the device depth, at most 1, against `depth clamp`, so its
//!   mask `saturate(2·depth/clamp − 2)` is zero for every clamp of at least
//!   1, which every kit tag has. That is the game's arithmetic, ported as is.
//!   The frame's targets are full size, so the quarter-resolution steps run at
//!   full resolution [inferred: equal in extent, not in sampling].

use std::fmt::Write as _;
use std::sync::Arc;

use blam_sim::render::camera_fx_settings::{CameraFxSettings, parameter_flag};

use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::{DepthConvention, mat_vec};
use crate::app::model_preview::next::gpu::ShaderId;
use crate::app::model_preview::next::stages::StageKind;

/// `tone_curve_white_point / 1.4938016` with the white point at 1: the
/// constant every exposure carries (C.2.6).
pub const WHITE_POINT_SCALE: f32 = 1.0 / 1.493_801_6;

/// `g_HDR_target_stops` (MCC `0x1808AC5C0`, 7.0): the dark target holds
/// light `2^7 = 128` times down.
pub const HDR_TARGET_STOPS: f32 = 7.0;

const USE_DEFAULT: &str = "use default (ignore these values)";
const AUTO: &str = "auto-adjust target";
const ENABLE: &str = "enable";

/// One parameter struct as a level states it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Param<T> {
    pub use_default: bool,
    pub value: T,
}

impl<T> Param<T> {
    pub fn new(use_default: bool, value: T) -> Self {
        Self { use_default, value }
    }
}

/// The `exposure` struct.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Exposure {
    /// `auto-adjust target`.
    pub auto: bool,
    /// The fixed target, in stops.
    pub stops: f32,
    pub min: f32,
    pub max: f32,
    /// `auto-exposure screen brightness`, as stops (the postprocess stores
    /// `log2` of the authored value, C.2.5).
    pub brightness: f32,
    /// `blend speed (0-1)`: the share of the way to the target an
    /// adapting exposure moves a frame ([`ExposureMeter::update`]).
    pub blend_speed: f32,
    /// `auto-exposure delay`, seconds: how far back the target history the
    /// adaptation looks ([`ExposureMeter::update`]).
    pub delay: f32,
}

/// `s_ssao_parameter` (Ares `camera_fx_settings.h:58`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ssao {
    /// Flag bit 1, `enable`.
    pub enabled: bool,
    pub intensity: f32,
    pub radius: f32,
    pub sample_z_threshold: f32,
}

impl Ssao {
    /// `s_ssao_parameter::set(1, 0.75, 0.5, …)`: the values both the engine
    /// defaults and tool's fill give, with `enabled` as the caller says.
    pub const fn filled(enabled: bool) -> Self {
        Self { enabled, intensity: 1.0, radius: 0.75, sample_z_threshold: 0.5 }
    }
}

/// `s_lightshafts` (Ares `camera_fx_settings.h:156`); angles in degrees, as
/// the tag stores them and `render_lightshafts` converts them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lightshafts {
    /// Flag bit 1, `enable`.
    pub enabled: bool,
    pub pitch: f32,
    pub heading: f32,
    pub tint: [f32; 3],
    pub depth_clamp: f32,
    pub intensity_clamp: f32,
    pub falloff_radius: f32,
    pub intensity: f32,
    pub blur_radius: f32,
}

impl Lightshafts {
    /// `s_lightshafts::set_defaults` (Ares `camera_fx_settings.cpp:272`),
    /// which tool's fill repeats; `enabled` as the caller says.
    pub const fn defaults(enabled: bool) -> Self {
        Self {
            enabled,
            pitch: 45.0,
            heading: 0.0,
            tint: [1.0; 3],
            depth_clamp: 5000.0,
            intensity_clamp: 0.0,
            falloff_radius: 0.5,
            intensity: 2.0,
            blur_radius: 1.0,
        }
    }
}

/// A curves editor element, its curves sampled where the LUT reads them:
/// the engine evaluates each curve only at a lattice input `i/16` (curves
/// come first in `update_color_grading`, so their input is the lattice).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradingCurves {
    /// Per channel (R, G, B), `curve.evaluate_scalar(i/16, 1)` for `i` in
    /// 0..16; in `Brightness` mode (`m_mode == 1`) the brightness curve
    /// stands in all three.
    pub samples: [[f32; 16]; 3],
}

/// `s_color_grading_parameter` as the LUT reads it: each block's first
/// element when the block has one and its flags are not zero (the engine's
/// `p != nullptr && p->m_flags != 0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorGrading {
    /// Flag bit 1, `enable`.
    pub enabled: bool,
    pub curves: Option<GradingCurves>,
    /// Brightness, contrast.
    pub brightness_contrast: Option<[f32; 2]>,
    /// Hue (degrees), saturation, lightness, vibrance.
    pub hslv: Option<[f32; 4]>,
    /// Blend factor, hue, saturation, lightness.
    pub colorize: Option<[f32; 4]>,
    /// Reds, yellows, greens, cyans, blues, magentas, whites, neutrals,
    /// blacks: each (cyan, magenta, yellow, black).
    pub selective: Option<[[f32; 4]; 9]>,
    /// Shadows, midtones, highlights: each (cyan-red, magenta-green,
    /// yellow-blue).
    pub balance: Option<[[f32; 3]; 3]>,
}

impl ColorGrading {
    /// `set_defaults(flags, 0.5)` with no blocks: grading off.
    pub const OFF: Self = Self { enabled: false, curves: None, brightness_contrast: None, hslv: None, colorize: None, selective: None, balance: None };
}

/// The console global `ssao_enable` (`s_nUseSSAO`, MCC `dword_1846BBA18`):
/// `-1` reads the tag's `enable` bit, `0` forces SSAO off, `1` on. MCC
/// starts it at 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SsaoConsole {
    /// `-1`: the tag decides.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    Tag,
    /// `0`, the game's starting value.
    #[default]
    Off,
    /// `1`.
    #[allow(dead_code)]
    On,
}

/// One level's `camera_fx_settings`, the parameters a still view reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFxLayer {
    pub exposure: Param<Exposure>,
    /// `auto_exposure_sensitivity`: the exposure surface's mix of the log of
    /// the mean intensity (1) and the mean of the log (0).
    pub exposure_sensitivity: Param<f32>,
    pub anti_bloom: Param<f32>,
    pub bloom_point: Param<f32>,
    pub bloom_inherent: Param<f32>,
    pub bloom_intensity: Param<f32>,
    /// Large, medium, small.
    pub bloom_colors: [Param<[f32; 3]>; 3],
    pub self_illum_preferred: Param<f32>,
    pub self_illum_scale: Param<f32>,
    /// A tag without the struct (ODST's, Reach's) says `use default` with
    /// the pass off.
    pub ssao: Param<Ssao>,
    pub grading: Param<ColorGrading>,
    pub lightshafts: Param<Lightshafts>,
}

/// The curves of a curves editor element, sampled at the lattice
/// (`c_function_definition::evaluate_scalar(x, 1)`); a curve that does not
/// parse leaves its channel the identity.
fn sample_curve(data: &[u8]) -> [f32; 16] {
    let identity: [f32; 16] = std::array::from_fn(|i| i as f32 / 16.0);
    match blam_tags::BlobFunction::parse(data) {
        Ok(curve) => identity.map(|x| curve.evaluate(x, 1.0)),
        Err(_) => identity,
    }
}

/// The colour grading struct of a decoded tag (module doc).
fn grading_from_tag(cfxs: &CameraFxSettings) -> Param<ColorGrading> {
    let Some(g) = &cfxs.color_grading else { return Param::new(true, ColorGrading::OFF) };
    fn first<T>(block: &Option<Vec<T>>, on: impl Fn(&T) -> bool) -> Option<&T> {
        block.as_ref().and_then(|b| b.first()).filter(|e| on(e))
    }
    let curves = first(&g.m_curves_editor, |e| e.flags.bits != 0).map(|e| {
        let brightness = e.mode.name().is_some_and(|m| m.eq_ignore_ascii_case("brightness"));
        let samples = if brightness {
            [sample_curve(&e.brightness_curve.mapping.data.0); 3]
        } else {
            [sample_curve(&e.red_curve.mapping.data.0), sample_curve(&e.green_curve.mapping.data.0), sample_curve(&e.blue_curve.mapping.data.0)]
        };
        GradingCurves { samples }
    });
    let cmyb = |c: &blam_tags_definitions::render::color_grading::ColorGradingCmybStruct| [c.cyan, c.magenta, c.yellow, c.black];
    let cmy = |c: &blam_tags_definitions::render::color_grading::ColorGradingCmyStruct| [c.cyan_red, c.magenta_green, c.yellow_blue];
    let grading = ColorGrading {
        enabled: parameter_flag(&g.m_flags, ENABLE),
        curves,
        brightness_contrast: first(&g.m_brightness_contrast, |e| e.flags.bits != 0).map(|e| [e.brightness, e.contrast]),
        hslv: first(&g.hue_saturation_lightness_vibrance, |e| e.flags.bits != 0)
            .map(|e| [e.hue, e.saturation, e.lightness, e.vibrance]),
        colorize: first(&g.m_colorize_effect, |e| e.flags.bits != 0).map(|e| [e.blendfactor, e.hue, e.saturation, e.lightness]),
        selective: first(&g.m_selective_color, |e| e.flags.bits != 0).map(|e| {
            [
                cmyb(&e.reds),
                cmyb(&e.yellows),
                cmyb(&e.greens),
                cmyb(&e.cyans),
                cmyb(&e.blues),
                cmyb(&e.magentas),
                cmyb(&e.whites),
                cmyb(&e.neutrals),
                cmyb(&e.blacks),
            ]
        }),
        balance: first(&g.m_color_balance, |e| e.flags.bits != 0).map(|e| [cmy(&e.shadows), cmy(&e.midtones), cmy(&e.highlights)]),
    };
    Param::new(parameter_flag(&g.m_flags, USE_DEFAULT), grading)
}

impl CameraFxLayer {
    /// The parameters of a tag already through E-F's
    /// `camera_fx_settings_postprocess` (so the absent structs hold their
    /// fills and the brightness is in stops).
    pub fn from_tag(cfxs: &CameraFxSettings) -> Self {
        let e = &cfxs.exposure;
        let color = |c: &blam_tags::math::RealRgbColor| [c.red, c.green, c.blue];
        Self {
            exposure: Param::new(
                parameter_flag(&e.flags, USE_DEFAULT),
                Exposure {
                    auto: parameter_flag(&e.flags, AUTO),
                    stops: e.exposure,
                    min: e.minimum,
                    max: e.maximum,
                    brightness: e.auto_exposure_screen_brightness,
                    blend_speed: e.blend_speed_0_1,
                    delay: e.auto_exposure_delay,
                },
            ),
            exposure_sensitivity: Param::new(
                parameter_flag(&cfxs.auto_exposure_sensitivity.flags, USE_DEFAULT),
                cfxs.auto_exposure_sensitivity.sensitivity_0_1,
            ),
            anti_bloom: cfxs
                .auto_exposure_anti_bloom
                .as_ref()
                .map_or(Param::new(true, 0.0), |a| Param::new(parameter_flag(&a.flags, USE_DEFAULT), a.anti_bloom_0_1)),
            bloom_point: Param::new(parameter_flag(&cfxs.bloom_point.flags, USE_DEFAULT), cfxs.bloom_point.bloom_point),
            bloom_inherent: Param::new(
                parameter_flag(&cfxs.bloom_inherent.flags, USE_DEFAULT),
                cfxs.bloom_inherent.inherent_bloom,
            ),
            bloom_intensity: Param::new(
                parameter_flag(&cfxs.bloom_intensity.flags, USE_DEFAULT),
                cfxs.bloom_intensity.bloom_intensity,
            ),
            bloom_colors: [
                Param::new(parameter_flag(&cfxs.bloom_large_color.flags, USE_DEFAULT), color(&cfxs.bloom_large_color.large_color)),
                Param::new(parameter_flag(&cfxs.bloom_medium_color.flags, USE_DEFAULT), color(&cfxs.bloom_medium_color.medium_color)),
                Param::new(parameter_flag(&cfxs.bloom_small_color.flags, USE_DEFAULT), color(&cfxs.bloom_small_color.small_color)),
            ],
            self_illum_preferred: Param::new(
                parameter_flag(&cfxs.self_illum_preferred.flags, USE_DEFAULT),
                cfxs.self_illum_preferred.preferred_exposure,
            ),
            self_illum_scale: Param::new(
                parameter_flag(&cfxs.self_illum_scale.flags, USE_DEFAULT),
                cfxs.self_illum_scale.exposure_change,
            ),
            ssao: cfxs.ssao.as_ref().map_or(Param::new(true, Ssao::filled(false)), |a| {
                Param::new(
                    parameter_flag(&a.m_flags, USE_DEFAULT),
                    Ssao { enabled: parameter_flag(&a.m_flags, ENABLE), intensity: a.m_intensity, radius: a.m_radius, sample_z_threshold: a.m_sample_z_threshold },
                )
            }),
            grading: grading_from_tag(cfxs),
            lightshafts: cfxs.lightshafts.as_ref().map_or(Param::new(true, Lightshafts::defaults(false)), |l| {
                Param::new(
                    parameter_flag(&l.m_flags, USE_DEFAULT),
                    Lightshafts {
                        enabled: parameter_flag(&l.m_flags, ENABLE),
                        pitch: l.m_pitch,
                        heading: l.m_heading,
                        tint: color(&l.m_tint),
                        depth_clamp: l.m_depth_clamp,
                        intensity_clamp: l.m_intensity_clamp,
                        falloff_radius: l.m_falloff_radius,
                        intensity: l.m_intensity,
                        blur_radius: l.m_blur_radius,
                    },
                )
            }),
        }
    }

    /// `c_camera_fx_values::set_defaults` (MCC `sub_180287088`): what the
    /// engine holds when even `globals\default` is missing (C.5.1's right
    /// column).
    pub fn engine_defaults() -> Self {
        fn p<T>(value: T) -> Param<T> {
            Param::new(true, value)
        }
        Self {
            // `m_exposure.set(0, 0.05, 0.05, …)`, delay 0.5 (Ares
            // `camera_fx_settings.cpp:295-298`).
            exposure: p(Exposure { auto: true, stops: 0.0, min: -6.0, max: 6.0, brightness: 0.0, blend_speed: 0.05, delay: 0.5 }),
            exposure_sensitivity: p(0.0),
            anti_bloom: p(1.0),
            bloom_point: p(1.5),
            bloom_inherent: p(0.06),
            bloom_intensity: p(1.0),
            bloom_colors: [p([1.0; 3]); 3],
            self_illum_preferred: p(0.0),
            self_illum_scale: p(1.0),
            // `m_ssao.set(1, 0.75, 0.5, 3)`: use default | enable;
            // `m_color_grading.set_defaults(1, 0.5)`, `m_lightshafts.set_defaults(1)`:
            // use default alone (Ares `camera_fx_settings.cpp:313-315`).
            ssao: p(Ssao::filled(true)),
            grading: p(ColorGrading::OFF),
            lightshafts: p(Lightshafts::defaults(false)),
        }
    }
}

/// `choose_valid_parameter` over the levels in order (cluster, scenario,
/// default): the first whose struct does not say `use default`, else the
/// last level present (taken whatever its flag).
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

/// A cluster palette entry's overrides (`camera_fx_palette_flags`, C.2.2).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PaletteOverride {
    pub force_exposure: bool,
    pub force_auto_exposure: bool,
    pub override_exposure_bounds: bool,
    pub override_inherent_bloom: bool,
    pub forced_exposure: f32,
    pub exposure_min: f32,
    pub exposure_max: f32,
    pub inherent_bloom: f32,
    pub bloom_intensity: f32,
}

impl PaletteOverride {
    /// From the palette entry's flag bits (0 force exposure, 1 force
    /// auto-exposure, 2 override exposure bounds, 3 override inherent bloom;
    /// bit 4 is never tested) and fields.
    pub fn from_bits(bits: u32, forced_exposure: f32, bounds: (f32, f32), inherent_bloom: f32, bloom_intensity: f32) -> Self {
        Self {
            force_exposure: bits & 1 != 0,
            force_auto_exposure: bits & 2 != 0,
            override_exposure_bounds: bits & 4 != 0,
            override_inherent_bloom: bits & 8 != 0,
            forced_exposure,
            exposure_min: bounds.0,
            exposure_max: bounds.1,
            inherent_bloom,
            bloom_intensity,
        }
    }
}

/// The values a still frame uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFxValues {
    pub exposure: Exposure,
    /// The chosen `auto_exposure_sensitivity` (the exposure surface's
    /// `ps_postprocess_scale.x`).
    pub exposure_sensitivity: f32,
    /// An auto level's metered exposure, stops ([`ExposureMeter`]): what
    /// [`Self::stops`] holds in place of the starting target once the view
    /// has metered its frames. `None`: not metered (the starting target).
    pub metered: Option<f32>,
    pub anti_bloom: f32,
    pub bloom_point: f32,
    pub bloom_inherent: f32,
    pub bloom_intensity: f32,
    /// Large, medium, small.
    pub bloom_colors: [[f32; 3]; 3],
    pub self_illum_preferred: f32,
    pub self_illum_scale: f32,
    pub ssao: Ssao,
    pub grading: ColorGrading,
    pub lightshafts: Lightshafts,
    /// The console's `ssao_enable` (MCC starts it at 0).
    pub ssao_console: SsaoConsole,
    /// What the SSAO and lightshaft passes read of the view
    /// ([`Self::with_view`]); without it neither pass is made.
    pub view: Option<PostView>,
    /// What the view's area screen effects give the frame
    /// ([`ScreenFx`]); none by default.
    pub screen: ScreenFx,
}

/// What `screen_effect_sample`'s settings give a level's frame (H3-SCREENFX,
/// fx-audit G.1; Ares `render_player_view.cpp:1427-1428`,
/// `screen_postprocess.cpp:1786-1801`, `camera_fx_settings.inl:162-174`;
/// kit `final_composite_base.hlsl` `default_ps`):
///
/// - `exposure_boost` (stops): `setup_camera_fx_parameters(boost)` stores it
///   as `m_exposure_boost`, which `get_render_exposure` adds to the stops
///   (`2^(S + boost)` × the white point scale) and `postprocess_player_view`
///   adds to the bloom point's exposure. `get_illum_render_scale` does not
///   read it.
/// - `hue_saturation`: `set_hue_saturaton_and_color_filters`'
///   `ps_postprocess_hue_saturation_matrix` (rows as
///   `Gen3ScreenSettings::color_matrix` gives them, a colour on the left).
/// - `contrast`: `ps_postprocess_contrast`, `clamp(1 + gamma enhance −
///   gamma reduce, 0.01, 10)`.
///
/// The composite applies the last two between the bloom's add and the tone
/// curve. Read from Ares and the kit's HLSL; halo3.dll not read for this.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenFx {
    pub exposure_boost: f32,
    pub hue_saturation: [[f32; 4]; 4],
    pub contrast: f32,
}

impl Default for ScreenFx {
    /// No screen effect (`set_defaults`): no boost, the identity, contrast 1.
    fn default() -> Self {
        Self {
            exposure_boost: 0.0,
            hue_saturation: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            contrast: 1.0,
        }
    }
}

impl ScreenFx {
    /// What `settings` give the frame (Halo 3's and ODST's definitions have
    /// no `exposure deboost`, so their stops are the boost).
    pub(in crate::app::model_preview) fn from_settings(settings: &crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings) -> Self {
        Self { exposure_boost: settings.stops(), hue_saturation: settings.color_matrix(), contrast: settings.gamma() }
    }

    /// Whether the composite changes the picture by it (the default writes
    /// the composite as it was, bit for bit).
    pub fn colours(&self) -> bool {
        let none = Self::default();
        self.hue_saturation != none.hue_saturation || self.contrast != none.contrast
    }
}

impl Default for CameraFxValues {
    /// `globals\default.camera_fx_settings` as C.5.1 reads it: fixed 0
    /// stops in [−6, 6], bloom point 1.2, inherent 0.2, intensity 0.2,
    /// white tints, self-illum 0 / 0.3.
    fn default() -> Self {
        Self {
            exposure: Exposure { auto: false, stops: 0.0, min: -6.0, max: 6.0, brightness: 0.035f32.log2(), blend_speed: 0.05, delay: 0.5 },
            exposure_sensitivity: 0.0,
            metered: None,
            anti_bloom: 0.0,
            bloom_point: 1.2,
            bloom_inherent: 0.2,
            bloom_intensity: 0.2,
            bloom_colors: [[1.0; 3]; 3],
            self_illum_preferred: 0.0,
            self_illum_scale: 0.3,
            // The kit's default tag is saved without the three structs, so
            // tool fills them: SSAO `use default | enable | fixed`, the
            // other two `use default | fixed` (off).
            ssao: Ssao::filled(true),
            grading: ColorGrading::OFF,
            lightshafts: Lightshafts::defaults(false),
            ssao_console: SsaoConsole::Off,
            view: None,
            screen: ScreenFx::default(),
        }
    }
}

/// `c_camera_fx_values::update` for a still view: each parameter chosen
/// over `cluster`, `scenario` and `default` (each `None` when the level has
/// no tag), then the cluster palette entry's overrides.
pub fn camera_fx_values(
    cluster: Option<&CameraFxLayer>,
    scenario: Option<&CameraFxLayer>,
    default: Option<&CameraFxLayer>,
    palette: Option<&PaletteOverride>,
) -> CameraFxValues {
    let engine = CameraFxLayer::engine_defaults();
    let levels = [cluster, scenario, default.or(Some(&engine))];
    let pick = |get: fn(&CameraFxLayer) -> Param<f32>| choose(&levels, get).map_or(0.0, |p| p.value);
    let mut exposure = choose(&levels, |l| l.exposure).map_or(engine.exposure.value, |p| p.value);
    let mut bloom_inherent = pick(|l| l.bloom_inherent);
    let mut bloom_intensity = pick(|l| l.bloom_intensity);
    if let Some(palette) = palette {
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
        if palette.override_inherent_bloom {
            bloom_inherent = palette.inherent_bloom;
            bloom_intensity = palette.bloom_intensity;
        }
    }
    let color = |i: usize| choose(&levels, |l| l.bloom_colors[i]).map_or([1.0; 3], |p| p.value);
    CameraFxValues {
        exposure,
        exposure_sensitivity: pick(|l| l.exposure_sensitivity),
        metered: None,
        anti_bloom: pick(|l| l.anti_bloom),
        bloom_point: pick(|l| l.bloom_point),
        bloom_inherent,
        bloom_intensity,
        bloom_colors: [color(0), color(1), color(2)],
        self_illum_preferred: pick(|l| l.self_illum_preferred),
        self_illum_scale: pick(|l| l.self_illum_scale),
        // Each struct whole, by the same chooser (Ares `:749`, `:754`, `:781`).
        ssao: choose(&levels, |l| l.ssao).map_or(engine.ssao.value, |p| p.value),
        grading: choose(&levels, |l| l.grading).map_or(ColorGrading::OFF, |p| p.value),
        lightshafts: choose(&levels, |l| l.lightshafts).map_or(engine.lightshafts.value, |p| p.value),
        ssao_console: SsaoConsole::Off,
        view: None,
        screen: ScreenFx::default(),
    }
}

impl CameraFxValues {
    /// The exposure, in stops, a still view holds: the fixed target, or an
    /// auto level's starting target, clamped into `[min, max]`
    /// (`s_real_exposure_parameter::calculate_new_value`, MCC `sub_180287288`).
    pub fn stops(&self) -> f32 {
        let (lo, hi) = (self.exposure.min.min(self.exposure.max), self.exposure.max.max(self.exposure.min));
        match self.metered {
            Some(metered) if self.exposure.auto => metered.clamp(lo, hi),
            _ => self.exposure.stops.clamp(lo, hi),
        }
    }

    /// `m_render_exposure`: `2^(S + boost) / 1.4938016`, the boost the
    /// view's screen effects' ([`ScreenFx`]).
    pub fn render_exposure(&self) -> f32 {
        2f32.powf(self.stops() + self.screen.exposure_boost) * WHITE_POINT_SCALE
    }

    /// `m_illum_render_scale`: `2^((S − p)·s + p − S)`.
    pub fn illum_scale(&self) -> f32 {
        let s = self.stops();
        let p = self.self_illum_preferred;
        2f32.powf((s - p) * self.self_illum_scale + p - s)
    }

    /// `g_exposure` (and `v_exposure`).
    pub fn g_exposure(&self) -> [f32; 4] {
        [self.render_exposure(), 2f32.powf(HDR_TARGET_STOPS), 1.0, 1.0]
    }

    /// `g_alt_exposure` (and `v_alt_exposure`).
    pub fn g_alt_exposure(&self) -> [f32; 4] {
        let illum = self.illum_scale();
        [illum, illum * self.render_exposure(), 0.0, 0.0]
    }

    /// The bloom threshold `T` (C.4 steps 3–4).
    pub fn bloom_threshold(&self) -> f32 {
        // `bloom_point_exposure`: the stops with the screen effects' boost.
        let a = 2f32.powf((self.stops() + self.screen.exposure_boost) * self.anti_bloom).max(1.0);
        a * WHITE_POINT_SCALE * self.bloom_point
    }

    /// The post chain's shaders for these values: the threshold, the bloom
    /// and the composite, constants written into the source; the SSAO
    /// and lightshaft passes when they run ([`Self::runs_ssao`],
    /// [`Self::runs_lightshafts`]).
    pub fn post_chain(&self) -> PostChain {
        PostChain::new(self)
    }

    /// These values with what the post passes read of `view`.
    pub fn with_view(mut self, view: &View) -> Self {
        self.view = Some(PostView::new(&self, view));
        self
    }

    /// These values without Halo 3's SSAO, colour grading and lightshafts
    /// (ODST's engine has none of the three: its tag lacks the structs and
    /// its `c_camera_fx_values::update` stops at self-illum).
    pub fn without_halo3_post(mut self) -> Self {
        self.ssao.enabled = false;
        self.grading = ColorGrading::OFF;
        self.lightshafts.enabled = false;
        self
    }

    /// `render_ssao`'s test: the console's `ssao_enable`, else (at −1) the
    /// tag's `enable` bit; and a view to read.
    pub fn runs_ssao(&self) -> bool {
        let on = match self.ssao_console {
            SsaoConsole::Tag => self.ssao.enabled,
            SsaoConsole::Off => false,
            SsaoConsole::On => true,
        };
        on && self.view.is_some()
    }

    /// `postprocess_player_view`'s test: the tag's `enable` bit and
    /// `lightshafts_enable` (on in MCC); and a view to read.
    pub fn runs_lightshafts(&self) -> bool {
        self.lightshafts.enabled && self.view.is_some()
    }
}

/// The CPU twin of the threshold (`downsample_4x4_block_bloom`): `C`'s
/// luminance `I`, and `C × max(I·inherent, I − T)/I`.
#[cfg(test)]
pub fn bloom_threshold(color: [f32; 3], threshold: f32, inherent: f32) -> [f32; 3] {
    let i = 0.299 * color[0] + 0.587 * color[1] + 0.114 * color[2];
    if i <= 0.0 {
        return [0.0; 3];
    }
    let luma = (i * inherent).max(i - threshold);
    color.map(|c| c * luma / i)
}

/// The CPU twin of the composite (`final_composite_base`): `c = min(LDR +
/// bloom, 1)`, `1.5c − 0.5c³`, × 15/16. Linear in and out.
#[cfg(test)]
pub fn composite(ldr: [f32; 3], bloom: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| {
        let c = (ldr[i].clamp(0.0, 1.0) + bloom[i]).min(1.0);
        (1.5 * c - 0.5 * c * c * c) * (15.0 / 16.0)
    })
}

/// The composite's screen colouring on the CPU, the shader's twin
/// (`default_ps`): the added colour `blend` (LDR plus bloom) through the
/// hue and saturation matrix and the contrast, before the tone curve.
#[cfg(test)]
pub fn screen_colour(screen: &ScreenFx, blend: [f32; 3]) -> [f32; 3] {
    let m = screen.hue_saturation;
    let row = [blend[0], blend[1], blend[2], 1.0];
    let mut out: [f32; 3] = std::array::from_fn(|j| (0..4).map(|i| row[i] * m[i][j]).sum());
    let luminance = (out[0] + out[1] + out[2]) * 0.333;
    if luminance > 0.0 {
        let scale = luminance.powf(screen.contrast) / luminance;
        out = out.map(|c| c * scale);
    }
    out
}

/// The 11-tap binomial both blurs apply per axis (`gaussian_blur_fixed`,
/// MCC `sub_180299CB4`): (1, 10, 45, 120, 210, 252, 210, 120, 45, 10, 1)/1024.
/// The bloom now reads it as five bilinear taps ([`BloomChain`]); the tests
/// keep the full kernel.
#[cfg(test)]
pub const BLUR_WEIGHTS: [f32; 11] = [1.0, 10.0, 45.0, 120.0, 210.0, 252.0, 210.0, 120.0, 45.0, 10.0, 1.0];

/// One post stage's fragment shader.
#[derive(Debug, Clone)]
pub struct PostShader {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub name: &'static str,
    pub stage: ShaderStage,
    /// The values the shader reads from its constants block
    /// ([`constants_block`]), rows of four: what moves between frames (the
    /// metered exposure, the sun's place on screen, the view's axes, the
    /// screen effects' colour), as the game sets its shader constants each
    /// frame. Written into the source they made a new shader, and a new
    /// pipeline still being built, each frame they moved (H3-ORBS).
    pub constants: Option<Arc<[[f32; 4]]>>,
}

impl PostShader {
    pub fn id(&self) -> ShaderId {
        self.stage.id()
    }

    /// The stage kind that draws it: full screen, with its constants.
    pub fn kind(&self) -> StageKind {
        match &self.constants {
            Some(constants) => StageKind::FullScreenWith { fragment: self.id(), constants: Arc::clone(constants) },
            None => StageKind::FullScreen(self.id()),
        }
    }

    fn with_constants(mut self, rows: Vec<[f32; 4]>) -> Self {
        self.constants = Some(Arc::from(rows));
        self
    }
}

/// The WGSL of a post shader's constants block, `rows` rows of four, at
/// group 0 binding `binding` (the stage's input count: the executor binds
/// it after the inputs, `StageKind::FullScreenWith`), read as
/// `constants.rows[i]`.
fn constants_block(binding: u32, rows: usize) -> String {
    format!("\nstruct PostConstants {{\n    rows: array<vec4<f32>, {rows}>,\n}};\n@group(0) @binding({binding}) var<uniform> constants: PostConstants;\n")
}

/// The post chain's fragment shaders, in order: threshold, the bloom
/// ([`BloomChain`]: two gaussian reductions, each level blurred in its own
/// texels, the coarser added bilinearly), the composite.
///
/// With colour grading on, the composite reads the tag's LUT instead of the
/// identity; with lightshafts on, it writes the albedo target (linear) and
/// [`LightshaftChain`] ends the frame on the screen. [`SsaoChain`] runs
/// after the albedo pass.
#[derive(Debug, Clone)]
pub struct PostChain {
    pub threshold: PostShader,
    pub bloom: BloomChain,
    /// The exposure surface, from the mini level ([`exposure_stage`]).
    pub exposure: PostShader,
    pub composite: PostShader,
    pub ssao: Option<SsaoChain>,
    pub lightshafts: Option<LightshaftChain>,
}

/// `x` as a WGSL float literal.
fn lit(x: f32) -> String {
    let x = if x.is_finite() { x } else { 0.0 };
    format!("{x:?}")
}

fn post_stage(name: &'static str, body: &str) -> PostShader {
    let source = format!("{POST_HEADER}\n{body}");
    PostShader {
        name,
        stage: ShaderStage { label: name, source: StageSource::Wgsl(Arc::from(source)), entry: "fs_main".to_owned() },
        constants: None,
    }
}

/// Inputs as the executor binds a full-screen stage's: group 0, bindings
/// 0.., read with `textureLoad`.
const POST_HEADER: &str = r#"
@group(0) @binding(0) var input0: texture_2d<f32>;
fn load0(p: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(input0));
    return textureLoad(input0, clamp(p, vec2<i32>(0), size - vec2<i32>(1)), 0);
}
"#;

const SECOND_INPUT: &str = r#"
@group(0) @binding(1) var input1: texture_2d<f32>;
fn load1(p: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(input1));
    return textureLoad(input1, clamp(p, vec2<i32>(0), size - vec2<i32>(1)), 0);
}
"#;

/// Reads of a bloom level kept block-constant in a full-size frame target:
/// texel `i` of a level `s` pixels a texel is the `s`×`s` block from pixel
/// `i·s`, every pixel of it holding the texel. `level0(q, s)` is the
/// hardware's bilinear read at level coordinate `q` (texel centres at
/// `i + 0.5`, clamped at the edges), as the game reads its smaller surfaces.
const LEVEL0: &str = r#"
fn texel0(i: vec2<i32>, s: i32) -> vec4<f32> {
    let n = (vec2<i32>(textureDimensions(input0)) + vec2<i32>(s - 1)) / s;
    return load0(clamp(i, vec2<i32>(0), n - vec2<i32>(1)) * s);
}
fn level0(q: vec2<f32>, s: i32) -> vec4<f32> {
    let b = q - vec2<f32>(0.5);
    let i = vec2<i32>(floor(b));
    let f = b - floor(b);
    let top = mix(texel0(i, s), texel0(i + vec2<i32>(1, 0), s), f.x);
    let bottom = mix(texel0(i + vec2<i32>(0, 1), s), texel0(i + vec2<i32>(1, 1), s), f.x);
    return mix(top, bottom, f.y);
}
"#;

/// [`LEVEL0`] for the second input.
const LEVEL1: &str = r#"
fn texel1(i: vec2<i32>, s: i32) -> vec4<f32> {
    let n = (vec2<i32>(textureDimensions(input1)) + vec2<i32>(s - 1)) / s;
    return load1(clamp(i, vec2<i32>(0), n - vec2<i32>(1)) * s);
}
fn level1(q: vec2<f32>, s: i32) -> vec4<f32> {
    let b = q - vec2<f32>(0.5);
    let i = vec2<i32>(floor(b));
    let f = b - floor(b);
    let top = mix(texel1(i, s), texel1(i + vec2<i32>(1, 0), s), f.x);
    let bottom = mix(texel1(i + vec2<i32>(0, 1), s), texel1(i + vec2<i32>(1, 1), s), f.x);
    return mix(top, bottom, f.y);
}
"#;

/// Pixels a texel of the small, tiny and mini levels (`aux_small`,
/// `aux_tiny`, `aux_mini`: a quarter, a sixteenth, a sixty-fourth).
pub const BLOOM_LEVELS: [i32; 3] = [4, 16, 64];

/// Whether the bloom levels, the exposure surface's source and the
/// composite's bloom read targets of each level's own size (FRAME-PERF:
/// they were full-size, every level's work done once a pixel: about 15 ms a
/// frame at 2460×1568). Off only under FRAME-PERF's test switch (`bloom`).
pub fn bloom_levels_own_size() -> bool {
    !crate::app::model_preview::next::stages::executor::frame_caches_off("bloom")
}

/// The bloom (1-h3 C.4 steps 5–8; MCC `sub_18029C058`, `gaussian_blur_fixed`
/// `sub_180299CB4`): the threshold's small level reduced twice by
/// `downsample_4x4_gaussian` (tiny, mini); the mini level blurred × I·L; the
/// tiny level × I′·M plus the mini read bilinearly, blurred; the small level
/// × I′·S plus the tiny, blurred: `G(I′·S·B0 + up(G(I′·M·B1 + up(G(I·L·B2)))))`.
/// Each level is blurred in its own texels ([`LEVEL0`]); 11 taps of the
/// small level 64 pixels apart instead tile a bright sun into a grid of
/// copies (F11-SUN, riverworld).
#[derive(Debug, Clone)]
pub struct BloomChain {
    /// Each level in a target of its own size (`aux_small`, `aux_tiny`,
    /// `aux_mini`: `TargetDesc::divided_up` 4, 16, 64), as the game keeps
    /// them; else block-constant in full-size targets (the old form, kept
    /// for FRAME-PERF's picture test under its `bloom` switch). The same
    /// texels either way: a level's texel `i` is the block from pixel `i·s`.
    pub small: bool,
    pub tiny: PostShader,
    pub mini: PostShader,
    pub mini_across: PostShader,
    pub mini_down: PostShader,
    pub tiny_add: PostShader,
    pub tiny_across: PostShader,
    pub tiny_down: PostShader,
    pub small_add: PostShader,
    pub small_across: PostShader,
    pub small_down: PostShader,
}

impl BloomChain {
    fn new(values: &CameraFxValues) -> Self {
        // `hdr_bloom_intensity` scaling is off unless scripted, so I′ = I.
        let intensity = values.bloom_intensity;
        let [large, medium, small] = values.bloom_colors;
        let tint = |c: [f32; 3]| c.map(|v| v * intensity);
        let [s, t, m] = BLOOM_LEVELS;
        let own = bloom_levels_own_size();
        // A level's pixels a texel in the target holding it.
        let b = |level: i32| if own { 1 } else { level };
        Self {
            small: own,
            tiny: reduce_stage("halo3 bloom tiny", b(s), b(t)),
            mini: reduce_stage("halo3 bloom mini", b(t), b(m)),
            mini_across: across_stage("halo3 bloom mini across", b(m)),
            mini_down: down_stage("halo3 bloom mini down", b(m), Some(tint(large))),
            tiny_add: add_stage("halo3 bloom tiny add", b(t), b(m), tint(medium)),
            tiny_across: across_stage("halo3 bloom tiny across", b(t)),
            tiny_down: down_stage("halo3 bloom tiny down", b(t), None),
            small_add: add_stage("halo3 bloom small add", b(s), b(t), tint(small)),
            small_across: across_stage("halo3 bloom small across", b(s)),
            small_down: down_stage("halo3 bloom small down", b(s), None),
        }
    }

    /// The ten shaders, in the order they run.
    pub fn shaders(&self) -> [&PostShader; 10] {
        [
            &self.tiny,
            &self.mini,
            &self.mini_across,
            &self.mini_down,
            &self.tiny_add,
            &self.tiny_across,
            &self.tiny_down,
            &self.small_add,
            &self.small_across,
            &self.small_down,
        ]
    }
}

/// `downsample_4x4_gaussian` from the level `from` pixels a texel to the one
/// four times coarser: nine bilinear reads two of the finer level's texels
/// apart about the coarse texel's centre, weights ¼, ½, ¼ each way, of all
/// four channels (the kit's shader filters the `float4`): the threshold's
/// alpha, the source intensity, reaches the mini level, which the exposure
/// surface meters ([`exposure_stage`]).
///
/// `from` and `to`: the pixels a texel of each level in the targets that
/// hold them (the level four times coarser either way).
fn reduce_stage(name: &'static str, from: i32, to: i32) -> PostShader {
    post_stage(
        name,
        &format!(
            r#"{LEVEL0}
fn at(q: vec2<f32>, x: f32, y: f32) -> vec4<f32> {{
    return level0(q + vec2<f32>(x, y), {from});
}}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let c = vec2<i32>(frag.xy) / {to};
    let q = (vec2<f32>(c) + vec2<f32>(0.5)) * 4.0;
    return 0.0625 * (at(q, -2.0, -2.0) + at(q, 2.0, -2.0) + at(q, -2.0, 2.0) + at(q, 2.0, 2.0))
        + 0.125 * (at(q, 0.0, -2.0) + at(q, -2.0, 0.0) + at(q, 2.0, 0.0) + at(q, 0.0, 2.0))
        + 0.25 * at(q, 0.0, 0.0);
}}
"#
        ),
    )
}

/// `blur_11_horizontal` at the level `s` pixels a texel: five bilinear reads
/// at x −4.1, −2.3, −0.5, 1.3, 3.1 texels and y +0.5 (D3D's top-origin
/// texture space, as wgpu's), weights (10, 120, 252, 120, 10)/512.
fn across_stage(name: &'static str, s: i32) -> PostShader {
    post_stage(
        name,
        &format!(
            r#"{LEVEL0}
fn at(q: vec2<f32>, x: f32, y: f32) -> vec3<f32> {{
    return level0(q + vec2<f32>(x, y), {s}).rgb;
}}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let q = vec2<f32>(vec2<i32>(frag.xy) / {s}) + vec2<f32>(0.5);
    let r = (10.0 * at(q, -4.1, 0.5) + 120.0 * at(q, -2.3, 0.5) + 252.0 * at(q, -0.5, 0.5) + 120.0 * at(q, 1.3, 0.5)
        + 10.0 * at(q, 3.1, 0.5)) / 512.0;
    return vec4<f32>(r, 1.0);
}}
"#
        ),
    )
}

/// `kernel_5` with `gaussian_blur_fixed`'s kernel at the level `s` pixels a
/// texel: x +0.5, y −4.1 … 3.1, then × `tint` (the level's colour × I, a
/// constant), or × 1 with none.
fn down_stage(name: &'static str, s: i32, tint: Option<[f32; 3]>) -> PostShader {
    let (block, times) = match tint {
        Some(_) => (constants_block(1, 1), "constants.rows[0].rgb"),
        None => (String::new(), "vec3<f32>(1.0)"),
    };
    let shader = post_stage(
        name,
        &format!(
            r#"{LEVEL0}{block}
fn at(q: vec2<f32>, x: f32, y: f32) -> vec3<f32> {{
    return level0(q + vec2<f32>(x, y), {s}).rgb;
}}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let q = vec2<f32>(vec2<i32>(frag.xy) / {s}) + vec2<f32>(0.5);
    let r = at(q, 0.5, -4.1) * 0.01953125 + at(q, 0.5, -2.3) * 0.234375 + at(q, 0.5, -0.5) * 0.4921875
        + at(q, 0.5, 1.3) * 0.234375 + at(q, 0.5, 3.1) * 0.01953125;
    return vec4<f32>(r * {times}, 1.0);
}}
"#
        ),
    );
    match tint {
        Some(c) => shader.with_constants(vec![[c[0], c[1], c[2], 0.0]]),
        None => shader,
    }
}

/// `bloom_add_alpha1` / `add` at the level `s` pixels a texel: its own texel
/// (input 0) × `tint` plus the level four times coarser (input 1) read
/// bilinearly at the texel's centre (the alpha the game multiplies by is 1).
///
/// `coarse`: the pixels a texel of the coarser level in its target.
fn add_stage(name: &'static str, s: i32, coarse: i32, tint: [f32; 3]) -> PostShader {
    let block = constants_block(2, 1);
    post_stage(
        name,
        &format!(
            r#"{SECOND_INPUT}{LEVEL0}{LEVEL1}{block}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let c = vec2<i32>(frag.xy) / {s};
    let q = (vec2<f32>(c) + vec2<f32>(0.5)) / 4.0;
    let r = texel0(c, {s}).rgb * constants.rows[0].rgb + level1(q, {coarse}).rgb;
    return vec4<f32>(r, 1.0);
}}
"#
        ),
    )
    .with_constants(vec![[tint[0], tint[1], tint[2], 0.0]])
}

/// `shaders\default_bitmaps\bitmaps\auto_exposure_weight`'s green channel
/// (18 × 10, `a8r8g8b8`, linear curve, rows top first): the exposure
/// surface's centre weighting (`rasterizer_globals` default 2D texture
/// `_default_2d_texture_auto_exposure_weight`, sampler 1, bilinear, clamp;
/// Ares `screen_postprocess.cpp:1100-1118`). The kit test
/// `the_exposure_weights_are_the_kits_bitmap` reads the tag.
pub const EXPOSURE_WEIGHTS: [u8; 180] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    1, 3, 6, 13, 25, 40, 58, 73, 82, 82, 73, 58, 40, 25, 13, 6, 2, 1,
    2, 4, 10, 20, 37, 60, 86, 108, 122, 122, 108, 86, 60, 37, 20, 9, 4, 1,
    3, 6, 14, 29, 52, 84, 121, 153, 172, 172, 153, 121, 84, 52, 29, 13, 6, 2,
    4, 8, 17, 37, 67, 108, 155, 196, 221, 221, 196, 155, 108, 67, 37, 17, 7, 3,
    5, 9, 21, 43, 79, 127, 181, 229, 255, 255, 229, 181, 127, 79, 43, 21, 8, 3,
    5, 10, 21, 45, 81, 131, 188, 238, 255, 255, 238, 188, 131, 81, 45, 21, 9, 4,
    5, 8, 19, 38, 70, 113, 161, 204, 229, 229, 204, 161, 113, 70, 38, 19, 8, 3,
    3, 6, 13, 28, 51, 82, 117, 148, 166, 166, 148, 117, 82, 51, 28, 13, 6, 3,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// The exposure surface (`exposure_downsample`, the kit's
/// `exposure_downsample_hlsl`; `downsample_generate`, Ares
/// `screen_postprocess.cpp:1095-1134`): drawn into a 1 × 1 `R16G16B16A16F`
/// surface from the mini level (`aux_mini`, a sixty-fourth of the screen,
/// input 0, still unblurred), its texture coordinate the centre (0.5, 0.5),
/// `PIXEL_SIZE` one mini texel. 4 × 8 bilinear taps at odd texel offsets
/// x −3…3, y −7…7, each weighted by [`EXPOSURE_WEIGHTS`] read bilinearly at
/// the same coordinate; of each tap's alpha (the threshold's intensity)
/// it keeps the weighted mean of `log2(0.00001 + i)` and `log2(0.00001 +`
/// the weighted mean of `i)`, mixed by `sensitivity`
/// (`ps_postprocess_scale.x` = `m_auto_exposure_sensitivity`): the value
/// written to red, which the meter reads back ([`ExposureMeter`]).
///
/// The scene's targets hold the picture bottom row first (the renderer's
/// y = −y), so the mini's row 0 is the screen's bottom, where D3D's
/// texture coordinate 0 (the weight bitmap's row 0) is the top: the
/// weights are read at `1 − v`, so the bitmap's heavy lower rows weight the
/// lower screen, as in the game (CAVE-SUN).
pub fn exposure_stage(sensitivity: f32) -> PostShader {
    // The mini level's texels and the pixels each takes in its target.
    let (count, mini_block) = if bloom_levels_own_size() {
        ("vec2<f32>(textureDimensions(input0))", 1)
    } else {
        ("vec2<f32>((vec2<i32>(textureDimensions(input0)) + vec2<i32>(63)) / 64)", 64)
    };
    let mut weights = String::with_capacity(EXPOSURE_WEIGHTS.len() * 4);
    for (i, w) in EXPOSURE_WEIGHTS.iter().enumerate() {
        if i > 0 {
            weights.push(',');
        }
        let _ = write!(weights, "{w}.0");
    }
    let block = constants_block(1, 1);
    post_stage(
        "halo3 exposure",
        &format!(
            r#"{LEVEL0}{block}
var<private> weights: array<f32, 180> = array<f32, 180>({weights});
fn weight_texel(i: vec2<i32>) -> f32 {{
    let c = clamp(i, vec2<i32>(0), vec2<i32>(17, 9));
    return weights[c.x + c.y * 18] / 255.0;
}}
// The 18 x 10 weight texture read bilinearly at `uv`, clamped.
fn weight_at(uv: vec2<f32>) -> f32 {{
    let b = uv * vec2<f32>(18.0, 10.0) - vec2<f32>(0.5);
    let i = vec2<i32>(floor(b));
    let f = b - floor(b);
    let top = mix(weight_texel(i), weight_texel(i + vec2<i32>(1, 0)), f.x);
    let bottom = mix(weight_texel(i + vec2<i32>(0, 1)), weight_texel(i + vec2<i32>(1, 1)), f.x);
    return mix(top, bottom, f.y);
}}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    // The mini level's texels (`level0`'s count).
    let n = {count};
    var average = vec3<f32>(0.0);
    for (var x = -3; x <= 3; x += 2) {{
        for (var y = -7; y <= 7; y += 2) {{
            let uv = vec2<f32>(0.5) + vec2<f32>(f32(x), f32(y)) / n;
            // The bitmap's rows run top down, the mini's bottom up.
            let weight = weight_at(vec2<f32>(uv.x, 1.0 - uv.y));
            let intensity = level0(uv * n, {mini_block}).a;
            average += weight * vec3<f32>(log2(0.00001 + intensity), intensity, 1.0);
        }}
    }}
    let mean = average.xy / average.z;
    let log_of_mean = log2(0.00001 + mean.y);
    let s = constants.rows[0].x;
    return vec4<f32>(log_of_mean * s + mean.x * (1.0 - s), 0.0, 0.0, 1.0);
}}
"#,
        ),
    )
    .with_constants(vec![[sensitivity, 0.0, 0.0, 0.0]])
}

/// `MAX_EXPOSURE_BUFFER`: the targets the adaptation remembers.
const EXPOSURE_HISTORY: usize = 60;

/// MCC Reach's `MAX_EXPOSURE_BUFFER`: 120 (Reach Sapien
/// `calculate_new_value` `sub_140B30760` wraps at 120; the X360 build's is
/// 60).
pub const REACH_EXPOSURE_HISTORY: usize = 120;

/// `c_exposure::m_render_target_queue`'s length: the exposure surface the
/// meter reads is the one drawn three frames before (a measurement a frame
/// late or more, never a stall).
pub const EXPOSURE_QUEUE: usize = 3;

/// The game tick rate the adaptation's history counts in
/// (`game_seconds_to_ticks_real`): Halo 3's 30 [inferred: MCC's game tick
/// rate for Halo 3; a `auto-exposure delay` under two ticks searches one
/// either way].
const EXPOSURE_TICK_RATE: f32 = 30.0;

/// An auto level's exposure (`c_exposure`, its update
/// `s_real_exposure_parameter::calculate_new_value`, Ares
/// `camera_fx_settings.cpp:428-480`, MCC `0x180686F50`). Each frame:
/// 1. the target is `prev + brightness − measured`, `measured` the
///    exposure surface three frames back (none yet: no offset), then
///    clamped into `[min, max]` (`MAX(t, min) < max ? MAX(t, min) : max`);
/// 2. the target joins the history;
/// 3. the exposure moves toward it, `blend = min(blend speed, |e − t| ×
///    0.05)`, only when it is below the target and below the history's
///    least over the `auto-exposure delay`, or above it and above its
///    greatest; otherwise it holds.
///
/// The exposure feeds `g_exposure` (`2^S / 1.4938`), the self-illum scale
/// and the bloom threshold's anti-bloom term through
/// [`CameraFxValues::stops`] ([`CameraFxValues::metered`]).
///
/// A still view has no frames to adapt over: [`Self::settle`] draws until
/// the target stops moving, the exposure an unchanging view converges to.
#[derive(Debug, Clone)]
pub struct ExposureMeter {
    /// `m_prev_exposure`.
    pub prev: f32,
    /// `m_exposure`, stops.
    pub exposure: f32,
    history: [f32; REACH_EXPOSURE_HISTORY],
    /// The entries the history wraps at: [`EXPOSURE_HISTORY`], or
    /// [`REACH_EXPOSURE_HISTORY`] ([`Self::reach`]).
    capacity: usize,
    index: usize,
    /// Measurements drawn and not yet read, oldest first.
    queue: std::collections::VecDeque<f32>,
    /// Before a view is first shown ([`Self::snap`]): measurements still to
    /// come of frames drawn before the last snap.
    snap_wait: usize,
    /// Snaps taken; the view's first frame is shown once one moved less than
    /// a hundredth of a stop, or after [`MAX_SNAPS`].
    snaps: u8,
    /// Whether the snapping has converged ([`Self::snap`]).
    pub settled: bool,
}

/// The snaps [`ExposureMeter::snap`] takes at most before the view shows.
const MAX_SNAPS: u8 = 8;

/// Frames a snap waits out: read-backs of frames drawn before it may still
/// be in flight (`exposure::ExposureReadback` keeps up to four).
const SNAP_WAIT: usize = 4;

impl Default for ExposureMeter {
    /// `initialize_for_new_map`'s 0 stops, an empty history and queue.
    fn default() -> Self {
        Self { prev: 0.0, exposure: 0.0, history: [0.0; REACH_EXPOSURE_HISTORY], capacity: EXPOSURE_HISTORY, index: 0, queue: std::collections::VecDeque::new(), snap_wait: 0, snaps: 0, settled: false }
    }
}

/// The clamp `calculate_new_value` takes (`min` first, then `max`).
fn exposure_clamp(target: f32, min: f32, max: f32) -> f32 {
    let t = target.max(min);
    if t < max { t } else { max }
}

/// The auto target from the exposure `prev` a frame was drawn at and its
/// exposure surface `measured`: `prev + brightness − measured`, clamped.
pub fn exposure_target(exposure: &Exposure, prev: f32, measured: Option<f32>) -> f32 {
    exposure_clamp(prev + exposure.brightness - measured.unwrap_or(0.0), exposure.min, exposure.max)
}

impl ExposureMeter {
    /// MCC Reach's meter (`sub_140B30760`): the same rule over a 120-entry
    /// history. Its blend speed divides by `ticks / 30` and its search counts
    /// game ticks; Reach runs 30 (its postprocess clamps the delay to 1/30),
    /// so both are Halo 3's here.
    pub fn reach() -> Self {
        Self { capacity: REACH_EXPOSURE_HISTORY, ..Self::default() }
    }

    /// The exposure surface just drawn (`update_sampled_exposure`): queued
    /// until [`EXPOSURE_QUEUE`] are in flight.
    pub fn sampled(&mut self, measured: f32) {
        self.queue.push_back(measured);
        if self.queue.len() > EXPOSURE_QUEUE {
            self.queue.pop_front();
        }
    }

    /// One frame's update for `exposure` (an auto level's; the caller keeps
    /// a fixed level at its target): the measurement read is the oldest of
    /// a full queue (`get_next_exposure_surface`), none before.
    pub fn update(&mut self, exposure: &Exposure) {
        let measured = if self.queue.len() == EXPOSURE_QUEUE { self.queue.front().copied() } else { None };
        let target = exposure_target(exposure, self.prev, measured);
        self.prev = self.exposure;
        self.history[self.index] = target;
        let capacity = self.capacity;
        self.index = (self.index + 1) % capacity;
        let search = ((exposure.delay * EXPOSURE_TICK_RATE) as usize).clamp(1, capacity);
        let recent = (0..search).map(|k| self.history[(self.index + capacity - 1 - k) % capacity]);
        let (least, most) = recent.fold((f32::MAX, f32::MIN), |(lo, hi), t| (lo.min(t), hi.max(t)));
        let e = self.exposure;
        if (e < target && e < least) || (e > target && e > most) {
            let blend = exposure.blend_speed.min((e - target).abs() * 0.05);
            self.exposure = (1.0 - blend) * e + blend * target;
        }
    }

    /// The surfaces read back since the last call (`measured`, oldest
    /// first), each in its turn: it joins the queue, then the meter takes
    /// one update, as the game updates once a frame with that frame's
    /// surface (`get_next_exposure_surface`). None read back: no update
    /// (POP-IN). One update a drawn frame instead reused the queue's oldest
    /// surface while read-backs lagged, and skipped surfaces when several
    /// landed at once, so the meter's steps followed the GPU's timing.
    pub fn step(&mut self, exposure: &Exposure, measured: &[f32]) {
        for &m in measured {
            self.sampled(m);
            self.update(exposure);
        }
    }

    /// A view not yet shown (FIRST-FRAME: a still camera's first shown
    /// frame holds the converged exposure, not a ramp up from 0): what
    /// [`Self::settle`] does for a still, over live read-backs. Each
    /// measurement of a frame drawn at the meter's exposure `e` sets `e` to
    /// its target (`e + brightness − measured`, clamped), the fixed point
    /// `calculate_new_value` converges to, then waits out the frames still
    /// in flight; it has settled once a snap moves under a hundredth of a
    /// stop, or after [`MAX_SNAPS`]. The history is filled with it, so the
    /// game's adaptation continues from there once the view shows.
    pub fn snap(&mut self, exposure: &Exposure, measured: &[f32]) {
        for &m in measured {
            if self.settled {
                break;
            }
            if self.snap_wait > 0 {
                self.snap_wait -= 1;
                continue;
            }
            let target = exposure_target(exposure, self.exposure, Some(m));
            let moved = (target - self.exposure).abs();
            self.exposure = target;
            self.prev = target;
            self.history = [target; REACH_EXPOSURE_HISTORY];
            self.queue.clear();
            self.snaps += 1;
            self.snap_wait = SNAP_WAIT;
            self.settled = moved < 0.01 || self.snaps >= MAX_SNAPS;
        }
    }

    /// The exposure a still view settles at: from the meter's exposure,
    /// `measure(e)` the exposure surface of the view drawn at `e`; the
    /// target recomputed from each measurement until it moves less than a
    /// hundredth of a stop (at most eight draws). The meter is left there,
    /// its history and queue filled with it, so a live view continues from
    /// the settled exposure.
    #[cfg(test)]
    pub fn settle(&mut self, exposure: &Exposure, mut measure: impl FnMut(f32) -> Option<f32>) -> f32 {
        let mut e = self.exposure;
        for _ in 0..8 {
            let Some(measured) = measure(e) else { break };
            let target = exposure_target(exposure, e, Some(measured));
            let moved = (target - e).abs();
            e = target;
            if moved < 0.01 {
                break;
            }
        }
        self.prev = e;
        self.exposure = e;
        self.history = [e; REACH_EXPOSURE_HISTORY];
        self.queue.clear();
        e
    }
}

/// The bloom threshold (48 `downsample_4x4_block_bloom`) without its
/// constants: Halo 3's, or with `odst` ODST's compiled shader's decode of
/// the four taps' sum ([`ODST_THRESHOLD_DECODE`]).
pub fn threshold_stage(odst: bool) -> PostShader {
    post_stage(
        "halo3 bloom threshold",
        &format!(
            r#"{block}
// One pixel as the game's threshold reads it: `accum_HDR` ("dark", MCC
// R8G8B8A8_UNORM_SRGB) holds E·L/128, so × DARK_COLOR_MULTIPLIER (2^7) each
// channel is 0..128, and the UNORM write turns a NaN into 0 and an
// infinity into 1 (128). Unclamped, one non-finite pixel poisons its
// block, and the blurs spread it over a mini-level rectangle (H3-RECT).
fn dark_channel(x: f32) -> f32 {{
    if ((bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u) {{
        return 0.0;
    }}
    return clamp(x, 0.0, {dark_max});
}}
{odst_fn}fn dark(p: vec2<i32>) -> vec3<f32> {{
    let v = load0(p).rgb;
    return vec3<f32>(dark_channel(v.x), dark_channel(v.y), dark_channel(v.z));
}}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    // The 4x4 block the pixel's quarter-resolution texel covers.
    let base = {base};
    var c = vec3<f32>(0.0);
    for (var y = 0; y < 4; y++) {{
        for (var x = 0; x < 4; x++) {{
            c += dark(base + vec2<i32>(x, y));
        }}
    }}
    c = c / 16.0;{decode}
    let i = dot(c, vec3<f32>(0.299, 0.587, 0.114));
    // Black: no bloom, and the alpha is still the intensity (the kit's
    // shader returns `float4(bloom_color, intensity)` always, its 1e-8
    // start keeping the divide finite), which the exposure surface meters.
    if (i <= 0.0) {{
        return vec4<f32>(0.0, 0.0, 0.0, max(i, 0.0));
    }}
    // The threshold and the inherent share: constants, the threshold moving
    // with the metered exposure every frame.
    let luma = max(i * constants.rows[0].y, i - constants.rows[0].x);
    return vec4<f32>(c * luma / i, i);
}}
"#,
            dark_max = lit(2f32.powf(HDR_TARGET_STOPS)),
            block = constants_block(1, 1),
            odst_fn = if odst { ODST_THRESHOLD_DECODE } else { "" },
            decode = if odst { ODST_THRESHOLD_APPLY } else { "" },
            // The texel: the target's own pixel (`aux_small`), else the
            // pixel's 4×4 block in a full-size target.
            base = if bloom_levels_own_size() { "vec2<i32>(frag.xy) * vec2<i32>(4)" } else { "(vec2<i32>(frag.xy) / vec2<i32>(4)) * vec2<i32>(4)" },
        ),
    )
}

/// ODST's threshold, from its compiled shader (MCC kit
/// `rasterizer\shaders\downsample_4x4_block_bloom.pixel_shader`, both SM5
/// blobs): the four bilinear taps' sum `S` (each the dark target's stored
/// `[0, 1]`, so `S = 4 · mean`), per channel through a piecewise-linear map
/// `f` (slopes 1023/1020 · 1, ½, ¼, ⅛ split at 256, 512 and 1024 / 1023,
/// offsets 32, 64, 128 / 255), squared, × `DARK_COLOR_MULTIPLIER`, with no
/// ¼; then Halo 3's intensity and curve. Halo 3's compiled shader (and the
/// ODST kit's HLSL, which squares each tap instead) differ; Halo 3's takes
/// `S · DARK_COLOR_MULTIPLIER / 4`. The dark target holds `E·L/128` in both
/// (ODST's compiled `transparent` writes `color / DARK_COLOR_MULTIPLIER`,
/// no gamma).
const ODST_THRESHOLD_DECODE: &str = r#"fn odst_decode(s: f32) -> f32 {
    var f = 0.12536764 * s + 0.5019608;
    if (s < 1.0009775) {
        f = 0.25073528 * s + 0.2509804;
    }
    if (s < 0.50048876) {
        f = 0.50147057 * s + 0.1254902;
    }
    if (s < 0.25024438) {
        f = 1.0029411 * s;
    }
    return f * f;
}
"#;

/// Where [`threshold_stage`] applies ODST's decode: `c` (the 4×4 mean ×
/// 128) back to the taps' stored sum `4·c/128`, decoded, × 128.
const ODST_THRESHOLD_APPLY: &str = r#"
    let sum = c * (4.0 / 128.0) + vec3<f32>(1e-8);
    c = vec3<f32>(odst_decode(sum.x), odst_decode(sum.y), odst_decode(sum.z)) * 128.0;"#;

/// ODST's threshold with `halo3`'s constants (the same threshold and
/// inherent share): what `odst::frame::odst_frame` draws in Halo 3's place.
pub fn odst_threshold(halo3: &PostShader) -> PostShader {
    PostShader { constants: halo3.constants.clone(), ..threshold_stage(true) }
}

/// The CPU twin of ODST's per-channel decode ([`ODST_THRESHOLD_DECODE`]).
#[cfg(test)]
pub fn odst_threshold_decode(s: f32) -> f32 {
    let f = if s < 0.250_244_38 {
        1.002_941_1 * s
    } else if s < 0.500_488_76 {
        0.501_470_57 * s + 0.125_490_2
    } else if s < 1.000_977_5 {
        0.250_735_28 * s + 0.250_980_4
    } else {
        0.125_367_64 * s + 0.501_960_8
    };
    f * f
}

impl PostChain {
    fn new(values: &CameraFxValues) -> Self {
        let threshold = threshold_stage(false).with_constants(vec![[values.bloom_threshold(), values.bloom_inherent, 0.0, 0.0]]);
        let bloom = BloomChain::new(values);
        let exposure = exposure_stage(values.exposure_sensitivity);
        let shafts = values.view.as_ref().filter(|_| values.runs_lightshafts()).map(|v| LightshaftChain::new(&v.lightshafts));
        let ssao = values.view.as_ref().filter(|_| values.runs_ssao()).map(|v| SsaoChain::new(&v.ssao));
        let graded = values.grading.enabled.then(|| grading_lut(&values.grading));
        let composite = composite_stage(graded.as_deref(), shafts.is_none(), &values.screen);
        Self { threshold, bloom, exposure, composite, ssao, lightshafts: shafts }
    }

    /// Every stage, for the frame's shader list.
    pub fn stages(&self) -> Vec<ShaderStage> {
        let mut out = vec![self.threshold.stage.clone()];
        out.extend(self.bloom.shaders().into_iter().map(|b| b.stage.clone()));
        out.push(self.exposure.stage.clone());
        out.push(self.composite.stage.clone());
        if let Some(ssao) = &self.ssao {
            out.extend([ssao.ssao.stage.clone(), ssao.blur.stage.clone()]);
        }
        if let Some(shafts) = &self.lightshafts {
            out.extend(shafts.shaders().iter().map(|s| s.stage.clone()));
        }
        out
    }
}

/// sRGB encode of `toned`, the composite's last step (WGSL).
const ENCODE: &str = r#"
fn encode(toned: vec3<f32>) -> vec3<f32> {
    let lo = toned * 12.92;
    let hi = 1.055 * pow(toned, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, toned <= vec3<f32>(0.0031308));
}
"#;

/// The composite (`final_composite_base`): `c = min(LDR + bloom, 1)`, the
/// tone curve, then the grading LUT (`lut`, else the identity's 15/16), then
/// the sRGB encode when `encode` (the screen), else linear (the albedo
/// target the lightshafts read). With `screen` colouring
/// ([`ScreenFx::colours`]), `default_ps`' hue and saturation matrix and
/// contrast between the add and the tone curve ([`screen_colour`]).
///
/// The LUT goes in as constants after the colouring's rows, four entries a
/// row, each its three bytes packed (`r | g << 8 | b << 16`, below 2^24 so
/// exact as a float). FRAME-PERF: it was a `var<private>` array written
/// into the source, which every fragment invocation initialised in full
/// (16 KB a pixel): s3d_reactor's composite took 580 ms a frame at
/// 2460×1568.
fn composite_stage(lut: Option<&[[u8; 3]]>, encode: bool, screen: &ScreenFx) -> PostShader {
    // The small level's pixels a texel in the target holding it.
    let bloom_block = if bloom_levels_own_size() { 1 } else { 4 };
    // The colouring's rows (the matrix's columns, then the contrast) first.
    let colour_rows = if screen.colours() { 5 } else { 0 };
    let lut_rows: Vec<[f32; 4]> = lut.map_or_else(Vec::new, |lut| {
        lut.chunks(4)
            .map(|four| std::array::from_fn(|k| four.get(k).map_or(0.0, |e| (u32::from(e[0]) | u32::from(e[1]) << 8 | u32::from(e[2]) << 16) as f32)))
            .collect()
    });
    let (lut_source, grade_call) = match lut {
        Some(_) => {
            (
                format!(
                    r#"
fn lut_at(i: vec3<i32>) -> vec3<f32> {{
    let k = i.x + i.y * 16 + i.z * 256;
    let v = u32(constants.rows[{colour_rows} + k / 4][k % 4]);
    return vec3<f32>(f32(v & 255u), f32((v >> 8u) & 255u), f32((v >> 16u) & 255u)) / 255.0;
}}
// The 16^3 texture read bilinearly at c*15/16 + 1/32: lattice coordinate c*15.
fn grade(c: vec3<f32>) -> vec3<f32> {{
    let t = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)) * 15.0;
    let i0 = vec3<i32>(floor(t));
    let i1 = min(i0 + vec3<i32>(1), vec3<i32>(15));
    let f = t - floor(t);
    let x00 = mix(lut_at(vec3<i32>(i0.x, i0.y, i0.z)), lut_at(vec3<i32>(i1.x, i0.y, i0.z)), f.x);
    let x10 = mix(lut_at(vec3<i32>(i0.x, i1.y, i0.z)), lut_at(vec3<i32>(i1.x, i1.y, i0.z)), f.x);
    let x01 = mix(lut_at(vec3<i32>(i0.x, i0.y, i1.z)), lut_at(vec3<i32>(i1.x, i0.y, i1.z)), f.x);
    let x11 = mix(lut_at(vec3<i32>(i0.x, i1.y, i1.z)), lut_at(vec3<i32>(i1.x, i1.y, i1.z)), f.x);
    return mix(mix(x00, x10, f.y), mix(x01, x11, f.y), f.z);
}}
"#
                ),
                "grade(curve)",
            )
        }
        None => (String::new(), "curve * (15.0 / 16.0)"),
    };
    let out = if encode { "encode(toned)" } else { "toned" };
    // The screen effects' colour moves as the camera nears an area screen
    // effect: constants (the matrix's columns, then the contrast).
    let colours = screen.colours().then(|| {
        let m = screen.hue_saturation;
        let mut rows: Vec<[f32; 4]> = (0..4).map(|c| [m[0][c], m[1][c], m[2][c], m[3][c]]).collect();
        rows.push([screen.contrast, 0.0, 0.0, 0.0]);
        rows
    });
    let rows = colour_rows + lut_rows.len();
    let block = if rows > 0 { constants_block(2, rows) } else { String::new() };
    let added = if colours.is_some() {
        r#"
    // `default_ps`: `mul(float4(blend, 1), ps_postprocess_hue_saturation_matrix)`,
    // then the contrast about the mean (DX11's `luminance > 0` guard).
    let hue_saturation = mat4x4<f32>(constants.rows[0], constants.rows[1], constants.rows[2], constants.rows[3]);
    var blend = (vec4<f32>(ldr + max(bloom, vec3<f32>(0.0)), 1.0) * hue_saturation).xyz;
    let luminance = dot(blend, vec3<f32>(0.333));
    if (luminance > 0.0) {
        blend = blend * (pow(luminance, constants.rows[4].x) / luminance);
    }
    // `min(blend, 1)`; below 0 the tone curve is below 0 too, which the LUT's
    // clamped read (and the UNORM write) takes as 0.
    let c = clamp(blend, vec3<f32>(0.0), vec3<f32>(1.0));"#.to_string()
    } else {
        "\n    let c = min(ldr + max(bloom, vec3<f32>(0.0)), vec3<f32>(1.0));".to_owned()
    };
    let shader = post_stage(
        if encode { "halo3 composite" } else { "halo3 composite (linear)" },
        &format!(
            r#"{SECOND_INPUT}{LEVEL1}{ENCODE}{lut_source}{block}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let p = vec2<i32>(frag.xy);
    let ldr = clamp(load0(p).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    // `aux_small` read bilinearly at the pixel (`bloom_xform` = (1, 1, 0, 0)).
    let bloom = level1((vec2<f32>(p) + vec2<f32>(0.5)) / 4.0, {bloom_block}).rgb;{added}
    let curve = 1.5 * c - 0.5 * c * c * c;
    let toned = {grade_call};
    return vec4<f32>({out}, 1.0);
}}
"#
        ),
    );
    let mut constants = colours.unwrap_or_default();
    constants.extend(lut_rows);
    if constants.is_empty() { shader } else { shader.with_constants(constants) }
}

// ---------------------------------------------------------------------------
// Colour grading (Ares `render/color_grading.cpp`)

/// `M3D_EPSILON`.
const M3D_EPSILON: f32 = 1.0e-6;

/// `FromRGBToHSL`: hue in degrees.
fn rgb_to_hsl(r: f32, g: f32, b: f32) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let diff = max - min;
    let l = (min + max) / 2.0;
    if diff.abs() < M3D_EPSILON {
        return [0.0, 0.0, l];
    }
    let s = if l <= 0.5 { diff / (min + max) } else { diff / (2.0 - max - min) };
    let (rd, gd, bd) = ((max - r) / diff, (max - g) / diff, (max - b) / diff);
    #[allow(clippy::float_cmp)]
    let mut h = if r == max {
        bd - gd
    } else if g == max {
        2.0 + rd - bd
    } else {
        4.0 + gd - rd
    };
    h *= 60.0;
    if h < 0.0 {
        h += 360.0;
    }
    [h, s, l]
}

/// `QqhToRgb`.
fn qqh_to_rgb(q1: f32, q2: f32, hue: f32) -> f32 {
    let hue = if hue > 360.0 {
        hue - 360.0
    } else if hue < 0.0 {
        hue + 360.0
    } else {
        hue
    };
    if hue < 60.0 {
        (q2 - q1) * hue / 60.0 + q1
    } else if hue < 180.0 {
        q2
    } else if hue < 240.0 {
        (q2 - q1) * (240.0 - hue) / 60.0 + q1
    } else {
        q1
    }
}

/// `FromHSLtoRGB`.
fn hsl_to_rgb([h, s, l]: [f32; 3]) -> [f32; 3] {
    let p2 = if l <= 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p1 = 2.0 * l - p2;
    if s.abs() < M3D_EPSILON {
        [l; 3]
    } else {
        [qqh_to_rgb(p1, p2, h + 120.0), qqh_to_rgb(p1, p2, h), qqh_to_rgb(p1, p2, h - 120.0)]
    }
}

/// `FromRGBToCMYK` (pull-out 0.5).
fn rgb_to_cmyk(r: f32, g: f32, b: f32) -> [f32; 4] {
    let (c, m, y) = (1.0 - r, 1.0 - g, 1.0 - b);
    let k = 1.0f32.min(c).min(m).min(y) * 0.5;
    if k < 1.0 { [(c - k) / (1.0 - k), (m - k) / (1.0 - k), (y - k) / (1.0 - k), k] } else { [0.0, 0.0, 0.0, k] }
}

/// `FromCMYKToRGB`.
fn cmyk_to_rgb([c, m, y, k]: [f32; 4]) -> [f32; 3] {
    if k < 1.0 {
        [1.0 - ((1.0 - k) * c + k), 1.0 - ((1.0 - k) * m + k), 1.0 - ((1.0 - k) * y + k)]
    } else {
        [0.0; 3]
    }
}

/// `ProcessSelectiveColor`: `cmyk` moved by each range's weight at `rgb`.
fn selective_color(cmyk: &mut [f32; 4], r: f32, g: f32, b: f32, colors: &[[f32; 4]; 9]) {
    let mut d = [0.0f32; 9];
    if r > g && g > b {
        d[0] = r - g;
        d[1] = g - b;
    } else if g > r && r > b {
        d[2] = g - r;
        d[1] = r - b;
    } else if g > b && b > r {
        d[2] = g - b;
        d[3] = b - r;
    } else if b > g && g > r {
        d[4] = b - g;
        d[3] = g - r;
    } else if b > r && r > g {
        d[4] = b - r;
        d[5] = r - g;
    } else if r > b && b > g {
        d[0] = r - b;
        d[5] = b - g;
    }
    let l = (r * 0.24 + g * 0.686 + b * 0.075) * 0.94117;
    let lum_scaled = l * 0.3 * 2.5;
    let lum = ((1.0 - lum_scaled) * lum_scaled / (1.09 * 1.09) - 0.15).max(0.0);
    let black_scaled = (0.94117 - l).abs() * 0.175;
    let black = (black_scaled / 0.567 / (0.99 * 0.99) - 0.225).max(0.0);
    let gray_scaled = (1.0 - (0.470585 - l).abs() / 0.94117) * 0.19;
    let gray = (gray_scaled / 0.567 / 0.49 - 0.115).max(0.0);
    d[6] = lum * 3.6 / (lum + 1.0);
    d[7] = gray * 2.0 / (gray + 1.0);
    d[8] = black * 1.8 / (black + 1.0);
    for (factor, color) in d.iter().zip(colors) {
        let scale_k = if color[3] < 0.0 { 2.0 } else { 1.0 };
        cmyk[0] += factor * color[0];
        cmyk[1] += factor * color[1];
        cmyk[2] += factor * color[2];
        cmyk[3] += factor * scale_k * color[3] * 2.0;
    }
    for v in cmyk.iter_mut() {
        *v = v.clamp(0.0, 1.0);
    }
}

/// `VibranceBias`.
fn vibrance_bias(sat: f32, hue: f32) -> f32 {
    let threshold = if hue > 127.5 || hue < 25.5 { 0.55 } else { 0.9 };
    if sat > threshold { 0.1 } else { 0.48 }
}

/// `SetColorBalanceParams`: per channel (R, G, B) its (low, gamma, high).
fn color_balance_tones(balance: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    const MAIN: f32 = 0.8;
    const OTHER: f32 = 0.7;
    const HL_SCALE: f32 = 0.333;
    let [shadows, midtones, highlights] = *balance;
    // Gamma from the midtones.
    let mut gamma = [0.0f32; 3];
    for (channel, &tone) in midtones.iter().enumerate() {
        let (own, others) = if tone >= 0.0 { (MAIN, OTHER) } else { (OTHER, MAIN) };
        for (k, g) in gamma.iter_mut().enumerate() {
            if k == channel {
                *g += tone * own;
            } else {
                *g -= tone * others;
            }
        }
    }
    let gamma = gamma.map(|g| g + 1.0);
    // Lows from the shadows, turned to the opposite hue.
    let mut low = [0.0f32; 3];
    for (channel, &tone) in shadows.iter().enumerate() {
        if tone > 0.0 {
            low[channel] += tone;
        } else {
            for (k, l) in low.iter_mut().enumerate() {
                if k != channel {
                    *l -= tone;
                }
            }
        }
    }
    let mut hsl = rgb_to_hsl(low[0], low[1], low[2]);
    hsl[0] = if hsl[0] > 180.0 { hsl[0] - 180.0 } else { hsl[0] + 180.0 };
    let low = hsl_to_rgb(hsl);
    // Highs from the highlights.
    let mut high = [0.0f32; 3];
    for (channel, &tone) in highlights.iter().enumerate() {
        if tone > 0.0 {
            high[channel] += tone * 1.2;
        } else {
            for (k, h) in high.iter_mut().enumerate() {
                if k != channel {
                    *h -= tone;
                }
            }
        }
    }
    let high = high.map(|h| (1.0 - h).max(0.001));
    std::array::from_fn(|c| [low[c] * HL_SCALE, gamma[c], high[c]])
}

/// `SetColorBalance`.
fn color_balance(tones: &[[f32; 3]; 3], rgb: &mut [f32; 3]) {
    for (v, t) in rgb.iter_mut().zip(tones) {
        let span = t[2] - t[0];
        let mut inten = if span.abs() >= M3D_EPSILON { (*v - t[0]) / span } else { *v - t[0] };
        inten = inten.clamp(0.0, 1.0);
        if t[1].abs() >= M3D_EPSILON {
            inten = inten.powf(1.0 / t[1]);
        }
        *v = inten;
    }
}

/// One LUT entry of `update_color_grading` (Ares `color_grading.cpp:727`):
/// lattice point `(r, g, b)`, each in `0..16`, before the byte store.
pub fn grade_entry(grading: &ColorGrading, r: usize, g: usize, b: usize) -> [f32; 3] {
    let mut c = [r as f32 / 16.0, g as f32 / 16.0, b as f32 / 16.0];
    if grading.enabled {
        if let Some(curves) = &grading.curves {
            c = [curves.samples[0][r & 15], curves.samples[1][g & 15], curves.samples[2][b & 15]];
        }
        if let Some([brightness, contrast]) = grading.brightness_contrast {
            for v in &mut c {
                *v = if brightness < 0.0 { *v * (1.0 + brightness) } else { *v + (1.0 - *v) * brightness };
                *v = (1.0 + contrast) * (*v - 0.5) + 0.5;
            }
        }
        if let Some(balance) = &grading.balance {
            color_balance(&color_balance_tones(balance), &mut c);
        }
        let mut hsl = rgb_to_hsl(c[0], c[1], c[2]);
        if let Some([hue, sat, light, vibrance]) = grading.hslv {
            hsl[0] += hue;
            hsl[1] = (hsl[1] + sat).max(0.0);
            hsl[1] *= vibrance_bias(hsl[1], hsl[0]) * vibrance + 1.0;
            hsl[2] += light;
        }
        if let Some([blend, hue, sat, light]) = grading.colorize {
            let orig = hsl;
            hsl[0] = (orig[0] - hue) * (1.0 - blend) + hue;
            hsl[1] = (orig[1] - sat) * (1.0 - blend) + sat;
            let mut lum = (c[0] + c[1] + c[2]) * 0.333;
            if light > 0.0 {
                lum = (1.0 - light) * lum + light;
            } else if light < 0.0 {
                lum *= light + 1.0;
            }
            hsl[2] = (orig[2] - lum) * (1.0 - blend) + lum;
        }
        c = hsl_to_rgb(hsl);
        if let Some(colors) = &grading.selective {
            let mut cmyk = rgb_to_cmyk(c[0], c[1], c[2]);
            selective_color(&mut cmyk, c[0], c[1], c[2], colors);
            c = cmyk_to_rgb(cmyk);
        }
    }
    c.map(|v| v.clamp(0.0, 1.0))
}

/// The 16³ LUT `update_color_grading` writes: index `r + 16·g + 256·b`,
/// each channel `(v·255)` truncated to a byte.
pub fn grading_lut(grading: &ColorGrading) -> Vec<[u8; 3]> {
    let mut out = Vec::with_capacity(4096);
    for b in 0..16 {
        for g in 0..16 {
            for r in 0..16 {
                out.push(grade_entry(grading, r, g, b).map(|v| (v * 255.0) as u8));
            }
        }
    }
    out
}

/// The CPU twin of the composite's LUT read: the 16³ texture filtered
/// trilinearly at `c·15/16 + 1/32` (`final_composite_base`), so lattice
/// coordinate `c·15`.
#[cfg(test)]
pub fn grade(lut: &[[u8; 3]], c: [f32; 3]) -> [f32; 3] {
    let t = c.map(|v| v.clamp(0.0, 1.0) * 15.0);
    let i0 = t.map(|v| (v.floor() as usize).min(15));
    let i1 = i0.map(|i| (i + 1).min(15));
    let f: [f32; 3] = std::array::from_fn(|k| t[k] - t[k].floor());
    let at = |r: usize, g: usize, b: usize| lut.get(r + g * 16 + b * 256).map_or([0.0; 3], |e| e.map(|v| f32::from(v) / 255.0));
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t) };
    let x00 = mix(at(i0[0], i0[1], i0[2]), at(i1[0], i0[1], i0[2]), f[0]);
    let x10 = mix(at(i0[0], i1[1], i0[2]), at(i1[0], i1[1], i0[2]), f[0]);
    let x01 = mix(at(i0[0], i0[1], i1[2]), at(i1[0], i0[1], i1[2]), f[0]);
    let x11 = mix(at(i0[0], i1[1], i1[2]), at(i1[0], i1[1], i1[2]), f[0]);
    mix(mix(x00, x10, f[1]), mix(x01, x11, f[1]), f[2])
}

// ---------------------------------------------------------------------------
// What the SSAO and lightshaft passes read of the view

/// `tan(fov_y/2)`, `tan(fov_x/2)` (the vertical scaled by the surface's
/// aspect, as both passes compute it) and the near plane of `view`.
fn view_frustum(view: &View) -> (f32, f32, f32) {
    let f = view.projection[1][1];
    let tan_v = if f.abs() > 1e-12 { 1.0 / f } else { 1.0 };
    let aspect = view.size[0].max(1) as f32 / view.size[1].max(1) as f32;
    // The free camera's reversed infinite projection holds its near plane
    // at [3][2]; another projection's near is not read [inferred: 0.05].
    let near = match view.depth {
        DepthConvention::Direct if view.projection[3][2] > 0.0 => view.projection[3][2],
        _ => 0.05,
    };
    (tan_v, tan_v * aspect, near)
}

/// `render_lightshafts`' constants (MCC `sub_18029BA94`; Ares
/// `screen_postprocess.cpp:1589`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightshaftConstants {
    /// `g_sun_pos`: the sun's texture position, then `tan(half fov)/falloff`.
    pub sun_pos: [f32; 4],
    /// `g_inner_size`: `tan(half fov)/0.001`, then the depth clamp's
    /// `2/clamp`, `−2`.
    pub inner_size: [f32; 4],
    /// The `lightshafts` copy's scale: (1, 1, 1, intensity clamp).
    pub intensity_clamp: f32,
    /// The first radial blur's scale: `clamp(w/near, 0, 1)·intensity·tint`.
    pub tint: [f32; 3],
    /// `g_center_scale` of the first blur: the centre, then the blur radius.
    pub blur_center_scale: [f32; 4],
    /// The second blur's scale: `(1 + radius)^(1/16) − 1`.
    pub second_scale: f32,
}

impl LightshaftConstants {
    pub fn new(l: &Lightshafts, view: &View) -> Self {
        let (tan_v, tan_h, near) = view_frustum(view);
        let k = 1.0f32.to_radians();
        let (pitch, heading) = (l.pitch * k, l.heading * k);
        let dir = [pitch.sin() * heading.cos(), pitch.sin() * heading.sin(), pitch.cos()];
        let clip = mat_vec(&view.view_projection(), [dir[0], dir[1], dir[2], 0.0]);
        let w = clip[3];
        let (x, y) = (clip[0] / w, clip[1] / w);
        let tint_k = (w / near).clamp(0.0, 1.0) * l.intensity;
        let center = if w > near {
            [(x + 1.0) * 0.5, (1.0 - y) * 0.5]
        } else if w < -near {
            [(1.0 - x) * 0.5, (y + 1.0) * 0.5]
        } else {
            [0.5, 0.5]
        };
        let two_over = 2.0 / l.depth_clamp;
        Self {
            sun_pos: [x * 0.5 + 0.5, 0.5 - y * 0.5, tan_h / l.falloff_radius, tan_v / l.falloff_radius],
            inner_size: [tan_h * 999.999_94, tan_v * 999.999_94, two_over, -(l.depth_clamp * two_over)],
            intensity_clamp: l.intensity_clamp,
            tint: l.tint.map(|c| c * tint_k),
            blur_center_scale: [center[0], center[1], l.blur_radius, l.blur_radius],
            second_scale: (1.0 + l.blur_radius).powf(1.0 / 16.0) - 1.0,
        }
    }
}

/// The CPU twin of `lightshafts.hlsl` at texture position `uv` with colour
/// `color` and depth-buffer value `depth`.
#[cfg(test)]
pub fn lightshaft_mask(c: &LightshaftConstants, color: [f32; 3], depth: f32, uv: [f32; 2]) -> [f32; 3] {
    let offs = [uv[0] - c.sun_pos[0], uv[1] - c.sun_pos[1]];
    let inner = [offs[0] * c.inner_size[0], offs[1] * c.inner_size[1]];
    let offs = [offs[0] * c.sun_pos[2], offs[1] * c.sun_pos[3]];
    let falloff = (1.0 - (offs[0] * offs[0] + offs[1] * offs[1])).clamp(0.0, 1.0).powi(2);
    let inner_falloff = (inner[0] * inner[0] + inner[1] * inner[1]).clamp(0.0, 1.0).powi(2).clamp(0.0, 1.0);
    let lum = 0.299 * color[0] + 0.587 * color[1] + 0.114 * color[2];
    let scale = ((lum - c.intensity_clamp) * 10.0).clamp(0.0, 1.0) * (depth * c.inner_size[2] + c.inner_size[3]).clamp(0.0, 1.0) * falloff * inner_falloff;
    color.map(|v| v * scale)
}

/// `render_ssao`'s constants (MCC `sub_18029B650`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SsaoConstants {
    /// `TEXCOORD_SCALE`: the surface's size / 4 (the noise repeats every 4
    /// pixels).
    pub texcoord_scale: [f32; 2],
    /// `SSAO_PARAMS`: radius, 16, `1/sample z threshold`, intensity.
    pub params: [f32; 4],
    /// `FRUSTUM_SCALE`: `2·tan(fov_x/2)`, `2·tan(fov_y/2)`, their inverses.
    pub frustum: [f32; 4],
    /// `PS_REG_SSAO_MV_1`, the last of the three rows MCC writes to it: the
    /// world-to-view matrix's third components negated (the camera's up,
    /// negated). `MV_2`, `MV_3` are never written (zero).
    pub mv1: [f32; 3],
}

impl SsaoConstants {
    pub fn new(s: &Ssao, view: &View) -> Self {
        let (tan_v, tan_h, _) = view_frustum(view);
        let m = &view.view;
        let up = [m[0][1], m[1][1], m[2][1]];
        let length = (up[0] * up[0] + up[1] * up[1] + up[2] * up[2]).sqrt().max(1e-12);
        Self {
            texcoord_scale: [view.size[0] as f32 * 0.25, view.size[1] as f32 * 0.25],
            params: [s.radius, 16.0, 1.0 / s.sample_z_threshold, s.intensity],
            frustum: [tan_h * 2.0, tan_v * 2.0, 1.0 / (tan_h * 2.0), 1.0 / (tan_v * 2.0)],
            mv1: up.map(|v| -v / length),
        }
    }
}

/// What the post passes read of the view: both passes' constants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PostView {
    pub lightshafts: LightshaftConstants,
    pub ssao: SsaoConstants,
}

impl PostView {
    pub fn new(values: &CameraFxValues, view: &View) -> Self {
        Self { lightshafts: LightshaftConstants::new(&values.lightshafts, view), ssao: SsaoConstants::new(&values.ssao, view) }
    }
}

/// `InitTextureSSAONoise` (Ares `screen_postprocess.cpp:2004`): the 4×4
/// rotation texture, RGBA8 as the game stores it (B, G, R, A bytes of
/// `(cos, sin, −sin, cos)·0.5 + 0.5`, truncated).
pub fn ssao_noise() -> [[f32; 4]; 16] {
    const TABLE: [u8; 16] = [0, 8, 1, 9, 4, 12, 5, 13, 11, 3, 15, 7, 6, 14, 10, 2];
    std::array::from_fn(|i| {
        let v = f32::from(TABLE[i]) / 16.0 * std::f32::consts::TAU - std::f32::consts::PI;
        let (s, c) = v.sin_cos();
        let byte = |x: f32| ((x * 255.0) as i32) as f32 / 255.0;
        let (v0, v1, v2) = (byte(c * 0.5 + 0.5), byte(s * 0.5 + 0.5), byte(0.5 - s * 0.5));
        [v2, v1, v0, v0]
    })
}

fn vec4_lit(v: [f32; 4]) -> String {
    format!("vec4<f32>({}, {}, {}, {})", lit(v[0]), lit(v[1]), lit(v[2]), lit(v[3]))
}

fn vec3_lit(v: [f32; 3]) -> String {
    format!("vec3<f32>({}, {}, {})", lit(v[0]), lit(v[1]), lit(v[2]))
}

/// A bilinear, clamped read of input 0 at texture position `uv`.
const BILINEAR0: &str = r#"
fn bilinear0(uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(input0));
    let t = uv * size - vec2<f32>(0.5);
    let i = vec2<i32>(floor(t));
    let f = t - floor(t);
    let a = mix(load0(i), load0(i + vec2<i32>(1, 0)), f.x);
    let b = mix(load0(i + vec2<i32>(0, 1)), load0(i + vec2<i32>(1, 1)), f.x);
    return mix(a, b, f.y);
}
"#;

/// The lightshaft passes (module doc), in order: `lightshafts` (albedo
/// colour, depth → bloom source), `downsample_4x4_gaussian` (→ bloom a), the
/// tinted radial blur (→ the scene copy), the plain one (→ bloom source),
/// then the screen: `min(composite + shafts, 1)` (the additive copy into the
/// 8-bit albedo target), encoded.
#[derive(Debug, Clone)]
pub struct LightshaftChain {
    pub mask: PostShader,
    pub downsample: PostShader,
    pub blurs: [PostShader; 2],
    pub add: PostShader,
    /// The downsample and both blurs write the quarter-size `aux_small`
    /// and `aux_small2` (Ares `render_lightshafts`; `rasterizer_render_
    /// targets.cpp`: 1/4 each way, `R16G16B16A16F`), and the add reads
    /// `aux_small` bilinearly, as the game does. FRAME-PERF: they ran at
    /// full size (12 ms a frame at 2460×1568). Off only under FRAME-PERF's
    /// test switch (`lightshafts`), for the picture test.
    pub small: bool,
}

impl LightshaftChain {
    pub fn new(c: &LightshaftConstants) -> Self {
        // The sun's place on screen and the frustum's: constants, moving as
        // the camera turns.
        let mask = post_stage(
            "halo3 lightshafts",
            &format!(
                r#"{SECOND_INPUT}{block}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let p = vec2<i32>(frag.xy);
    let size = vec2<f32>(textureDimensions(input0));
    let uv = frag.xy / size;
    let sun = constants.rows[0];
    let inner_size = constants.rows[1];
    var color = load0(p).rgb;
    let depth = load1(p).r;
    var offs = uv - sun.xy;
    let inner = offs * inner_size.xy;
    offs = offs * sun.zw;
    let f = clamp(1.0 - dot(offs, offs), 0.0, 1.0);
    let falloff = f * f;
    let g = clamp(dot(inner, inner), 0.0, 1.0);
    let inner_falloff = clamp(g * g, 0.0, 1.0);
    let lum = dot(color, vec3<f32>(0.299, 0.587, 0.114));
    color = color * clamp((lum - constants.rows[2].x) * 10.0, 0.0, 1.0);
    color = color * clamp(depth * inner_size.z + inner_size.w, 0.0, 1.0);
    color = color * falloff * inner_falloff;
    return vec4<f32>(color, 0.0);
}}
"#,
                block = constants_block(2, 3),
            ),
        )
        .with_constants(vec![c.sun_pos, c.inner_size, [c.intensity_clamp, 0.0, 0.0, 0.0]]);
        let small = !crate::app::model_preview::next::stages::executor::frame_caches_off("lightshafts");
        // `downsample_4x4_gaussian`'s nine `tex2D_offset` taps, 2 source
        // texels apart, bilinear, at the quarter texel's centre.
        let downsample_small = post_stage(
            "halo3 lightshafts downsample",
            &format!(
                r#"{BILINEAR0}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let uv = frag.xy / (vec2<f32>(textureDimensions(input0)) / 4.0);
    let texel = 1.0 / vec2<f32>(textureDimensions(input0));
    var c = vec4<f32>(0.00000001);
    c += 0.0625 * bilinear0(uv + vec2<f32>(-2.0, -2.0) * texel);
    c += 0.125 * bilinear0(uv + vec2<f32>(0.0, -2.0) * texel);
    c += 0.0625 * bilinear0(uv + vec2<f32>(2.0, -2.0) * texel);
    c += 0.125 * bilinear0(uv + vec2<f32>(-2.0, 0.0) * texel);
    c += 0.25 * bilinear0(uv);
    c += 0.125 * bilinear0(uv + vec2<f32>(2.0, 0.0) * texel);
    c += 0.0625 * bilinear0(uv + vec2<f32>(-2.0, 2.0) * texel);
    c += 0.125 * bilinear0(uv + vec2<f32>(0.0, 2.0) * texel);
    c += 0.0625 * bilinear0(uv + vec2<f32>(2.0, 2.0) * texel);
    return c;
}}
"#
            ),
        );
        let downsample = post_stage(
            "halo3 lightshafts downsample",
            r#"
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(frag.xy);
    var c = vec4<f32>(0.00000001);
    c += 0.0625 * load0(p + vec2<i32>(-2, -2));
    c += 0.125 * load0(p + vec2<i32>(0, -2));
    c += 0.0625 * load0(p + vec2<i32>(2, -2));
    c += 0.125 * load0(p + vec2<i32>(-2, 0));
    c += 0.25 * load0(p);
    c += 0.125 * load0(p + vec2<i32>(2, 0));
    c += 0.0625 * load0(p + vec2<i32>(-2, 2));
    c += 0.125 * load0(p + vec2<i32>(0, 2));
    c += 0.0625 * load0(p + vec2<i32>(2, 2));
    return c;
}
"#,
        );
        let sum: f32 = (1..=16).map(|i| (i * i) as f32).sum();
        let squares: [f32; 16] = std::array::from_fn(|i| ((i + 1) * (i + 1)) as f32 / sum);
        let radial = |name: &'static str, scale: f32, weights: [f32; 16], tint: [f32; 3]| {
            let weights = weights.map(lit).join(", ");
            // The centre (the sun on screen) and the tint (its depth's
            // share): constants, moving as the camera turns.
            let center = [c.blur_center_scale[0], c.blur_center_scale[1], scale, scale];
            let block = constants_block(1, 2);
            post_stage(
                name,
                &format!(
                    r#"{BILINEAR0}{block}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let size = vec2<f32>(textureDimensions(input0));
    let uv = frag.xy / size;
    let center_scale = constants.rows[0];
    let center = center_scale.xy;
    let scale = center_scale.zw;
    var weights = array<f32, 16>({weights});
    let v = uv - center;
    var blurred = vec3<f32>(0.0);
    for (var i = 0; i < 16; i++) {{
        let e = (f32(i) - 15.0) / 16.0;
        let at = center + v * pow(vec2<f32>(1.0) + scale, vec2<f32>(e));
        let mask = clamp(12.0 * at.x * (1.0 - at.x) + 1.0, 0.0, 1.0) * clamp(12.0 * at.y * (1.0 - at.y) + 1.0, 0.0, 1.0);
        blurred += bilinear0(at).rgb * weights[i] * mask;
    }}
    return vec4<f32>(blurred * constants.rows[1].rgb, 0.0);
}}
"#,
                ),
            )
            .with_constants(vec![center, [tint[0], tint[1], tint[2], 0.0]])
        };
        let blurs = [
            radial("halo3 lightshafts radial blur", c.blur_center_scale[2], squares, c.tint),
            radial("halo3 lightshafts radial blur 2", c.second_scale, [1.0 / 16.0; 16], [1.0; 3]),
        ];
        let add = post_stage(
            "halo3 lightshafts add",
            &format!(
                r#"{SECOND_INPUT}{ENCODE}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let p = vec2<i32>(frag.xy);
    let c = min(clamp(load0(p).rgb, vec3<f32>(0.0), vec3<f32>(1.0)) + max(load1(p).rgb, vec3<f32>(0.0)), vec3<f32>(1.0));
    return vec4<f32>(encode(c), 1.0);
}}
"#
            ),
        );
        // The additive `copy` of `aux_small` into the screen, read
        // bilinearly at the pixel.
        let add_small = post_stage(
            "halo3 lightshafts add",
            &format!(
                r#"{SECOND_INPUT}{ENCODE}
fn bilinear1(uv: vec2<f32>) -> vec4<f32> {{
    let size = vec2<f32>(textureDimensions(input1));
    let t = uv * size - vec2<f32>(0.5);
    let i = vec2<i32>(floor(t));
    let f = t - floor(t);
    let a = mix(load1(i), load1(i + vec2<i32>(1, 0)), f.x);
    let b = mix(load1(i + vec2<i32>(0, 1)), load1(i + vec2<i32>(1, 1)), f.x);
    return mix(a, b, f.y);
}}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let p = vec2<i32>(frag.xy);
    let uv = frag.xy / vec2<f32>(textureDimensions(input0));
    let c = min(clamp(load0(p).rgb, vec3<f32>(0.0), vec3<f32>(1.0)) + max(bilinear1(uv).rgb, vec3<f32>(0.0)), vec3<f32>(1.0));
    return vec4<f32>(encode(c), 1.0);
}}
"#
            ),
        );
        if small {
            return Self { mask, downsample: downsample_small, blurs, add: add_small, small };
        }
        Self { mask, downsample, blurs, add, small }
    }

    /// The five shaders, in order.
    pub fn shaders(&self) -> [&PostShader; 5] {
        [&self.mask, &self.downsample, &self.blurs[0], &self.blurs[1], &self.add]
    }
}

/// The SSAO passes (module doc): `ssao` (depth, normal) and `ssao_blur`
/// (depth, ssao), the blur run twice, the second multiplied into the
/// albedo target.
#[derive(Debug, Clone)]
pub struct SsaoChain {
    pub ssao: PostShader,
    pub blur: PostShader,
}

impl SsaoChain {
    pub fn new(c: &SsaoConstants) -> Self {
        let kernel: [[f32; 3]; 8] = {
            let k = |v: [f32; 3], s: f32| {
                let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                v.map(|x| x / l * s)
            };
            [
                k([1.0, -1.0, 0.5], 0.1),
                k([-1.0, -1.0, 0.5], 0.09),
                k([1.0, 1.0, 0.5], 0.08),
                k([-1.0, 1.0, 0.5], 0.07),
                k([-1.0, 0.0, 1.0], 0.06),
                k([1.0, 0.0, 1.0], 0.05),
                k([0.0, -1.0, 1.0], 0.045),
                k([0.0, 1.0, 1.0], 0.04),
            ]
        };
        let kernel = kernel.map(vec3_lit).join(", ");
        let noise = ssao_noise().map(vec4_lit).join(", ");
        // The frustum, the view's up axis and the tag's parameters:
        // constants, the axis moving as the camera turns.
        let ssao = post_stage(
            "halo3 ssao",
            &format!(
                r#"{SECOND_INPUT}{block}
fn depth_at(uv: vec2<f32>) -> f32 {{
    let size = vec2<f32>(textureDimensions(input0));
    return load0(vec2<i32>(floor(uv * size))).r;
}}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let p = vec2<i32>(frag.xy);
    let size = vec2<f32>(textureDimensions(input0));
    let uv = frag.xy / size;
    let params = constants.rows[0];
    let frustum = constants.rows[1];
    // The depth surface read as the shader reads it (module doc).
    let lin_depth = load0(p).r;
    if (lin_depth > 2000.0) {{
        return vec4<f32>(1.0);
    }}
    var kernel_const = array<vec3<f32>, 8>({kernel});
    var noise = array<vec4<f32>, 16>({noise});
    let n2 = load1(p).rgb * 2.0 - 1.0;
    let n = vec3<f32>(dot(n2, constants.rows[2].xyz), 0.0, 0.0);
    let rot = noise[(p.x & 3) + (p.y & 3) * 4];
    var kernel: array<vec3<f32>, 8>;
    let axis = normalize(n + vec3<f32>(0.0, 0.0, -1.0));
    for (var i = 0; i < 8; i++) {{
        let k = kernel_const[i];
        kernel[i] = reflect(vec3<f32>(dot(k.xy, rot.xy), dot(k.xy, rot.zw), k.z), axis);
    }}
    var sample_scale = vec3<f32>(params.x);
    sample_scale = sample_scale * (1.4 + lin_depth / 10.0);
    sample_scale = sample_scale * clamp(lin_depth * 0.5, 0.0, 1.0);
    let range_scale = params.z / sample_scale.z;
    let softness = 64.0 / sample_scale.z;
    let view_vec = (vec3<f32>(uv, 1.0) - vec3<f32>(0.5, 0.5, 0.0)) * vec3<f32>(frustum.xy, 1.0);
    let eye = lin_depth * view_vec / view_vec.z;
    var sky = vec4<f32>(0.0);
    var sum = 0.0;
    for (var i = 0; i < 2; i++) {{
        var d = vec4<f32>(0.0);
        for (var j = 0; j < 4; j++) {{
            let s = kernel[i * 4 + j] * sample_scale + eye;
            let st = s.xy / s.z * frustum.zw + vec2<f32>(0.5);
            d[j] = depth_at(st) - s.z;
        }}
        let scaled = d * range_scale;
        let valid = vec4<f32>(1.0) - (clamp(-scaled, vec4<f32>(0.0), vec4<f32>(1.0)) + clamp(abs(scaled), vec4<f32>(0.0), vec4<f32>(1.0))) * 0.5;
        let w = max(valid, vec4<f32>(0.5));
        sky += mix(vec4<f32>(1.0), clamp(d * softness + 1.0, vec4<f32>(0.0), vec4<f32>(1.0)), clamp(valid * 2.0, vec4<f32>(0.0), vec4<f32>(1.0))) * w;
        sum += dot(w, vec4<f32>(1.0));
    }}
    let color = clamp(dot(sky, vec4<f32>(1.0 / sum)), 0.0, 1.0);
    let intensity = params.w * clamp(2.0 - lin_depth / 1000.0, 0.0, 1.0);
    return vec4<f32>(mix(1.0, color * color, intensity));
}}
"#,
                block = constants_block(2, 3),
            ),
        )
        .with_constants(vec![c.params, c.frustum, [c.mv1[0], c.mv1[1], c.mv1[2], 0.0]]);
        let blur = post_stage(
            "halo3 ssao blur",
            &format!(
                r#"{SECOND_INPUT}
fn sample_diag(sm: f32, depth: f32, p: vec2<i32>, o0: vec2<i32>, o1: vec2<i32>) -> f32 {{
    let dx0 = load0(p + o0).r - depth;
    let dx1 = depth - load0(p + o1).r;
    let s0 = load1(p + o0).r;
    let s1 = load1(p + o1).r;
    if (abs(1.0 - dx1 / dx0) < 0.5) {{
        return (s0 + s1 + sm * 0.5) / 2.5;
    }} else if (abs(dx0) < abs(dx1)) {{
        return (s0 + sm) / 2.0;
    }}
    return (s1 + sm) / 2.0;
}}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let p = vec2<i32>(frag.xy);
    let ssao = load1(p).r;
    let depth = load0(p).r;
    let a = sample_diag(ssao, depth, p, vec2<i32>(-1, -1), vec2<i32>(1, 1));
    let b = sample_diag(ssao, depth, p, vec2<i32>(-1, 1), vec2<i32>(1, -1));
    return vec4<f32>((a + b) * 0.5);
}}
"#
            ),
        );
        Self { ssao, blur }
    }
}

/// Tests (CAVE-SUN): an exposure surface stage's fragment `fs` run over a
/// `size` mini level whose alpha is `alpha(row)` in the target's storage
/// rows (row 0 the screen's bottom, the renderer's y = −y), with
/// `constants` bound after the input where the stage takes them; the
/// surface's red.
#[cfg(test)]
pub(crate) fn meter_mini(gpu: &crate::app::model_preview::next::gpu::Gpu, fs: &str, constants: Option<&[[f32; 4]]>, size: [u32; 2], alpha: impl Fn(u32) -> f32) -> f32 {
    use crate::app::model_preview::next::gpu::readback::read_back;
    use wgpu::util::DeviceExt;
    let source = format!(
        "{fs}\n@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{\n    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));\n    return vec4<f32>(p * 2.0 - 1.0, 0.5, 1.0);\n}}\n"
    );
    let [w, h] = size;
    let texture = |format, usage, width: u32, height: u32| {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("meter test"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let input = texture(wgpu::TextureFormat::Rgba32Float, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, w, h);
    let bytes: Vec<u8> = (0..h).flat_map(|row| [0.0f32, 0.0, 0.0, alpha(row)].repeat(w as usize)).flat_map(f32::to_le_bytes).collect();
    gpu.queue.write_texture(
        input.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 16), rows_per_image: None },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    let output = texture(wgpu::TextureFormat::Rgba32Float, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, 1, 1);
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("meter"), source: wgpu::ShaderSource::Wgsl(source.into()) });
    let pipeline = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("meter"),
        layout: None,
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba32Float, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
    let block: Vec<u8> = constants.unwrap_or(&[]).iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let buffer = constants.map(|_| gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("meter constants"), contents: &block, usage: wgpu::BufferUsages::UNIFORM }));
    let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&input_view) }];
    if let Some(buffer) = &buffer {
        entries.push(wgpu::BindGroupEntry { binding: 1, resource: buffer.as_entire_binding() });
    }
    let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("meter"), layout: &pipeline.get_bind_group_layout(0), entries: &entries });
    let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("meter") });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("meter"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &output_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
    gpu.queue.submit([encoder.finish()]);
    let out = read_back(gpu, &output, wgpu::TextureAspect::All, 0, 0);
    f32::from_le_bytes(out[0..4].try_into().expect("a texel"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(stops: f32, auto: bool, min: f32, max: f32) -> CameraFxLayer {
        let mut l = CameraFxLayer::engine_defaults();
        l.exposure = Param::new(false, Exposure { auto, stops, min, max, brightness: 0.045f32.log2(), blend_speed: 0.02, delay: 1.0 / 30.0 });
        l
    }

    /// The default tag's numbers (C.5.1): fixed 0 stops gives
    /// `g_exposure.x` = 0.66943 and `T` = 0.803.
    #[test]
    fn the_default_tag_gives_the_documented_exposure_and_threshold() {
        let v = CameraFxValues::default();
        assert!((v.render_exposure() - 0.669_43).abs() < 1e-4, "{}", v.render_exposure());
        assert!((v.bloom_threshold() - 0.803).abs() < 1e-3, "{}", v.bloom_threshold());
        assert_eq!(v.g_exposure()[1], 128.0);
        // Self-illum 0 / 0.3 at 0 stops: no change.
        assert!((v.illum_scale() - 1.0).abs() < 1e-6);
    }

    /// Guardian (C.5.2): auto, 0 stops in [1.25, 2.5]: the still view holds
    /// 1.25 stops, exposure 1.59; self-illum at scale 0.3 follows less.
    #[test]
    fn an_auto_level_is_held_inside_its_bounds() {
        let guardian = layer(0.0, true, 1.25, 2.5);
        let v = camera_fx_values(None, Some(&guardian), Some(&layer(0.0, false, -6.0, 6.0)), None);
        assert!(v.exposure.auto);
        assert_eq!(v.stops(), 1.25);
        assert!((v.render_exposure() - 1.592).abs() < 2e-3, "{}", v.render_exposure());
        // illum = 2^(-0.7 S) when preferred is 0 and scale 0.3.
        let mut v3 = v;
        v3.self_illum_scale = 0.3;
        assert!((v3.illum_scale() - 2f32.powf(-0.7 * 1.25)).abs() < 1e-6);
        // The must-disagree case: unclamped, the exposure would be 0.669.
        assert!((v.render_exposure() - 0.669).abs() > 0.5);
    }

    /// `choose_valid_parameter`: a level saying `use default` passes to the
    /// next; the last level reached is used whatever its flag.
    #[test]
    fn each_parameter_falls_through_levels_that_say_use_default() {
        let mut cluster = layer(5.0, false, -6.0, 6.0);
        cluster.bloom_point = Param::new(true, 9.0);
        let mut scenario = layer(1.0, false, -6.0, 6.0);
        scenario.bloom_point = Param::new(false, 2.0);
        let mut default = layer(0.0, false, -6.0, 6.0);
        default.bloom_point = Param::new(true, 1.2);
        let v = camera_fx_values(Some(&cluster), Some(&scenario), Some(&default), None);
        assert_eq!(v.exposure.stops, 5.0, "the cluster's exposure does not say use default");
        assert_eq!(v.bloom_point, 2.0, "the cluster's bloom point does");
        // Everything saying use default: the default level's value stands.
        scenario.bloom_point.use_default = true;
        let v = camera_fx_values(Some(&cluster), Some(&scenario), Some(&default), None);
        assert_eq!(v.bloom_point, 1.2);
    }

    /// Palette bit 0 forces a fixed exposure; bit 1, applied after, turns
    /// auto back on with the forced value as brightness; bit 3 replaces
    /// inherent bloom and bloom intensity (jungle's `underwater`, C.5.2).
    #[test]
    fn palette_overrides_apply_in_the_engine_order() {
        let base = layer(0.0, true, 0.5, 3.3);
        let underwater = PaletteOverride::from_bits(0x09, -10.0, (0.0, 0.0), 1.5, 0.0);
        let v = camera_fx_values(None, Some(&base), None, Some(&underwater));
        assert!(!v.exposure.auto);
        assert_eq!(v.exposure.stops, -10.0);
        assert_eq!((v.bloom_inherent, v.bloom_intensity), (1.5, 0.0));
        // Bounds not overridden: the still view clamps the forced −10 to 0.5.
        assert_eq!(v.stops(), 0.5);
        let both = PaletteOverride::from_bits(0x03, -2.0, (0.0, 0.0), 0.0, 0.0);
        let v = camera_fx_values(None, Some(&base), None, Some(&both));
        assert!(v.exposure.auto, "bit 1 wins over bit 0");
        assert_eq!(v.exposure.brightness, -2.0);
    }

    #[test]
    fn the_threshold_keeps_hue_and_the_composite_follows_the_curve() {
        let c = bloom_threshold([2.0, 1.0, 0.5], 0.8, 0.2);
        let i = 0.299 * 2.0 + 0.587 + 0.114 * 0.5;
        let expect = (i - 0.8) / i;
        assert!((c[0] / 2.0 - expect).abs() < 1e-6 && (c[2] / 0.5 - expect).abs() < 1e-6);
        // Dim colour: the inherent share.
        let dim = bloom_threshold([0.1, 0.1, 0.1], 0.8, 0.2);
        assert!((dim[0] - 0.02).abs() < 1e-6);
        // White saturates at 15/16 (the identity LUT), half is 1.5·0.5 − 0.5·0.125.
        assert!((composite([1.0; 3], [0.0; 3])[0] - 15.0 / 16.0).abs() < 1e-6);
        assert!((composite([0.5; 3], [0.0; 3])[0] - (0.75 - 0.0625) * 15.0 / 16.0).abs() < 1e-6);
        assert!((BLUR_WEIGHTS.iter().sum::<f32>() - 1024.0).abs() < 1e-3);
    }

    /// H3-RECT (010_jungle): the threshold reads each pixel as the game's
    /// dark target holds it, 0..128 with a NaN written as 0 and an infinity
    /// as 128, so one non-finite HDR pixel no longer turns its block NaN
    /// (which the blurs spread into a dim, block-edged rectangle the
    /// composite drops). Four 4×4 blocks of 1.0, each with one odd pixel:
    /// +inf, NaN, 200 (over the range: 128), and the control, 100 (in the
    /// range: kept, the CPU twin's value as before).
    #[test]
    fn the_threshold_reads_pixels_in_the_dark_targets_range() {
        use crate::app::model_preview::next::gpu::readback::read_back;
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("the_threshold_reads_pixels_in_the_dark_targets_range") else { return };
        let values = CameraFxValues::default();
        let chain = values.post_chain();
        let StageSource::Wgsl(fs) = &chain.threshold.stage.source else { panic!("wgsl") };
        let source = format!(
            "{fs}\n@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{\n    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));\n    return vec4<f32>(p * 2.0 - 1.0, 0.5, 1.0);\n}}\n"
        );
        let (w, h) = (16u32, 4u32);
        // Half floats: 1.0, +inf, NaN, 200, 100.
        let (one, inf, nan, over, under) = (0x3c00u16, 0x7c00u16, 0x7e00u16, 0x5a40u16, 0x5640u16);
        let odd = [inf, nan, over, under];
        let mut texels = vec![one; (w * h * 4) as usize];
        for (block, &v) in odd.iter().enumerate() {
            let at = (w as usize + block * 4 + 1) * 4;
            texels[at..at + 3].fill(v);
        }
        // The output: the quarter-size level (`aux_small`, one texel a block)
        // where the levels take their own size, else full size with each
        // block's first pixel its texel.
        let own_size = bloom_levels_own_size();
        let (out_w, out_h, stride) = if own_size { (w / 4, h / 4, 1) } else { (w, h, 4) };
        let texture = |format, usage, width: u32, height: u32| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("threshold test"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let input = texture(wgpu::TextureFormat::Rgba16Float, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, w, h);
        let bytes: Vec<u8> = texels.iter().flat_map(|t| t.to_le_bytes()).collect();
        gpu.queue.write_texture(
            input.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 8), rows_per_image: None },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let output = texture(wgpu::TextureFormat::Rgba32Float, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, out_w, out_h);
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("threshold"), source: wgpu::ShaderSource::Wgsl(source.into()) });
        let pipeline = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("threshold"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba32Float, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
        // The threshold's constants block after its input, as the executor
        // binds it (`StageKind::FullScreenWith`).
        let rows = chain.threshold.constants.clone().expect("the threshold takes its values as constants");
        let block: Vec<u8> = rows.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let constants = {
            use wgpu::util::DeviceExt;
            gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("threshold constants"), contents: &block, usage: wgpu::BufferUsages::UNIFORM })
        };
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("threshold"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&input_view) },
                wgpu::BindGroupEntry { binding: 1, resource: constants.as_entire_binding() },
            ],
        });
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("threshold") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("threshold"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &output_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([encoder.finish()]);
        let out = read_back(gpu, &output, wgpu::TextureAspect::All, 0, 0);
        let texel = |x: usize| -> [f32; 4] { std::array::from_fn(|k| f32::from_le_bytes(out[(x * 4 + k) * 4..(x * 4 + k) * 4 + 4].try_into().unwrap())) };
        // The block's mean as the game reads it: fifteen 1.0s and the odd one.
        let expect = |odd: f32| {
            let c = (15.0 + odd) / 16.0;
            (bloom_threshold([c; 3], values.bloom_threshold(), values.bloom_inherent)[0], c)
        };
        for (block, (name, read_as)) in [("inf", 128.0), ("NaN", 0.0), ("200", 128.0), ("100 (control)", 100.0)].into_iter().enumerate() {
            let got = texel(block * stride);
            let (bloom, intensity) = expect(read_as);
            println!("{name}: {got:?}, expected bloom {bloom} intensity {intensity}");
            assert!(got.iter().all(|v| v.is_finite()), "{name}: the block stays finite: {got:?}");
            assert!((got[0] - bloom).abs() < 1e-3 * bloom.max(1.0), "{name}: bloom {} vs {bloom}", got[0]);
            assert!((got[3] - intensity).abs() < 1e-3 * intensity.max(1.0), "{name}: intensity {} vs {intensity}", got[3]);
        }
    }

    /// H3-ORBS: a live view's post chain, frame after frame, as the camera
    /// turns and the meter moves the exposure, with SSAO and lightshafts on:
    /// every frame's shaders are the first frame's (so no new pipeline is
    /// asked for), and the values that moved are in the constants. The
    /// control: the threshold's, the lightshaft mask's and the SSAO's
    /// constants are another value each frame, so written into the source,
    /// as they were, each frame was that many new shaders.
    #[test]
    fn a_turning_live_view_with_a_moving_exposure_keeps_its_post_shaders() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use std::collections::HashSet;
        const FRAMES: usize = 12;
        let base = CameraFxValues {
            exposure: Exposure { auto: true, ..CameraFxValues::default().exposure },
            lightshafts: Lightshafts::defaults(true),
            ssao: Ssao::filled(true),
            // MCC starts `ssao_enable` at 0 (off); the console's 1 runs it.
            ssao_console: SsaoConsole::On,
            // 040_voi's `voi_camera` (anti-bloom 0.2): above 0 stops the
            // threshold follows the exposure.
            anti_bloom: 0.2,
            ..CameraFxValues::default()
        };
        let chains: Vec<PostChain> = (0..FRAMES)
            .map(|k| {
                let camera = FreeCamera { yaw: 0.3 * k as f32, pitch: 0.4 - 0.05 * k as f32, ..FreeCamera::default() };
                let values = CameraFxValues { metered: Some(3.0 - 0.013 * k as f32), ..base };
                values.with_view(&camera.view([1280, 720])).post_chain()
            })
            .collect();
        assert!(chains.iter().all(|c| c.lightshafts.is_some() && c.ssao.is_some()), "SSAO and lightshafts run");
        let ids = |c: &PostChain| c.stages().iter().map(ShaderStage::id).collect::<Vec<_>>();
        let first = ids(&chains[0]);
        let every: HashSet<ShaderId> = chains.iter().flat_map(ids).collect();
        println!("{FRAMES} frames: {} shaders in all, {} in the first", every.len(), first.len());
        assert_eq!(every, first.iter().copied().collect::<HashSet<_>>(), "every frame draws the first frame's shaders");
        #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
        let distinct = |f: &dyn Fn(&PostChain) -> Option<Arc<[[f32; 4]]>>| chains.iter().map(|c| format!("{:?}", f(c))).collect::<HashSet<_>>().len();
        let thresholds = distinct(&|c| c.threshold.constants.clone());
        let masks = distinct(&|c| c.lightshafts.as_ref().and_then(|l| l.mask.constants.clone()));
        let ssao = distinct(&|c| c.ssao.as_ref().and_then(|s| s.ssao.constants.clone()));
        println!("distinct constants over the frames: threshold {thresholds}, lightshaft mask {masks}, ssao {ssao}");
        assert_eq!((thresholds, masks, ssao), (FRAMES, FRAMES, FRAMES), "control: each frame's values moved");
    }

    /// The post chain's shaders parse as WGSL, and another set of values is
    /// the same shaders with other constants: another bloom point is another
    /// threshold constant, not another threshold shader (H3-ORBS).
    #[test]
    fn the_post_chain_is_valid_wgsl_and_takes_its_values_as_constants() {
        let a = CameraFxValues::default().post_chain();
        let other = CameraFxValues { bloom_point: 3.0, ..CameraFxValues::default() };
        let b = other.post_chain();
        assert_eq!(a.threshold.id(), b.threshold.id(), "another threshold is the same shader");
        assert_ne!(a.threshold.constants, b.threshold.constants, "with another threshold constant");
        assert_eq!(a.composite.id(), b.composite.id(), "the composite reads no value");
        for stage in a.stages() {
            let StageSource::Wgsl(source) = &stage.source else { panic!("wgsl") };
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}: {e}", stage.label));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}: {e:?}", stage.label));
        }
        // Threshold, ten bloom passes, the exposure surface, the composite.
        assert_eq!(a.stages().len(), 13);
    }

    /// F11-SUN: the coarse bloom levels are blurred in their own texels. A
    /// 1D model of the chain, each pass as its shader reads (bilinear level
    /// reads, the gaussian reduce, the five-tap blurs, the bilinear add), on
    /// an 8-pixel sun of 50: its bloom falls away from the sun on both sides
    /// and still reaches 200 px. The control, the old rule (11 taps of the
    /// small level 4, 16 and 64 pixels apart), rises again 64 pixels out:
    /// the grid of copies around riverworld's sun.
    #[test]
    fn the_coarse_bloom_levels_do_not_tile_a_bright_sun() {
        const W: usize = 1024;
        fn bilinear(t: &[f32], q: f32) -> f32 {
            let b = q - 0.5;
            let i = b.floor();
            let f = b - i;
            let at = |k: f32| t[(k.max(0.0) as usize).min(t.len() - 1)];
            at(i) * (1.0 - f) + at(i + 1.0) * f
        }
        fn reduce(t: &[f32], len: usize) -> Vec<f32> {
            (0..len).map(|c| {
                let q = (c as f32 + 0.5) * 4.0;
                0.25 * bilinear(t, q - 2.0) + 0.5 * bilinear(t, q) + 0.25 * bilinear(t, q + 2.0)
            }).collect()
        }
        fn blur(t: &[f32]) -> Vec<f32> {
            let taps = [(-4.1f32, 10.0f32), (-2.3, 120.0), (-0.5, 252.0), (1.3, 120.0), (3.1, 10.0)];
            let pass = |t: &[f32], shift: f32| -> Vec<f32> {
                (0..t.len()).map(|c| taps.iter().map(|(o, w)| w * bilinear(t, c as f32 + shift + o)).sum::<f32>() / 512.0).collect()
            };
            // Across at y + 0.5 then down at x + 0.5: along x, the second is
            // the same kernel half a texel over.
            let across = pass(t, 0.5);
            pass(&across, 1.0)
        }
        fn add(fine: &[f32], coarse: &[f32]) -> Vec<f32> {
            (0..fine.len()).map(|c| fine[c] + bilinear(coarse, (c as f32 + 0.5) / 4.0)).collect()
        }
        let mut hdr = vec![0.0f32; W];
        hdr[508..516].fill(50.0);
        let n = |s: usize| W.div_ceil(s);
        let small: Vec<f32> = (0..n(4)).map(|i| hdr[i * 4..(i * 4 + 4).min(W)].iter().sum::<f32>() / 4.0).collect();
        let tiny = reduce(&small, n(16));
        let mini = blur(&reduce(&tiny, n(64)));
        let tiny2 = blur(&add(&tiny, &mini));
        let small2 = blur(&add(&small, &tiny2));
        let game: Vec<f32> = (0..W).map(|p| bilinear(&small2, (p as f32 + 0.5) / 4.0)).collect();
        let weights = BLUR_WEIGHTS.map(|w| w / 1024.0);
        let sparse = |step: i64| -> Vec<f32> {
            (0..W as i64)
                .map(|p| (0..11).map(|k| weights[k] * small[((p + (k as i64 - 5) * step).clamp(0, W as i64 - 1) as usize) / 4]).sum())
                .collect()
        };
        let (s4, s16, s64) = (sparse(4), sparse(16), sparse(64));
        let old: Vec<f32> = (0..W).map(|p| s4[p] + s16[p] + s64[p]).collect();
        let falls_away = |v: &[f32]| {
            let peak = (0..W).max_by(|&a, &b| v[a].total_cmp(&v[b])).unwrap_or(0);
            let tolerance = v[peak] * 1e-4;
            (peak..W - 1).all(|p| v[p + 1] <= v[p] + tolerance) && (1..=peak).all(|p| v[p - 1] <= v[p] + tolerance)
        };
        println!("game: {:?}; old: {:?}", [0, 32, 64, 128, 200].map(|d| game[512 + d]), [0, 32, 40, 64, 128].map(|d| old[512 + d]));
        assert!(falls_away(&game), "the game's chain falls away from the sun");
        assert!(game[712] > 0.1, "and the mini level still spreads it 200 px");
        assert!(!falls_away(&old), "the control: the old taps rise again 64 px out");
        assert!(old[576] > old[552]);
    }

    /// H3-SCREENFX: a screen effect's boost raises the render exposure and
    /// the bloom point's exposure by its stops, never the illum scale
    /// (`get_illum_render_scale`); the control: no screen effect leaves the
    /// values as they were.
    #[test]
    fn a_screen_boost_raises_the_render_exposure_not_the_illum_scale() {
        let base = CameraFxValues { anti_bloom: 0.5, exposure: Exposure { stops: 2.0, ..CameraFxValues::default().exposure }, ..CameraFxValues::default() };
        let boosted = CameraFxValues { screen: ScreenFx { exposure_boost: 3.0, ..ScreenFx::default() }, ..base };
        assert!((boosted.render_exposure() / base.render_exposure() - 8.0).abs() < 1e-4);
        assert_eq!(boosted.illum_scale(), base.illum_scale());
        assert_eq!(boosted.stops(), base.stops(), "the held stops are the level's");
        let expected = 2f32.powf((2.0 + 3.0) * 0.5) * WHITE_POINT_SCALE * base.bloom_point;
        assert!((boosted.bloom_threshold() - expected).abs() < 1e-4);
        assert!((boosted.g_alt_exposure()[1] / base.g_alt_exposure()[1] - 8.0).abs() < 1e-4);
        assert_eq!(CameraFxValues { screen: ScreenFx::default(), ..base }, base);
    }

    /// The composite's colouring (`default_ps`): the identity and contrast 1
    /// write the composite's source as before, bit for bit (the control);
    /// a contrast of 2 makes the colouring stage, which validates, and its
    /// CPU twin keeps a colour through the identity and scales grey by
    /// `pow(l, γ)/l` about its mean.
    #[test]
    fn the_composite_colours_by_the_screen_only_when_it_has_one() {
        use crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings;
        let plain = CameraFxValues::default().post_chain();
        let StageSource::Wgsl(source) = &plain.composite.stage.source else { panic!("wgsl") };
        assert!(!source.contains("hue_saturation"), "no screen effect: the composite unchanged");
        assert!(source.contains("let c = min(ldr + max(bloom, vec3<f32>(0.0)), vec3<f32>(1.0));"));
        assert!(!ScreenFx::from_settings(&Gen3ScreenSettings::default()).colours());
        assert_eq!(ScreenFx::from_settings(&Gen3ScreenSettings::default()), ScreenFx::default());

        // The identity matrix with contrast 2.
        let identity = Gen3ScreenSettings::default().color_matrix();
        let screen = ScreenFx { exposure_boost: 0.0, hue_saturation: identity, contrast: 2.0 };
        let values = CameraFxValues { screen, ..CameraFxValues::default() };
        let chain = values.post_chain();
        validate(&chain.composite.stage);
        let StageSource::Wgsl(source) = &chain.composite.stage.source else { panic!("wgsl") };
        assert!(source.contains("hue_saturation"));
        let out = screen_colour(&ScreenFx { contrast: 1.0, ..screen }, [0.2, 0.4, 0.6]);
        assert!((out[0] - 0.2).abs() < 1e-5 && (out[2] - 0.6).abs() < 1e-5, "the identity matrix keeps the colour: {out:?}");
        let mean = screen_colour(&screen, [0.5; 3]);
        let l = 0.5f32 * 3.0 * 0.333;
        assert!((mean[0] - 0.5 * l.powf(2.0) / l).abs() < 1e-5, "contrast 2 about the mean: {mean:?}");
    }

    fn validate(stage: &ShaderStage) {
        let StageSource::Wgsl(source) = &stage.source else { panic!("wgsl") };
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}: {e}", stage.label));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}: {e:?}", stage.label));
    }

    /// A free camera at the origin looking along +x, 640×360.
    fn view_along_x() -> View {
        let camera = crate::app::model_preview::next::camera::FreeCamera {
            position: blam_tags::math::RealPoint3d { x: 0.0, y: 0.0, z: 0.0 },
            yaw: 0.0,
            pitch: 0.0,
            fov_y: 1.2,
            speed: 1.0,
        };
        camera.view([640, 360])
    }

    /// The HSL conversions are each other's inverse on a hue wheel, and the
    /// engine's hue convention holds (red 0°, green 120°, blue 240°).
    #[test]
    fn hsl_round_trips_with_the_engines_hues() {
        assert_eq!(rgb_to_hsl(1.0, 0.0, 0.0), [0.0, 1.0, 0.5]);
        assert!((rgb_to_hsl(0.0, 1.0, 0.0)[0] - 120.0).abs() < 1e-4);
        assert!((rgb_to_hsl(0.0, 0.0, 1.0)[0] - 240.0).abs() < 1e-4);
        for c in [[0.2, 0.5, 0.9], [0.7, 0.1, 0.3], [0.4, 0.4, 0.4]] {
            let back = hsl_to_rgb(rgb_to_hsl(c[0], c[1], c[2]));
            assert!((0..3).all(|k| (back[k] - c[k]).abs() < 1e-4), "{c:?} → {back:?}");
        }
    }

    /// The LUT `update_color_grading` stores: grading off is the lattice
    /// `i/16` truncated (entry 15 is 239, not 255); enabled with no block is
    /// the same through the HSL round trip; brightness 0.5 lifts the middle
    /// grey (8/16) to 0.75 (byte 191), contrast 0.5 spreads it; the control,
    /// the same struct with `enable` clear, stays at 127.
    /// FRAME-PERF: the graded composite reads its LUT from its constants,
    /// after the screen colouring's rows, every entry exact; its source
    /// holds no per-invocation array (s3d_reactor's composite initialised
    /// 16 KB a pixel and took 580 ms a frame). The control: the ungraded
    /// composite takes no LUT rows.
    #[test]
    fn the_graded_composite_reads_its_lut_from_constants() {
        let grading = ColorGrading { enabled: true, brightness_contrast: Some([0.3, 0.2]), ..ColorGrading::OFF };
        let lut = grading_lut(&grading);
        let unpack = |rows: &[[f32; 4]]| -> Vec<[u8; 3]> {
            rows.iter().flatten().map(|&v| {
                let v = v as u32;
                [(v & 255) as u8, (v >> 8 & 255) as u8, (v >> 16 & 255) as u8]
            }).collect()
        };
        for (screen, base) in [(ScreenFx::default(), 0), (ScreenFx { contrast: 1.5, ..ScreenFx::default() }, 5)] {
            let shader = composite_stage(Some(&lut), true, &screen);
            let StageSource::Wgsl(source) = &shader.stage.source else { panic!("wgsl") };
            assert!(!source.contains("var<private>"), "no per-invocation array");
            let rows = shader.constants.as_deref().expect("constants");
            assert_eq!(rows.len(), base + 1024);
            assert_eq!(unpack(&rows[base..]), lut, "every entry exact after {base} colour rows");
            validate(&shader.stage);
        }
        let plain = composite_stage(None, true, &ScreenFx::default());
        assert!(plain.constants.is_none(), "control: no grading, no rows");
    }

    #[test]
    fn the_grading_lut_follows_update_color_grading() {
        let off = grading_lut(&ColorGrading::OFF);
        assert_eq!(off.len(), 4096);
        assert_eq!(off[15], [239, 0, 0], "r = 15/16, truncated");
        assert_eq!(off[8 + 8 * 16 + 8 * 256], [127; 3]);
        let plain = grading_lut(&ColorGrading { enabled: true, ..ColorGrading::OFF });
        assert!(plain.iter().zip(&off).all(|(a, b)| (0..3).all(|k| a[k].abs_diff(b[k]) <= 1)), "the round trip changes at most a byte");
        let bright = ColorGrading { enabled: true, brightness_contrast: Some([0.5, 0.0]), ..ColorGrading::OFF };
        let grey = 8 + 8 * 16 + 8 * 256;
        assert_eq!(grading_lut(&bright)[grey], [191; 3]);
        let contrast = ColorGrading { enabled: true, brightness_contrast: Some([0.5, 0.5]), ..ColorGrading::OFF };
        assert_eq!(grading_lut(&contrast)[grey], [223; 3], "(1 + 0.5)·(0.75 − 0.5) + 0.5 = 0.875");
        assert_eq!(grading_lut(&ColorGrading { enabled: false, ..bright })[grey], [127; 3], "the control: enable clear");
        // Desaturation by HSLV: a red lattice point loses chroma.
        let grey_out = ColorGrading { enabled: true, hslv: Some([0.0, -1.0, 0.0, 0.0]), ..ColorGrading::OFF };
        let e = grade_entry(&grey_out, 12, 0, 0);
        assert!((e[0] - e[1]).abs() < 1e-5 && (e[1] - e[2]).abs() < 1e-5, "{e:?}");
        // Selective colour's whites push cyan into a bright pixel (less red).
        let mut colors = [[0.0; 4]; 9];
        colors[6] = [0.5, 0.0, 0.0, 0.0];
        let sel = ColorGrading { enabled: true, selective: Some(colors), ..ColorGrading::OFF };
        assert!(grade_entry(&sel, 15, 15, 15)[0] < grade_entry(&ColorGrading { enabled: true, ..ColorGrading::OFF }, 15, 15, 15)[0]);
    }

    /// The CPU twin of the LUT read: the identity LUT gives about `c·15/16`
    /// (the old composite's factor), a graded LUT moves it.
    #[test]
    fn the_lut_read_is_trilinear_at_c_times_15() {
        let off = grading_lut(&ColorGrading::OFF);
        for c in [0.0, 0.3, 0.5, 1.0] {
            let g = grade(&off, [c; 3]);
            assert!((g[0] - c * 15.0 / 16.0).abs() < 2.0 / 255.0, "{c}: {g:?}");
        }
        let bright = grading_lut(&ColorGrading { enabled: true, brightness_contrast: Some([0.5, 0.0]), ..ColorGrading::OFF });
        assert!(grade(&bright, [0.5; 3])[0] > grade(&off, [0.5; 3])[0] + 0.1);
    }

    /// `render_lightshafts`' constants: a sun straight ahead (pitch 90°,
    /// heading 0 = +x) sits mid-screen with the full tint; the control, the
    /// sun behind (heading 180°), has no tint.
    #[test]
    fn lightshaft_constants_follow_render_lightshafts() {
        let view = view_along_x();
        let ahead = Lightshafts { enabled: true, pitch: 90.0, heading: 0.0, tint: [1.0, 0.5, 0.25], intensity: 2.0, ..Lightshafts::defaults(true) };
        let c = LightshaftConstants::new(&ahead, &view);
        assert!((c.sun_pos[0] - 0.5).abs() < 1e-4 && (c.sun_pos[1] - 0.5).abs() < 1e-4, "{:?}", c.sun_pos);
        assert!((c.tint[0] - 2.0).abs() < 1e-4 && (c.tint[2] - 0.5).abs() < 1e-4, "{:?}", c.tint);
        assert!((c.inner_size[3] + 2.0).abs() < 1e-5);
        assert!((c.second_scale - ((2.0f32).powf(1.0 / 16.0) - 1.0)).abs() < 1e-6);
        let behind = LightshaftConstants::new(&Lightshafts { heading: 180.0, ..ahead }, &view);
        assert_eq!(behind.tint, [0.0; 3]);
        // A sun up and to the left lands left of centre and above it.
        let left = LightshaftConstants::new(&Lightshafts { pitch: 80.0, heading: 20.0, ..ahead }, &view);
        assert!(left.sun_pos[0] < 0.5 && left.sun_pos[1] < 0.5, "{:?}", left.sun_pos);
    }

    /// The game's mask against the device depth (module doc): with every kit
    /// clamp (at least 1) no pixel passes, whatever its colour; the control,
    /// a clamp under 1 and a near pixel at the sun, passes colour through.
    #[test]
    fn the_lightshaft_mask_reads_the_device_depth() {
        let view = view_along_x();
        let sun = Lightshafts { enabled: true, pitch: 90.0, heading: 0.0, falloff_radius: 1.0, intensity_clamp: 0.0, ..Lightshafts::defaults(true) };
        // Just off centre (the inner falloff is zero at the sun itself).
        let uv = [0.52, 0.5];
        for clamp in [1.0, 20.0, 900.0, 5000.0] {
            let c = LightshaftConstants::new(&Lightshafts { depth_clamp: clamp, ..sun }, &view);
            for depth in [0.0, 0.5, 1.0] {
                assert_eq!(lightshaft_mask(&c, [1.0; 3], depth, uv), [0.0; 3], "clamp {clamp}, depth {depth}");
            }
        }
        let c = LightshaftConstants::new(&Lightshafts { depth_clamp: 0.5, ..sun }, &view);
        assert!(lightshaft_mask(&c, [1.0; 3], 1.0, uv)[0] > 0.1, "{:?}", lightshaft_mask(&c, [1.0; 3], 1.0, uv));
        assert_eq!(lightshaft_mask(&c, [1.0; 3], 0.2, uv), [0.0; 3], "under the clamp");
    }

    /// The passes are made only when they run: lightshafts with the tag's
    /// `enable` and a view; SSAO only when the console says so (MCC: never
    /// by default), even with the tag's `enable` set (the default tag's
    /// fill). Every new shader is valid WGSL, the graded composite included,
    /// and the linear composite differs from the screen one.
    #[test]
    fn the_extra_passes_are_made_only_when_they_run() {
        let view = view_along_x();
        let base = CameraFxValues::default().with_view(&view);
        assert!(base.ssao.enabled, "the default tag's fill enables SSAO");
        let chain = base.post_chain();
        assert!(chain.ssao.is_none(), "the console's 0 keeps it off");
        assert!(chain.lightshafts.is_none());
        let tag = CameraFxValues { ssao_console: SsaoConsole::Tag, ..base };
        assert!(tag.post_chain().ssao.is_some());
        let off = CameraFxValues { ssao_console: SsaoConsole::Tag, ssao: Ssao::filled(false), ..base };
        assert!(off.post_chain().ssao.is_none(), "−1 reads the tag's bit");
        let shafts = CameraFxValues { lightshafts: Lightshafts::defaults(true), ..base };
        let with = shafts.post_chain();
        let lightshafts = with.lightshafts.as_ref().expect("enabled with a view");
        assert!(CameraFxValues { view: None, ..shafts }.post_chain().lightshafts.is_none(), "no view, no pass");
        assert_ne!(with.composite.id(), chain.composite.id(), "the composite then writes linear colour");
        let graded = CameraFxValues { grading: ColorGrading { enabled: true, brightness_contrast: Some([0.3, 0.2]), ..ColorGrading::OFF }, ..base };
        let graded_chain = graded.post_chain();
        assert_ne!(graded_chain.composite.id(), chain.composite.id());
        validate(&graded_chain.composite.stage);
        for shader in lightshafts.shaders() {
            validate(&shader.stage);
        }
        let ssao = tag.post_chain().ssao.expect("on");
        validate(&ssao.ssao.stage);
        validate(&ssao.blur.stage);
        assert_eq!(with.stages().len(), 18);
        assert_eq!(tag.post_chain().stages().len(), 15);
        validate(&chain.exposure.stage);
        validate(&chain.bloom.mini.stage);
    }

    /// `render_ssao`'s constants, with MCC's single normal row (the camera's
    /// up, negated) and the noise texture's truncated bytes.
    #[test]
    fn ssao_constants_follow_render_ssao() {
        let view = view_along_x();
        let c = SsaoConstants::new(&Ssao::filled(true), &view);
        assert_eq!(c.texcoord_scale, [160.0, 90.0]);
        assert_eq!(c.params, [0.75, 16.0, 2.0, 1.0]);
        assert!((c.frustum[1] - 2.0 * (0.6f32).tan()).abs() < 1e-4, "{:?}", c.frustum);
        assert!((c.frustum[0] - c.frustum[1] * 640.0 / 360.0).abs() < 1e-4);
        assert!((c.mv1[2] + 1.0).abs() < 1e-5 && c.mv1[0].abs() < 1e-5, "−up: {:?}", c.mv1);
        let noise = ssao_noise();
        // Entry 0: rndTab 0 → angle −π: cos −1, sin 0 → (0.5, 0.5, 0, 0) bytes 127, 127, 0, 0.
        assert_eq!(noise[0].map(|v| (v * 255.0).round() as u8), [127, 127, 0, 0]);
        assert_ne!(noise[0], noise[1]);
    }

    /// The auto target (`calculate_new_value`): `prev + brightness −
    /// measured`, clamped min first then max. Construct's numbers: 0.045
    /// brightness (−4.474 stops), bounds −0.5…1.
    #[test]
    fn the_auto_target_is_the_games_formula() {
        let construct = Exposure { auto: true, stops: 0.0, min: -0.5, max: 1.0, brightness: 0.045f32.log2(), blend_speed: 0.02, delay: 1.0 / 30.0 };
        // A surface of −4.0 at 0 stops: −0.474.
        assert!((exposure_target(&construct, 0.0, Some(-4.0)) - (0.045f32.log2() + 4.0)).abs() < 1e-6);
        // Brighter surfaces clamp at the minimum, dimmer at the maximum.
        assert_eq!(exposure_target(&construct, 0.0, Some(0.0)), -0.5);
        assert_eq!(exposure_target(&construct, 0.0, Some(-9.0)), 1.0);
        // No surface yet: no offset, `prev + brightness`.
        assert_eq!(exposure_target(&construct, 0.0, None), -0.5);
        // min above max: the max wins (`MAX(t, min) < max ? … : max`).
        let inverted = Exposure { min: 2.0, max: 1.0, ..construct };
        assert_eq!(exposure_target(&inverted, 0.0, Some(-6.0)), 1.0);
    }

    /// Settling a still: with a surface that follows the exposure (the
    /// scene's intensity scales by `2^e`, so its log2 by `e`), a bright
    /// scene settles darker than a dim one, each at `brightness − (surface
    /// at 0 stops)` clamped, and the view's stops follow the metered value.
    /// The control: a fixed level ignores a metered value.
    #[test]
    fn a_bright_scene_settles_darker_than_a_dim_one() {
        let auto = Exposure { auto: true, stops: 0.0, min: -3.0, max: 3.0, brightness: 0.045f32.log2(), blend_speed: 0.02, delay: 1.0 / 30.0 };
        let settle = |at_zero: f32| ExposureMeter::default().settle(&auto, |e| Some(at_zero + e));
        let (bright, dim) = (settle(-3.0), settle(-6.0));
        assert!((bright - (0.045f32.log2() + 3.0)).abs() < 1e-4, "{bright}");
        assert!((dim - (0.045f32.log2() + 6.0)).abs() < 1e-4, "{dim}");
        assert!(bright < dim);
        let values = CameraFxValues { exposure: auto, metered: Some(bright), ..CameraFxValues::default() };
        assert_eq!(values.stops(), bright);
        assert_eq!(CameraFxValues { metered: None, ..values }.stops(), 0.0, "unmetered: the starting target");
        let fixed = CameraFxValues { exposure: Exposure { auto: false, ..auto }, metered: Some(bright), ..CameraFxValues::default() };
        assert_eq!(fixed.stops(), 0.0, "the control: a fixed level holds its target");
    }

    /// A live view's adaptation: the target from the surface three frames
    /// back; each frame the exposure moves `min(blend speed, |e − t| ×
    /// 0.05)` of the way, never past it, and reaches it in the limit.
    #[test]
    fn the_live_meter_reads_three_frames_back_and_blends() {
        let auto = Exposure { auto: true, stops: 0.0, min: -3.0, max: 3.0, brightness: -4.0, blend_speed: 0.02, delay: 1.0 / 30.0 };
        let mut meter = ExposureMeter::default();
        // No surface for the first frames: `prev + brightness` clamped (−3).
        meter.update(&auto);
        let first = meter.exposure;
        assert!(first < 0.0 && first > -0.1, "one blended step toward −3 ({first})");
        let blend = (0.0f32 - -3.0).abs() * 0.05;
        assert!((first - (-3.0 * blend.min(0.02))).abs() < 1e-6);
        // Surfaces arrive; the one read is three frames back.
        let mut meter = ExposureMeter::default();
        for m in [-6.0, -5.0, -4.0] {
            meter.sampled(m);
        }
        meter.update(&auto);
        // Target from −6: 0 + (−4) − (−6) = 2.
        assert!(meter.exposure > 0.0, "toward +2 ({})", meter.exposure);
        let mut meter = ExposureMeter::default();
        for _ in 0..4000 {
            meter.sampled(meter.exposure - 5.0);
            meter.update(&auto);
        }
        assert!((meter.exposure - 1.0).abs() < 0.05, "converges to brightness − (surface − e) = 1 ({})", meter.exposure);
    }

    /// CAVE-SUN: the exposure surface weights the lower screen as the game
    /// does. The bitmap's heavy rows (5–8 of 10) are the lower screen in
    /// D3D (texture coordinate 0 the top), and the scene's targets hold the
    /// bottom row first, so a mini bright in its bottom half meters
    /// brighter than one bright in its top half. Read the other way (the
    /// weights at `v`), the order flipped. The control: the bitmap's lower
    /// rows outweigh its upper rows, the direction the game takes.
    #[test]
    fn the_exposure_surface_weights_the_lower_screen() {
        let lower: u32 = EXPOSURE_WEIGHTS[90..].iter().map(|&w| u32::from(w)).sum();
        let upper: u32 = EXPOSURE_WEIGHTS[..90].iter().map(|&w| u32::from(w)).sum();
        assert!(lower > upper, "control: the bitmap's lower rows weigh more ({lower} against {upper})");
        if !bloom_levels_own_size() {
            return;
        }
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("the_exposure_surface_weights_the_lower_screen") else { return };
        let stage = exposure_stage(0.4);
        let StageSource::Wgsl(fs) = &stage.stage.source else { panic!("wgsl") };
        let constants = stage.constants.clone().expect("the sensitivity");
        let size = [18, 10];
        let bottom = meter_mini(gpu, fs, Some(&constants), size, |row| if row < 5 { 1.0 } else { 0.01 });
        let top = meter_mini(gpu, fs, Some(&constants), size, |row| if row >= 5 { 1.0 } else { 0.01 });
        println!("bottom bright {bottom}, top bright {top}");
        assert!(bottom > top + 0.1, "the lower screen weighs more: bottom-bright {bottom} against top-bright {top}");
    }

    /// The exposure surface's weights are the kit's
    /// `auto_exposure_weight` bitmap (green).
    #[test]
    fn the_exposure_weights_are_the_kits_bitmap() {
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("shaders/default_bitmaps/bitmaps/auto_exposure_weight.bitmap");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let tag = blam_tags::TagFile::read(&file).expect("the bitmap reads");
        let bitmap = blam_tags::bitmap::Bitmap::new(&tag).expect("a bitmap");
        let image = bitmap.image(0).expect("one image");
        assert_eq!((image.width(), image.height()), (18, 10));
        let rgba = blam_tags::bitmap::decode::decode_to_rgba8(image.format().expect("a format"), 18, 10, image.pixel_bytes().expect("pixels"), bitmap.p8_palette())
            .expect("decodes");
        let green: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[1]).collect();
        assert_eq!(green, EXPOSURE_WEIGHTS.to_vec());
    }
}
