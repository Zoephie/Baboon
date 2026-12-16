//! Halo 4's bloom on the level frame (W1b): MCC's `sub_1408C0540` (X360
//! `GenerateBloomSource` `0x82B0FD30`, `postprocess_bloom_buffer`
//! `0x82B06798`), as the GL preview's `h4::bloom::H4Bloom::build` runs it.
//! The pass graph is Reach's, each pass Halo 4's own source
//! (`explicit_shaders\postprocess\*.fx`, `copy\add.fx`) and nothing stored
//! scaled: Reach's ×8 and ÷32 are gone. The composite adds the result
//! unscaled ([`super::object_frame::H4Composite::with_bloom`]).
//!
//! The surfaces are a fraction of the frame (`accum_LDR_temp` /2, then
//! `aux_small`, `aux_tiny`, `aux_mini` at /4, /16, /64, each with its
//! second; RGBA16F, MCC table `0x1424A6000`), rounded as the GL preview's
//! `divided` (`floor(side / divisor + 0.5)`, at least 1): frame targets
//! sized by [`TargetDesc::divided`] (the `stages` change in
//! notes-w1b.md). A full-screen stage has no uniforms, so each pass reads
//! the scene's size from its last input, the HDR target, and works out its
//! own target's size by the same rule (and MCC's high-resolution scale,
//! `min(1, 921600 / (w·h))` past 1280×720).
//!
//! The chain (`H4Bloom::build`):
//!
//! | # | Pass | From → to |
//! |---|---|---|
//! | 1 | 29 `downsample_2x2` | HDR → temp |
//! | 2 | 159 `downsample_block_bloom_2x2` (the curve) | temp → small |
//! | 3, 4 | 49 `downsample_4x4_gaussian` | small → tiny → mini |
//! | 5, 6 | `gaussian_blur_fixed` (11, 34 × large colour) | mini → mini2 → mini |
//! | 7 | 66 `bloom_add_alpha1` × medium colour | tiny + mini → tiny2 |
//! | 8, 9 | `gaussian_blur_fixed` | tiny2 → tiny → tiny2 |
//! | 10 | 10 `add` × small colour | small + tiny2 → small2 |
//! | 11, 12 | `gaussian_blur_fixed` | small2 → small → small2 |
//!
//! The curve's intensity (159 `downsample_block_bloom_2x2`, technique
//! `colorGradingCount`, the count `SetColorGradingParameters` returns: the
//! valid lookups among its two blend slots, H2AMP Sapien `0x140C47F90`,
//! H4 `0x140C49960`) is `apply_color_grading(sample, count).a`: with a
//! lookup, its alpha read at `8·sat(rgb)·scale + offset` (the composite's
//! texel mapping, clamped, trilinear); with none, the sample's own alpha
//! (`min(a, 1/32)`). A full-screen stage binds no texture, so the level's
//! lookup alphas go in as the stage's constants ([`BloomIntensity`]);
//! [`h4_bloom_chain`] has no lookup.

use std::sync::Arc;

use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;

/// The seven surfaces' divisors of the frame, in [`bloom_targets`] order:
/// temp, small, small2, tiny, tiny2, mini, mini2.
pub const BLOOM_DIVISORS: [u32; 7] = [2, 4, 4, 16, 16, 64, 64];

const TEMP: u32 = 0;
const SMALL: u32 = 1;
const SMALL2: u32 = 2;
const TINY: u32 = 3;
const TINY2: u32 = 4;
const MINI: u32 = 5;
const MINI2: u32 = 6;

const NAMES: [&str; 7] = ["accum_LDR_temp", "aux_small", "aux_small2", "aux_tiny", "aux_tiny2", "aux_mini", "aux_mini2"];

/// The bloom's frame targets, appended after the frame's others.
pub fn bloom_targets() -> Vec<TargetDesc> {
    NAMES.into_iter().zip(BLOOM_DIVISORS).map(|(name, divisor)| TargetDesc::divided(name, wgpu::TextureFormat::Rgba16Float, divisor)).collect()
}

/// The surface the composite adds (`small2`), its targets starting at frame
/// target `base`.
pub fn bloom_result(base: u32) -> TargetRef {
    TargetRef::Frame(base + SMALL2)
}

/// The mini surface (`aux_mini`, a sixty-fourth of the frame) the
/// exposure stage reads after the chain's second gaussian
/// (`super::exposure::h4_exposure_stage`), its targets starting at frame
/// target `base`.
pub fn bloom_mini(base: u32) -> TargetRef {
    TargetRef::Frame(base + MINI)
}

/// What a chain runs on: a camera fx's bloom fields (`bloom_highlight`,
/// `bloom_inherent`, `bloom_self_illum`, `bloom_intensity` and the three
/// colours: the GL preview's `H4BloomSettings`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H4BloomSettings {
    pub highlight: f32,
    pub inherent: f32,
    pub self_illum: f32,
    pub intensity: f32,
    /// Large, medium, small.
    pub colors: [[f32; 3]; 3],
    /// MCC Halo 4's high-resolution scale on the colours (`min(1, 921600 /
    /// (w·h))` past 1280×720, `postprocess_bloom_buffer` M 0x1408BF9F6).
    /// Halo 2 Anniversary multiplayer's has none (H2AMP MCC Sapien
    /// 0x140C49D00, halo2a_tag_test 0x1408BCA00: no 921600 in either image):
    /// [`H4BloomSettings::for_engine`].
    pub resolution_scaled: bool,
}

impl H4BloomSettings {
    /// A chain that adds nothing (a gate's control).
    pub const NONE: Self = Self { highlight: 0.0, inherent: 0.0, self_illum: 0.0, intensity: 0.0, colors: [[0.0; 3]; 3], resolution_scaled: true };

    /// These settings as `game` draws them: H2AMP without the resolution
    /// scale.
    pub fn for_engine(self, game: crate::core::game::GameId) -> Self {
        Self { resolution_scaled: game != crate::core::game::GameId::Halo2Amp, ..self }
    }

    /// A colour × the intensity, alpha 1 (`scaled` without the resolution,
    /// which the passes apply).
    fn scaled(&self, level: usize) -> [f32; 4] {
        let c = self.colors[level.min(2)];
        [c[0] * self.intensity, c[1] * self.intensity, c[2] * self.intensity, 1.0]
    }
}

/// What the curve takes for its intensity (module doc).
#[derive(Debug, Clone, PartialEq)]
pub enum BloomIntensity {
    /// No colour grading lookup (`colorGradingCount` 0): the sample's alpha.
    Alpha,
    /// One lookup (`colorGradingCount` 1): its alpha at the sample's colour.
    Graded(BloomGrading),
}

/// A colour grading lookup's alpha as the curve reads it: `size` texels a
/// side, x fastest, then y, then z; `scale` and `offset` the composite's
/// texel mapping (`H4CompositeSettings::grading_scale` / `_offset`).
#[derive(Debug, Clone, PartialEq)]
pub struct BloomGrading {
    pub size: [usize; 3],
    pub alpha: Arc<[u8]>,
    pub scale: [f32; 3],
    pub offset: [f32; 3],
}

impl BloomGrading {
    /// The alphas of an RGBA8 volume of `size` (`rgba` x fastest).
    pub fn from_rgba(size: [usize; 3], rgba: &[u8], scale: [f32; 3], offset: [f32; 3]) -> Self {
        let n = size[0] * size[1] * size[2];
        let alpha: Vec<u8> = (0..n).map(|i| rgba.get(i * 4 + 3).copied().unwrap_or(0)).collect();
        Self { size, alpha: Arc::from(alpha), scale, offset }
    }

    /// The alphas three bytes to a float (exact below 2^24), four floats a
    /// row: the stage's constants.
    fn constants(&self) -> Vec<[f32; 4]> {
        let words: Vec<f32> = self.alpha.chunks(3).map(|three| three.iter().enumerate().fold(0u32, |w, (k, &b)| w | u32::from(b) << (8 * k)) as f32).collect();
        words.chunks(4).map(|four| std::array::from_fn(|k| four.get(k).copied().unwrap_or(0.0))).collect()
    }

    /// The CPU twin of the shader's read: trilinear, clamped, at `uvw`.
    #[cfg(test)]
    pub fn alpha_at(&self, uvw: [f32; 3]) -> f32 {
        let [w, h, d] = self.size.map(|s| s as i32);
        let texel = |x: i32, y: i32, z: i32| -> f32 {
            let (x, y, z) = (x.clamp(0, w - 1), y.clamp(0, h - 1), z.clamp(0, d - 1));
            f32::from(self.alpha[(x + y * w + z * w * h) as usize]) / 255.0
        };
        let p: [f32; 3] = std::array::from_fn(|k| uvw[k].clamp(0.0, 1.0) * self.size[k] as f32 - 0.5);
        let b = p.map(f32::floor);
        let f: [f32; 3] = std::array::from_fn(|k| p[k] - b[k]);
        let [x, y, z] = b.map(|v| v as i32);
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let plane = |z: i32| lerp(lerp(texel(x, y, z), texel(x + 1, y, z), f[0]), lerp(texel(x, y + 1, z), texel(x + 1, y + 1, z), f[0]), f[1]);
        lerp(plane(z), plane(z + 1), f[2])
    }
}

/// The CPU twin of the curve with no lookup (159's `colorGradingCount` 0
/// technique): the sample's colour saturated × 8 (`ps_exposure.g`), its
/// alpha at most 1/32 and the intensity `I` that alpha
/// (`apply_color_grading(sample, 0).a`), `c · (highlight · I + self_illum
/// · a + inherent)` with `I` in alpha.
#[cfg(test)]
pub fn bloom_curve(sample: [f32; 4], settings: &H4BloomSettings) -> [f32; 4] {
    let c = [0, 1, 2].map(|i| sample[i].clamp(0.0, 1.0) * 8.0);
    let a = sample[3].min(1.0 / 32.0);
    let intensity = a;
    let k = settings.highlight * intensity + settings.self_illum * a + settings.inherent;
    [c[0] * k, c[1] * k, c[2] * k, intensity]
}

/// MCC's high-resolution bloom scale (the CPU twin of the passes').
#[cfg(test)]
pub fn resolution_scale([width, height]: [u32; 2]) -> f32 {
    if width > 1280 || height > 720 { (921_600.0 / (width as f32 * height as f32)).min(1.0) } else { 1.0 }
}

/// The chain as full-screen stages and the shaders they name.
#[derive(Debug, Clone)]
pub struct H4BloomChain {
    pub stages: Vec<StageDesc>,
    pub shaders: Vec<ShaderStage>,
}

/// The names of the chain's stages.
pub fn is_bloom_stage(name: &str) -> bool {
    name.starts_with("halo4 bloom ")
}

fn wgsl_float(x: f32) -> String {
    if x.is_finite() { format!("{x:?}") } else { "0.0".to_owned() }
}

fn wgsl_vec4(v: [f32; 4]) -> String {
    format!("vec4<f32>({}, {}, {}, {})", wgsl_float(v[0]), wgsl_float(v[1]), wgsl_float(v[2]), wgsl_float(v[3]))
}

/// The passes' shared WGSL: a clamped bilinear read at a D3D texture
/// coordinate (origin top left, as wgpu's pixels), the scene's size from
/// `scene` (the last input), this target's size by the executor's rule.
const HEADER: &str = r#"
fn bilinear(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(t));
    let p = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let i0 = vec2<i32>(base);
    let hi = size - vec2<i32>(1);
    let a = textureLoad(t, clamp(i0, vec2<i32>(0), hi), 0);
    let b = textureLoad(t, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0);
    let c = textureLoad(t, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0);
    let d = textureLoad(t, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

fn texel(t: texture_2d<f32>) -> vec2<f32> {
    return vec2<f32>(1.0) / vec2<f32>(textureDimensions(t));
}

fn resolution_scale() -> f32 {
    let s = vec2<f32>(textureDimensions(scene));
    if (s.x > 1280.0 || s.y > 720.0) {
        return min(1.0, 921600.0 / (s.x * s.y));
    }
    return 1.0;
}
"#;

/// One pass into a target of frame `/ divisor`, reading `inputs` textures
/// then the scene: `body` follows `let uv = ...;`.
pub(super) fn pass_shader(label: &'static str, divisor: u32, inputs: u32, body: &str) -> ShaderStage {
    use std::fmt::Write as _;
    let mut source = String::new();
    for k in 0..inputs {
        let _ = writeln!(source, "@group(0) @binding({k}) var input{k}: texture_2d<f32>;");
    }
    let _ = writeln!(source, "@group(0) @binding({inputs}) var scene: texture_2d<f32>;");
    source.push_str(HEADER);
    let _ = write!(
        source,
        "\n@fragment\nfn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{\n    let target_size = max(floor(vec2<f32>(textureDimensions(scene)) / {d} + vec2<f32>(0.5)), vec2<f32>(1.0));\n    let uv = frag.xy / target_size;\n{body}\n}}\n",
        d = wgsl_float(divisor as f32),
    );
    ShaderStage { label, source: StageSource::Wgsl(Arc::from(source)), entry: "fs_main".to_owned() }
}

/// 29 `downsample_2x2`: the source read bilinearly at the target's
/// coordinate.
fn downsample_shader() -> ShaderStage {
    pass_shader("halo4 bloom downsample", BLOOM_DIVISORS[TEMP as usize], 1, "    return bilinear(input0, uv);")
}

/// 159's technique ([`bloom_curve`], [`BloomIntensity`]).
fn curve_shader(settings: &H4BloomSettings, intensity: &BloomIntensity) -> ShaderStage {
    let (read, rows) = match intensity {
        BloomIntensity::Alpha => ("a".to_owned(), 0),
        BloomIntensity::Graded(lut) => (format!("lut_alpha(c * {} + {})", wgsl_vec3(lut.scale), wgsl_vec3(lut.offset)), lut.constants().len()),
    };
    let body = format!(
        r#"    let s = bilinear(input0, uv);
    let c = clamp(s.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * 8.0;
    let a = min(s.a, 1.0 / 32.0);
    let intensity = {read};
    let k = {highlight} * intensity + {self_illum} * a + {inherent};
    return vec4<f32>(c * k, intensity);"#,
        highlight = wgsl_float(settings.highlight),
        self_illum = wgsl_float(settings.self_illum),
        inherent = wgsl_float(settings.inherent),
    );
    let mut shader = pass_shader("halo4 bloom curve", BLOOM_DIVISORS[SMALL as usize], 1, &body);
    if let BloomIntensity::Graded(lut) = intensity {
        // The lookup's alphas, after the two inputs (the executor's
        // constants binding).
        let StageSource::Wgsl(source) = &shader.source else { return shader };
        let [w, h, d] = lut.size.map(|s| s.max(1) as i32);
        let extra = format!(
            r#"
struct LutConstants {{
    rows: array<vec4<f32>, {rows}>,
}};
@group(0) @binding(2) var<uniform> lut: LutConstants;
fn lut_texel(i: vec3<i32>) -> f32 {{
    let c = clamp(i, vec3<i32>(0), vec3<i32>({wm}, {hm}, {dm}));
    let k = c.x + c.y * {w} + c.z * {wh};
    let word = k / 3;
    let bits = u32(lut.rows[word / 4][word % 4]);
    return f32((bits >> (u32(k % 3) * 8u)) & 255u) / 255.0;
}}
// The lookup's alpha, trilinear and clamped, at `uvw`.
fn lut_alpha(uvw: vec3<f32>) -> f32 {{
    let p = clamp(uvw, vec3<f32>(0.0), vec3<f32>(1.0)) * vec3<f32>({wf}, {hf}, {df}) - vec3<f32>(0.5);
    let b = floor(p);
    let f = p - b;
    let i = vec3<i32>(b);
    let near = mix(mix(lut_texel(i), lut_texel(i + vec3<i32>(1, 0, 0)), f.x), mix(lut_texel(i + vec3<i32>(0, 1, 0)), lut_texel(i + vec3<i32>(1, 1, 0)), f.x), f.y);
    let far = mix(mix(lut_texel(i + vec3<i32>(0, 0, 1)), lut_texel(i + vec3<i32>(1, 0, 1)), f.x), mix(lut_texel(i + vec3<i32>(0, 1, 1)), lut_texel(i + vec3<i32>(1, 1, 1)), f.x), f.y);
    return mix(near, far, f.z);
}}
"#,
            wm = w - 1,
            hm = h - 1,
            dm = d - 1,
            wh = w * h,
            wf = wgsl_float(w as f32),
            hf = wgsl_float(h as f32),
            df = wgsl_float(d as f32),
        );
        shader.source = StageSource::Wgsl(Arc::from(format!("{source}{extra}")));
    }
    shader
}

fn wgsl_vec3(v: [f32; 3]) -> String {
    format!("vec3<f32>({}, {}, {})", wgsl_float(v[0]), wgsl_float(v[1]), wgsl_float(v[2]))
}

/// 49 `downsample_4x4_gaussian`: sixteen bilinear taps at ±1 and ±3 source
/// texels, averaged.
fn gaussian_shader(divisor: u32) -> ShaderStage {
    let body = r#"    let t = texel(input0);
    var a = vec4<f32>(1e-8);
    for (var y = -3; y <= 3; y += 2) {
        for (var x = -3; x <= 3; x += 2) {
            a += bilinear(input0, uv + vec2<f32>(f32(x), f32(y)) * t);
        }
    }
    return a * (1.0 / 16.0);"#;
    pass_shader("halo4 bloom gaussian", divisor, 1, body)
}

/// 11 `blur_11_horizontal`: five taps across at −4.1, −2.3, 0, 1.3, 3.1
/// texels, each `tex2DOffsetLinear(.., −0.5, 0.5)`, weights 10, 120, 252,
/// 120, 10 over 512.
pub(super) fn horizontal_shader(divisor: u32) -> ShaderStage {
    let body = r#"    let t = texel(input0);
    return (10.0 / 512.0) * bilinear(input0, uv + vec2<f32>(-4.6, 0.5) * t) + (120.0 / 512.0) * bilinear(input0, uv + vec2<f32>(-2.8, 0.5) * t)
        + (252.0 / 512.0) * bilinear(input0, uv + vec2<f32>(-0.5, 0.5) * t) + (120.0 / 512.0) * bilinear(input0, uv + vec2<f32>(0.8, 0.5) * t)
        + (10.0 / 512.0) * bilinear(input0, uv + vec2<f32>(2.6, 0.5) * t);"#;
    pass_shader("halo4 bloom across", divisor, 1, body)
}

/// 34 `kernel_5` (`ps_kernel`, X360 `0x822658A8`: x 0.5, y −4.1 .. 3.1),
/// × `scale` (its colour × the resolution scale when `scaled`).
pub(super) fn kernel5_shader(divisor: u32, scale: [f32; 4], scaled: bool) -> ShaderStage {
    let body = format!(
        r#"    let t = texel(input0);
    let a = 0.01953125 * bilinear(input0, uv + vec2<f32>(0.5, -4.1) * t) + 0.234375 * bilinear(input0, uv + vec2<f32>(0.5, -2.3) * t)
        + 0.4921875 * bilinear(input0, uv + vec2<f32>(0.5, -0.5) * t) + 0.234375 * bilinear(input0, uv + vec2<f32>(0.5, 1.3) * t)
        + 0.01953125 * bilinear(input0, uv + vec2<f32>(0.5, 3.1) * t);
    let s = {scale};
    let k = select(s, vec4<f32>(s.rgb * resolution_scale(), s.a), {scaled});
    return a * k;"#,
        scale = wgsl_vec4(scale),
    );
    pass_shader("halo4 bloom down", divisor, 1, &body)
}

/// The colours' factor: the resolution scale, or 1 where the game has none.
fn resolution_factor(scaled: bool) -> &'static str {
    if scaled { "resolution_scale()" } else { "1.0" }
}

/// 66 `bloom_add_alpha1`: `(scale.rgb, luma(scale.rgb)) · original + added`.
fn add_alpha1_shader(divisor: u32, scale: [f32; 4], scaled: bool) -> ShaderStage {
    let body = format!(
        r#"    let k = {scale}.rgb * {factor};
    return vec4<f32>(k, dot(k, vec3<f32>(0.299, 0.587, 0.114))) * bilinear(input0, uv) + bilinear(input1, uv);"#,
        scale = wgsl_vec4(scale),
        factor = resolution_factor(scaled),
    );
    pass_shader("halo4 bloom add alpha1", divisor, 2, &body)
}

/// 10 `add` as MCC runs it: `scale · original · added.a + added`, alpha
/// `added.a`.
fn add_shader(divisor: u32, scale: [f32; 4], scaled: bool) -> ShaderStage {
    let body = format!(
        r#"    let k = {scale}.rgb * {factor};
    let b = bilinear(input1, uv);
    return vec4<f32>(k * bilinear(input0, uv).rgb * b.a + b.rgb, b.a);"#,
        scale = wgsl_vec4(scale),
        factor = resolution_factor(scaled),
    );
    pass_shader("halo4 bloom add", divisor, 2, &body)
}

/// The chain for `settings`, its seven targets from frame target `base`
/// (module doc), its curve's intensity the sample's alpha (no lookup:
/// `colorGradingCount` 0). The composite adds [`bloom_result`].
pub fn h4_bloom_chain(settings: &H4BloomSettings, base: u32) -> H4BloomChain {
    h4_bloom_chain_with(settings, base, &BloomIntensity::Alpha)
}

/// [`h4_bloom_chain`] with the curve's intensity `intensity` (a level's:
/// [`BloomIntensity::Alpha`] or [`BloomIntensity::Graded`]).
pub fn h4_bloom_chain_with(settings: &H4BloomSettings, base: u32, intensity: &BloomIntensity) -> H4BloomChain {
    let at = |k: u32| TargetRef::Frame(base + k);
    let d = |k: u32| BLOOM_DIVISORS[k as usize];
    let ones = [1.0; 4];
    let scene = TargetRef::Hdr;
    let passes: Vec<(&'static str, ShaderStage, u32, Vec<TargetRef>)> = vec![
        ("halo4 bloom downsample", downsample_shader(), TEMP, vec![scene]),
        ("halo4 bloom curve", curve_shader(settings, intensity), SMALL, vec![at(TEMP)]),
        ("halo4 bloom tiny", gaussian_shader(d(TINY)), TINY, vec![at(SMALL)]),
        ("halo4 bloom mini", gaussian_shader(d(MINI)), MINI, vec![at(TINY)]),
        ("halo4 bloom large across", horizontal_shader(d(MINI2)), MINI2, vec![at(MINI)]),
        ("halo4 bloom large down", kernel5_shader(d(MINI), settings.scaled(0), settings.resolution_scaled), MINI, vec![at(MINI2)]),
        ("halo4 bloom medium add", add_alpha1_shader(d(TINY2), settings.scaled(1), settings.resolution_scaled), TINY2, vec![at(TINY), at(MINI)]),
        ("halo4 bloom medium across", horizontal_shader(d(TINY)), TINY, vec![at(TINY2)]),
        ("halo4 bloom medium down", kernel5_shader(d(TINY2), ones, false), TINY2, vec![at(TINY)]),
        ("halo4 bloom small add", add_shader(d(SMALL2), settings.scaled(2), settings.resolution_scaled), SMALL2, vec![at(SMALL), at(TINY2)]),
        ("halo4 bloom small across", horizontal_shader(d(SMALL)), SMALL, vec![at(SMALL2)]),
        ("halo4 bloom small down", kernel5_shader(d(SMALL2), ones, false), SMALL2, vec![at(SMALL)]),
    ];
    let mut chain = H4BloomChain { stages: Vec::with_capacity(passes.len()), shaders: Vec::new() };
    let lut = match intensity {
        BloomIntensity::Graded(lut) => Some(Arc::<[[f32; 4]]>::from(lut.constants())),
        _ => None,
    };
    for (name, shader, target, mut inputs) in passes {
        // The scene last: every pass reads its size from it.
        inputs.push(scene);
        let kind = match (&lut, name) {
            (Some(constants), "halo4 bloom curve") => StageKind::FullScreenWith { fragment: shader.id(), constants: constants.clone() },
            _ => StageKind::FullScreen(shader.id()),
        };
        chain.stages.push(StageDesc {
            name,
            kind,
            targets: TargetSet { color: vec![at(target)], depth: None, inputs },
            select: Select { tags: DrawableTags(0), pass: PassFilter::All },
            ..StageDesc::default()
        });
        if !chain.shaders.iter().any(|known| known.id() == shader.id()) {
            chain.shaders.push(shader);
        }
    }
    chain
}

/// The level's bloom: one chain per distinct settings (the load's first,
/// then one per camera fx palette entry whose bloom differs), and which
/// chain each palette entry takes.
#[derive(Debug, Clone)]
pub struct H4BloomLayer {
    /// The frame target the seven surfaces start at.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub base: u32,
    pub chains: Vec<(H4BloomSettings, H4BloomChain)>,
    /// By camera fx palette entry: its chain (`None`: the load's, 0).
    pub by_entry: Vec<Option<usize>>,
}

impl H4BloomLayer {
    /// `load` (no camera: the scenario's and default's bloom) and each
    /// palette entry's settings.
    #[cfg(test)]
    pub fn new(base: u32, load: H4BloomSettings, entries: &[H4BloomSettings]) -> Self {
        Self::with_intensity(base, load, entries, &BloomIntensity::Alpha)
    }

    /// [`Self::new`] with every chain's curve reading `intensity`.
    pub fn with_intensity(base: u32, load: H4BloomSettings, entries: &[H4BloomSettings], intensity: &BloomIntensity) -> Self {
        let mut chains = vec![(load, h4_bloom_chain_with(&load, base, intensity))];
        let mut by_entry = Vec::with_capacity(entries.len());
        for settings in entries {
            let known = chains.iter().position(|(s, _)| s == settings);
            let index = known.unwrap_or_else(|| {
                chains.push((*settings, h4_bloom_chain_with(settings, base, intensity)));
                chains.len() - 1
            });
            by_entry.push(Some(index));
        }
        Self { base, chains, by_entry }
    }

    /// The chain of a view whose camera cluster names palette entry `entry`.
    pub fn chain(&self, entry: Option<usize>) -> &H4BloomChain {
        let index = entry.and_then(|e| self.by_entry.get(e).copied().flatten()).unwrap_or(0);
        &self.chains.get(index).unwrap_or(&self.chains[0]).1
    }

    /// Every chain's shaders, once each (the frame registers them all).
    pub fn shaders(&self) -> Vec<ShaderStage> {
        let mut out: Vec<ShaderStage> = Vec::new();
        for (_, chain) in &self.chains {
            for shader in &chain.shaders {
                if !out.iter().any(|known| known.id() == shader.id()) {
                    out.push(shader.clone());
                }
            }
        }
        out
    }
}

/// Replace `stages`' bloom stages, in order, by `chain`'s (same names and
/// targets; another camera fx is only other shaders).
pub fn swap_bloom(stages: &mut [StageDesc], chain: &H4BloomChain) {
    let mut made = chain.stages.iter();
    for stage in stages.iter_mut().filter(|s| is_bloom_stage(s.name)) {
        if let Some(next) = made.next() {
            *stage = next.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::FrameDesc;

    const SETTINGS: H4BloomSettings = H4BloomSettings { highlight: 0.05, inherent: 0.0, self_illum: 5.0, intensity: 3.0, colors: [[1.0; 3]; 3], resolution_scaled: true };

    /// The GL preview's order and targets: twelve passes, each reading the
    /// scene last; the result in `small2`; every shader parses and
    /// validates. Another curve is another shader (the control: the same
    /// settings share every shader).
    /// H2AMP's chain has no resolution scale on its colours (MCC Sapien
    /// `postprocess_bloom_buffer` 0x140C49D00); Halo 4's keeps it (the
    /// control), and the two chains differ only in those passes.
    #[test]
    fn halo2amp_bloom_drops_the_resolution_scale() {
        use crate::core::game::GameId;
        let sources = |settings: &H4BloomSettings| -> Vec<String> {
            h4_bloom_chain(settings, 10)
                .shaders
                .iter()
                .map(|shader| match &shader.source {
                    StageSource::Wgsl(source) => source.to_string(),
                    _ => panic!("wgsl"),
                })
                .collect()
        };
        let uses = |sources: &[String]| sources.iter().filter(|s| s.contains("* resolution_scale();")).count();
        let h4 = sources(&SETTINGS.for_engine(GameId::Halo4));
        let h2a = sources(&SETTINGS.for_engine(GameId::Halo2Amp));
        assert_eq!(uses(&h4), 2, "control: Halo 4's medium and small adds scale");
        assert!(h4.iter().any(|s| s.contains("s.rgb * resolution_scale(), s.a), true)")), "control: Halo 4's large blur scales");
        assert_eq!(uses(&h2a), 0, "H2AMP's adds do not");
        assert!(!h2a.iter().any(|s| s.contains("s.a), true)")), "H2AMP's large blur does not");
        assert_eq!(h4.len(), h2a.len());
        assert!(!SETTINGS.for_engine(GameId::Halo2Amp).resolution_scaled && SETTINGS.for_engine(GameId::Halo4).resolution_scaled);
    }

    #[test]
    fn the_chain_follows_the_gl_previews_order() {
        let chain = h4_bloom_chain(&SETTINGS, 10);
        let names: Vec<&str> = chain.stages.iter().map(|s| s.name).collect();
        assert_eq!(names.len(), 12);
        assert_eq!(names[0], "halo4 bloom downsample");
        assert_eq!(names[11], "halo4 bloom small down");
        assert!(names.iter().all(|n| is_bloom_stage(n)));
        assert_eq!(chain.stages[11].targets.color, vec![bloom_result(10)]);
        assert_eq!(bloom_result(10), TargetRef::Frame(12));
        assert!(chain.stages.iter().all(|s| s.targets.inputs.last() == Some(&TargetRef::Hdr)), "the scene's size is every pass's last input");
        assert_eq!(chain.stages[6].targets.inputs, vec![TargetRef::Frame(13), TargetRef::Frame(15), TargetRef::Hdr], "tiny + mini");
        for shader in &chain.shaders {
            let StageSource::Wgsl(source) = &shader.source else { panic!("wgsl") };
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}: {}", shader.label, e.emit_to_string(source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}: {e:?}", shader.label));
        }
        let id = |c: &H4BloomChain, k: usize| match c.stages[k].kind {
            StageKind::FullScreen(id) => id,
            _ => panic!("not full screen"),
        };
        let same = h4_bloom_chain(&SETTINGS, 10);
        assert!((0..12).all(|k| id(&same, k) == id(&chain, k)));
        let other = h4_bloom_chain(&H4BloomSettings { highlight: 0.5, ..SETTINGS }, 10);
        assert_ne!(id(&other, 1), id(&chain, 1));
        let dark = h4_bloom_chain(&H4BloomSettings { intensity: 0.0, ..SETTINGS }, 10);
        assert_ne!(id(&dark, 9), id(&chain, 9), "the intensity reaches the small add");
    }

    /// The surfaces are the frame halved, then quartered, by GL's rounding,
    /// never empty; each level and its second are two textures.
    #[test]
    fn the_surfaces_are_fractions_of_the_frame() {
        let mut frame = FrameDesc { targets: bloom_targets(), ..FrameDesc::default() };
        assert_eq!(frame.target_size(0, [1000, 700]), Some([500, 350]));
        assert_eq!(frame.target_size(5, [1000, 700]), Some([16, 11]));
        assert_eq!(frame.target_size(6, [10, 10]), Some([1, 1]), "never empty");
        assert_eq!(frame.target_size(1, [1282, 722]), Some([321, 181]), "rounded, not floored: 320.5, 180.5");
        let ordinals = frame.target_ordinals([1280, 720]);
        assert_ne!(ordinals[1], ordinals[2]);
        assert_eq!(ordinals[0], 0);
        // A fixed target of the same size is another texture too.
        frame.targets.push(TargetDesc { name: "fixed", format: wgpu::TextureFormat::Rgba16Float, size: Some([320, 180]) });
        assert_eq!(frame.target_ordinals([1280, 720])[7], 2, "aux_small and aux_small2 come first at 320×180");
    }

    /// The curve's CPU twin: white saturates to 8, luma 8; a self-lit
    /// sample adds `self_illum · a` with `a` at most 1/32; the must-disagree
    /// case, a sample of 3 unsaturated, would bloom 27 times more.
    #[test]
    fn the_curve_keeps_the_games_numbers() {
        // No self-illumination: intensity 0, and with no inherent bloom no
        // bloom (the luminance rule, the must-disagree case, gave 3.2).
        let white = bloom_curve([1.0, 1.0, 1.0, 0.0], &SETTINGS);
        assert_eq!(white, [0.0; 4], "{white:?}");
        // Self-lit: alpha 1 kept at 1/32, both terms read it.
        let lit = bloom_curve([1.0, 1.0, 1.0, 1.0], &SETTINGS);
        assert!((lit[3] - 1.0 / 32.0).abs() < 1e-7);
        assert!((lit[0] - 8.0 * (0.05 / 32.0 + 5.0 / 32.0)).abs() < 1e-5, "{lit:?}");
        let bright = bloom_curve([3.0, 3.0, 3.0, 0.0], &SETTINGS);
        assert_eq!(bright, white, "saturated first");
        assert_eq!(bloom_curve([0.5; 4], &H4BloomSettings::NONE)[0], 0.0);
        assert_eq!(resolution_scale([1280, 720]), 1.0);
        assert!((resolution_scale([1920, 1080]) - 0.444_444).abs() < 1e-5);
    }

    /// The level's curve (159's `colorGradingCount` technique): with a
    /// lookup, the intensity is its alpha at `8·sat(rgb)·scale + offset`,
    /// clamped, read through the stage's constants; without one, the
    /// sample's alpha. Every variant's shader validates; the graded curve
    /// is a `FullScreenWith` stage whose constants unpack to the lookup's
    /// alphas. The must-disagree case: a white sample's luminance is 8, the
    /// lookup's saturated alpha at most 1.
    #[test]
    fn the_level_curve_reads_the_grading_alpha() {
        // A 4³ lookup whose alpha is its Rec. 601 luma, as the kits' are.
        let n = 4usize;
        let mut rgba = Vec::new();
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    let c = [x, y, z].map(|v| (v * 255 / (n - 1)) as u8);
                    let luma = (0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2])).round() as u8;
                    rgba.extend([c[0], c[1], c[2], luma]);
                }
            }
        }
        let scale = [(n as f32 - 1.0) / n as f32; 3];
        let offset = [0.5 / n as f32; 3];
        let lut = BloomGrading::from_rgba([n; 3], &rgba, scale, offset);
        let validate = |shader: &ShaderStage| {
            let StageSource::Wgsl(source) = &shader.source else { panic!("wgsl") };
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}: {}", shader.label, e.emit_to_string(source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{}: {e:?}", shader.label));
        };
        for intensity in [BloomIntensity::Alpha, BloomIntensity::Graded(lut.clone())] {
            let chain = h4_bloom_chain_with(&SETTINGS, 10, &intensity);
            chain.shaders.iter().for_each(validate);
            let curve = &chain.stages[1];
            assert_eq!(curve.name, "halo4 bloom curve");
            match (&intensity, &curve.kind) {
                (BloomIntensity::Graded(_), StageKind::FullScreenWith { constants, .. }) => {
                    // Unpack the constants as the shader does.
                    let words: Vec<u32> = constants.iter().flatten().map(|&w| w as u32).collect();
                    let unpacked: Vec<u8> = (0..n * n * n).map(|k| ((words[k / 3] >> ((k % 3) * 8)) & 255) as u8).collect();
                    assert_eq!(&unpacked[..], &lut.alpha[..], "the constants carry the lookup's alphas");
                }
                (BloomIntensity::Graded(_), kind) => panic!("the graded curve takes constants: {kind:?}"),
                (_, kind) => assert!(matches!(kind, StageKind::FullScreen(_)), "{kind:?}"),
            }
        }
        // A white sample: c = 8, the coordinate clamps at the cube's far
        // corner, whose alpha is white's luma (255).
        let white = lut.alpha_at([8.0 * scale[0] + offset[0]; 3]);
        assert!((white - 1.0).abs() < 1e-6, "{white}");
        let grey = lut.alpha_at([0.05 * 8.0 * scale[0] + offset[0]; 3]);
        assert!(grey > 0.3 && grey < 0.5, "c = 0.4: about 0.4 · 255 luma: {grey}");
        assert_eq!(bloom_curve([1.0, 1.0, 1.0, 0.25], &SETTINGS)[3], 1.0 / 32.0, "control: without a lookup, the sample's alpha");
    }

    /// A layer keeps one chain per distinct settings; an entry with the
    /// load's settings shares chain 0, another gets its own; a view naming
    /// no entry, or one past the palette, takes the load's (the control).
    #[test]
    fn palette_entries_share_chains_by_their_settings() {
        let other = H4BloomSettings { inherent: 0.4, ..SETTINGS };
        let layer = H4BloomLayer::new(4, SETTINGS, &[SETTINGS, other, other]);
        assert_eq!(layer.chains.len(), 2);
        assert_eq!(layer.by_entry, vec![Some(0), Some(1), Some(1)]);
        let id = |c: &H4BloomChain| match c.stages[1].kind {
            StageKind::FullScreen(id) => id,
            _ => panic!("not full screen"),
        };
        assert_eq!(id(layer.chain(None)), id(&layer.chains[0].1));
        assert_eq!(id(layer.chain(Some(9))), id(&layer.chains[0].1));
        assert_ne!(id(layer.chain(Some(1))), id(layer.chain(Some(0))));
        let mut stages = vec![StageDesc { name: "albedo", ..StageDesc::default() }];
        stages.extend(layer.chain(None).stages.iter().cloned());
        swap_bloom(&mut stages, layer.chain(Some(2)));
        assert_eq!(stages[0].name, "albedo");
        assert_eq!(id(&H4BloomChain { stages: stages[1..].to_vec(), shaders: Vec::new() }), id(&layer.chains[1].1));
        assert!(layer.shaders().len() > layer.chains[0].1.shaders.len(), "the second chain's curve is registered too");
    }
}
