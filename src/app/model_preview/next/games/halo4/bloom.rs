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
//! Not the game's: the curve reads the luminance where the game reads the
//! colour grading lookup's alpha (a full-screen stage binds only targets,
//! and the lookup is a texture; GL's ungraded branch, `0.3086, 0.6094,
//! 0.0820`).

use std::sync::Arc;

use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::scene::DrawableTags;
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{PassFilter, Select, StageDesc, StageKind, TargetDesc, TargetSet};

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
}

impl H4BloomSettings {
    /// A chain that adds nothing (a gate's control).
    pub const NONE: Self = Self { highlight: 0.0, inherent: 0.0, self_illum: 0.0, intensity: 0.0, colors: [[0.0; 3]; 3] };

    /// A colour × the intensity, alpha 1 (`scaled` without the resolution,
    /// which the passes apply).
    fn scaled(&self, level: usize) -> [f32; 4] {
        let c = self.colors[level.min(2)];
        [c[0] * self.intensity, c[1] * self.intensity, c[2] * self.intensity, 1.0]
    }
}

/// The CPU twin of the curve (pass 1 of the GL preview's `bloom.frag`):
/// the sample's colour saturated × 8 (`ps_exposure.g`), its alpha at most
/// 1/32, the luminance `I`, `c · (highlight · I + self_illum · a +
/// inherent)` with `I` in alpha.
pub fn bloom_curve(sample: [f32; 4], settings: &H4BloomSettings) -> [f32; 4] {
    let c = [0, 1, 2].map(|i| sample[i].clamp(0.0, 1.0) * 8.0);
    let a = sample[3].min(1.0 / 32.0);
    let intensity = 0.3086 * c[0] + 0.6094 * c[1] + 0.0820 * c[2];
    let k = settings.highlight * intensity + settings.self_illum * a + settings.inherent;
    [c[0] * k, c[1] * k, c[2] * k, intensity]
}

/// MCC's high-resolution bloom scale (the CPU twin of the passes').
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

/// 159's technique 1 ([`bloom_curve`]).
fn curve_shader(settings: &H4BloomSettings) -> ShaderStage {
    let body = format!(
        r#"    let s = bilinear(input0, uv);
    let c = clamp(s.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * 8.0;
    let a = min(s.a, 1.0 / 32.0);
    let intensity = dot(c, vec3<f32>(0.3086, 0.6094, 0.0820));
    let k = {highlight} * intensity + {self_illum} * a + {inherent};
    return vec4<f32>(c * k, intensity);"#,
        highlight = wgsl_float(settings.highlight),
        self_illum = wgsl_float(settings.self_illum),
        inherent = wgsl_float(settings.inherent),
    );
    pass_shader("halo4 bloom curve", BLOOM_DIVISORS[SMALL as usize], 1, &body)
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

/// 66 `bloom_add_alpha1`: `(scale.rgb, luma(scale.rgb)) · original + added`.
fn add_alpha1_shader(divisor: u32, scale: [f32; 4]) -> ShaderStage {
    let body = format!(
        r#"    let k = {scale}.rgb * resolution_scale();
    return vec4<f32>(k, dot(k, vec3<f32>(0.299, 0.587, 0.114))) * bilinear(input0, uv) + bilinear(input1, uv);"#,
        scale = wgsl_vec4(scale),
    );
    pass_shader("halo4 bloom add alpha1", divisor, 2, &body)
}

/// 10 `add` as MCC runs it: `scale · original · added.a + added`, alpha
/// `added.a`.
fn add_shader(divisor: u32, scale: [f32; 4]) -> ShaderStage {
    let body = format!(
        r#"    let k = {scale}.rgb * resolution_scale();
    let b = bilinear(input1, uv);
    return vec4<f32>(k * bilinear(input0, uv).rgb * b.a + b.rgb, b.a);"#,
        scale = wgsl_vec4(scale),
    );
    pass_shader("halo4 bloom add", divisor, 2, &body)
}

/// The chain for `settings`, its seven targets from frame target `base`
/// (module doc). The composite adds [`bloom_result`].
pub fn h4_bloom_chain(settings: &H4BloomSettings, base: u32) -> H4BloomChain {
    let at = |k: u32| TargetRef::Frame(base + k);
    let d = |k: u32| BLOOM_DIVISORS[k as usize];
    let ones = [1.0; 4];
    let scene = TargetRef::Hdr;
    let passes: Vec<(&'static str, ShaderStage, u32, Vec<TargetRef>)> = vec![
        ("halo4 bloom downsample", downsample_shader(), TEMP, vec![scene]),
        ("halo4 bloom curve", curve_shader(settings), SMALL, vec![at(TEMP)]),
        ("halo4 bloom tiny", gaussian_shader(d(TINY)), TINY, vec![at(SMALL)]),
        ("halo4 bloom mini", gaussian_shader(d(MINI)), MINI, vec![at(TINY)]),
        ("halo4 bloom large across", horizontal_shader(d(MINI2)), MINI2, vec![at(MINI)]),
        ("halo4 bloom large down", kernel5_shader(d(MINI), settings.scaled(0), true), MINI, vec![at(MINI2)]),
        ("halo4 bloom medium add", add_alpha1_shader(d(TINY2), settings.scaled(1)), TINY2, vec![at(TINY), at(MINI)]),
        ("halo4 bloom medium across", horizontal_shader(d(TINY)), TINY, vec![at(TINY2)]),
        ("halo4 bloom medium down", kernel5_shader(d(TINY2), ones, false), TINY2, vec![at(TINY)]),
        ("halo4 bloom small add", add_shader(d(SMALL2), settings.scaled(2)), SMALL2, vec![at(SMALL), at(TINY2)]),
        ("halo4 bloom small across", horizontal_shader(d(SMALL)), SMALL, vec![at(SMALL2)]),
        ("halo4 bloom small down", kernel5_shader(d(SMALL2), ones, false), SMALL2, vec![at(SMALL)]),
    ];
    let mut chain = H4BloomChain { stages: Vec::with_capacity(passes.len()), shaders: Vec::new() };
    for (name, shader, target, mut inputs) in passes {
        // The scene last: every pass reads its size from it.
        inputs.push(scene);
        chain.stages.push(StageDesc {
            name,
            kind: StageKind::FullScreen(shader.id()),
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
    pub base: u32,
    pub chains: Vec<(H4BloomSettings, H4BloomChain)>,
    /// By camera fx palette entry: its chain (`None`: the load's, 0).
    pub by_entry: Vec<Option<usize>>,
}

impl H4BloomLayer {
    /// `load` (no camera: the scenario's and default's bloom) and each
    /// palette entry's settings.
    pub fn new(base: u32, load: H4BloomSettings, entries: &[H4BloomSettings]) -> Self {
        let mut chains = vec![(load, h4_bloom_chain(&load, base))];
        let mut by_entry = Vec::with_capacity(entries.len());
        for settings in entries {
            let known = chains.iter().position(|(s, _)| s == settings);
            let index = known.unwrap_or_else(|| {
                chains.push((*settings, h4_bloom_chain(settings, base)));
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
    use crate::app::model_preview::next::stages::FrameDesc;

    const SETTINGS: H4BloomSettings = H4BloomSettings { highlight: 0.05, inherent: 0.0, self_illum: 5.0, intensity: 3.0, colors: [[1.0; 3]; 3] };

    /// The GL preview's order and targets: twelve passes, each reading the
    /// scene last; the result in `small2`; every shader parses and
    /// validates. Another curve is another shader (the control: the same
    /// settings share every shader).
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
        let white = bloom_curve([1.0, 1.0, 1.0, 0.0], &SETTINGS);
        assert!((white[3] - 8.0).abs() < 1e-4, "{white:?}");
        assert!((white[0] - 8.0 * 0.05 * 8.0).abs() < 1e-3);
        let lit = bloom_curve([1.0, 1.0, 1.0, 1.0], &SETTINGS);
        assert!((lit[0] - 8.0 * (0.4 + 5.0 / 32.0)).abs() < 1e-3, "{lit:?}");
        let bright = bloom_curve([3.0, 3.0, 3.0, 0.0], &SETTINGS);
        assert_eq!(bright, white, "saturated first");
        assert_eq!(bloom_curve([0.5; 4], &H4BloomSettings::NONE)[0], 0.0);
        assert_eq!(resolution_scale([1280, 720]), 1.0);
        assert!((resolution_scale([1920, 1080]) - 0.444_444).abs() < 1e-5);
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
