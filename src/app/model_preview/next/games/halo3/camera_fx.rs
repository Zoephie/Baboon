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

#[allow(unused_imports)]
use blam_sim::render::camera_fx_settings::*;
#[allow(unused_imports)]
use blam_sim::render::color_grading::*;

use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
#[cfg(test)]
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::gpu::ShaderId;
use crate::app::model_preview::next::stages::StageKind;

/// The post chain's shaders for a view's camera FX values: the threshold,
/// the bloom and the composite, constants written into the source; the SSAO
/// and lightshaft passes when they run ([`CameraFxValues::runs_ssao`],
/// [`CameraFxValues::runs_lightshafts`]).
pub trait PostChainOf {
    fn post_chain(&self) -> PostChain;
}

impl PostChainOf for CameraFxValues {
    fn post_chain(&self) -> PostChain {
        PostChain::new(self)
    }
}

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
        use blam_sim::camera::flying_camera::FlyingCamera;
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
                let camera = FlyingCamera { yaw: 0.3 * k as f32, pitch: 0.4 - 0.05 * k as f32, ..FlyingCamera::default() };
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

    /// The composite's colouring (`default_ps`): the identity and contrast 1
    /// write the composite's source as before, bit for bit (the control);
    /// a contrast of 2 makes the colouring stage, which validates, and its
    /// CPU twin keeps a colour through the identity and scales grey by
    /// `pow(l, γ)/l` about its mean.
    #[test]
    fn the_composite_colours_by_the_screen_only_when_it_has_one() {
        use blam_sim::effects::screen_effect::Gen3ScreenSettings;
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
        let camera = blam_sim::camera::flying_camera::FlyingCamera {
            position: blam_tags::math::RealPoint3d { x: 0.0, y: 0.0, z: 0.0 },
            yaw: 0.0,
            pitch: 0.0,
            fov_y: 1.2,
            speed: 1.0,
        };
        camera.view([640, 360])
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
