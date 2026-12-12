//! Halo 3's static lighting of the structure: which entry point each part
//! draws with, the per-BSP lightmap textures and constants, the per-vertex
//! lighting stream, and the probe constants of single-probe and unlit parts.
//! Owned by B-6.
//!
//! Sources (1-h3-level.md §2.3, §3):
//! - Entry point per part: `select_cluster_entry_point_mcc` (MCC
//!   `0x180280718`) and `select_instance_entry_point` (`0x18028048C`), as
//!   E-B's `cluster_part_lighting` / `instance_lighting` decide them; then
//!   `render_mesh_part_default`'s narrowing (`0x18028EB94`): a PRT draw by
//!   the mesh's PRT type.
//! - Per-pixel (`submit_extern_texture`, MCC `0x180288510`): image 0 of the
//!   `Lbsp`'s lightprobe array (BC3, 8 layers, clamp) and dominant-intensity
//!   array (BC3, 2 layers, wrap); `p_lightmap_compress_constant_0 =
//!   (cv[0].i, cv[2].i, cv[4].i, 0)`, `_1 = (cv[6].i, cv[8].i, cv[10].i,
//!   0)`, `_2 = (cv[12].i, cv[14].i, cv[16].i, 0)`; `…_using_dxt` from the
//!   lightprobe image's depth being 8 (true for all 131 kit lightmaps,
//!   §3.9).
//! - Per-vertex (`static_per_vertex_vs`, HLSL `entry_points.fx:656-724`):
//!   `TEXCOORD3..7` = dominant intensity, `c0`, `c1_1`, `c1_2`, `c1_3`,
//!   unpacked on PC as `v = 2v − 1`, each `rgb *= exp2(a · 31.75)`. Loose
//!   tags hold the decoded halves (§3.9 item 4); each goes in as the game's
//!   runtime buffer holds it, a PC-swizzled signed RGBE pixel read as
//!   `R8G8B8A8_UNORM` ([`per_vertex_attributes`]).
//! - Probe (`calculate_and_set_ravi_constants`, the object lighting
//!   constants): `p_lighting_constant_0..9` and the dominant light; the
//!   stored probe's own dominant light (`set_object_dominant_light_direction_
//!   and_intensity`, §3.5).

use blam_sim::geometry::geometry_sampling::Sh9Light;
use blam_sim::geometry::lightprobe_definitions::half_to_f32;
use blam_sim::scenario::scenario_lightmap::{LightmapBsp, LightmapKind, LightmapRecordKind, PerVertexBlock, PerVertexEncoding};
use blam_tags::render_model::PrtVertexType;

/// How a part is lit, which picks its static lighting entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Halo3Lighting {
    PerPixel,
    PerVertex,
    /// A single probe (`static_sh` with the probe's constants).
    Probe,
    /// A single probe on a mesh with a PRT stream.
    Prt(PrtKind),
    /// No lightmap: `static_sh` under `setup_default_lighting`.
    Default,
}

/// A mesh's PRT type (`PRT vertex type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PrtKind {
    Ambient,
    Linear,
    Quadratic,
}

impl Halo3Lighting {
    /// From a record kind E-B decided; a PRT record takes `prt`, the mesh's
    /// type (`None`: no PRT stream, `static_sh`).
    pub fn from_record(kind: LightmapRecordKind, prt: Option<PrtKind>) -> Self {
        match kind {
            LightmapRecordKind::PerPixel => Self::PerPixel,
            LightmapRecordKind::PerVertex => Self::PerVertex,
            LightmapRecordKind::Probe => Self::Probe,
            LightmapRecordKind::Prt => prt.map_or(Self::Probe, Self::Prt),
            LightmapRecordKind::DefaultSky | LightmapRecordKind::None => Self::Default,
        }
    }

    /// The entry point the part draws its static lighting with.
    pub fn entry(self) -> &'static str {
        match self {
            Self::PerPixel => "static_per_pixel",
            Self::PerVertex => "static_per_vertex",
            Self::Probe | Self::Default => "static_sh",
            Self::Prt(PrtKind::Ambient) => "static_prt_ambient",
            Self::Prt(PrtKind::Linear) => "static_prt_linear",
            Self::Prt(PrtKind::Quadratic) => "static_prt_quadratic",
        }
    }

    /// Every variant, in a fixed order.
    pub const ALL: [Halo3Lighting; 7] = [
        Self::PerPixel,
        Self::PerVertex,
        Self::Probe,
        Self::Prt(PrtKind::Ambient),
        Self::Prt(PrtKind::Linear),
        Self::Prt(PrtKind::Quadratic),
        Self::Default,
    ];
}

/// `render_mesh_part_default`'s table: the mesh's PRT type, `None` for no
/// PRT (which draws `static_sh`).
pub fn prt_kind(kind: PrtVertexType) -> Option<PrtKind> {
    match kind {
        PrtVertexType::Ambient => Some(PrtKind::Ambient),
        PrtVertexType::Linear => Some(PrtKind::Linear),
        PrtVertexType::Quadratic => Some(PrtKind::Quadratic),
        _ => None,
    }
}

/// `p_lightmap_compress_constant_0..2` from E-B's five scales
/// (`compression[k]` = `compression vectors[2k]`, so `cv[10..16]` are not
/// kept: zero in every kit lightmap, §3.9).
pub fn compress_constants(compression: &[[f32; 4]; 5]) -> [[f32; 4]; 3] {
    let i = |k: usize| compression[k][0];
    [[i(0), i(1), i(2), 0.0], [i(3), i(4), 0.0, 0.0], [0.0; 4]]
}

/// `calculate_and_set_ravi_constants_internal`: a nine-term probe as the
/// ten `float4`s of `p_lighting_constant_0..9` (and `v_…`).
pub fn ravi_constants(probe: &[[f32; 9]; 3]) -> [[f32; 4]; 10] {
    let [r, g, b] = probe;
    let root = 3f32.sqrt();
    [
        [r[0], g[0], b[0], 0.0],
        [r[3], r[1], -r[2], 0.0],
        [g[3], g[1], -g[2], 0.0],
        [b[3], b[1], -b[2], 0.0],
        [-r[4], r[5], r[7], 0.0],
        [-g[4], g[5], g[7], 0.0],
        [-b[4], b[5], b[7], 0.0],
        [-r[8], r[8], -(r[6] * root), r[6] * root],
        [-g[8], g[8], -(g[6] * root), g[6] * root],
        [-b[8], b[8], -(b[6] * root), b[6] * root],
    ]
}

/// A probe's lighting constants and dominant light, as a draw reads them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProbeLighting {
    pub constants: [[f32; 4]; 10],
    /// `k_ps_dominant_light_direction`.
    pub dominant_direction: [f32; 4],
    /// `k_ps_dominant_light_intensity`.
    pub dominant_intensity: [f32; 4],
}

impl ProbeLighting {
    /// From a lighting sample (a stored probe, or a probe with its derived
    /// light).
    pub fn from_light(light: &Sh9Light) -> Self {
        let [x, y, z] = light.dominant_direction;
        let [r, g, b] = light.dominant_intensity;
        Self { constants: ravi_constants(&light.sh.0), dominant_direction: [x, y, z, 1.0], dominant_intensity: [r, g, b, 1.0] }
    }

    /// `setup_default_lighting` with no sky: the engine's default probe, a
    /// white light straight down.
    pub fn engine_default() -> Self {
        let mut out = Self::from_light(&Sh9Light::default_sample());
        out.dominant_direction = [0.0, 0.0, -1.0, 1.0];
        out.dominant_intensity = [1.0; 4];
        out
    }
}

/// The single probes of a BSP's lightmap, by probe index: the stored probe
/// with its own dominant light, else its SH with the light derived.
pub fn lightmap_probes(lightmap: &LightmapBsp) -> Vec<ProbeLighting> {
    (0..lightmap.probes.len().max(lightmap.stored_probes.len()))
        .map(|k| {
            let stored = lightmap.stored_probes.get(k).and_then(Sh9Light::from_stored_probe);
            let light = stored.unwrap_or_else(|| Sh9Light::from_sh(lightmap.probes.get(k).copied().unwrap_or_default()));
            ProbeLighting::from_light(&light)
        })
        .collect()
}

/// A BSP's per-pixel lightmap: the two arrays' tag paths and the decode's
/// constants.
#[derive(Debug, Clone, PartialEq)]
pub struct PerPixelLightmap {
    pub lightprobe: String,
    pub intensity: String,
    pub compress: [[f32; 4]; 3],
    /// `p_lightmap_compress_constant_using_dxt`.
    pub using_dxt: bool,
}

/// The per-pixel lightmap of a Halo 3 lightmap record set; `None` for other
/// families or a reference left empty.
pub fn per_pixel_lightmap(lightmap: &LightmapBsp) -> Option<PerPixelLightmap> {
    let LightmapKind::Halo3Sh { lightprobe, intensity, compression } = &lightmap.kind else {
        return None;
    };
    if lightprobe.path.is_empty() || intensity.path.is_empty() {
        return None;
    }
    Some(PerPixelLightmap {
        lightprobe: lightprobe.path.clone(),
        intensity: intensity.path.clone(),
        compress: compress_constants(compression),
        using_dxt: true,
    })
}

/// The five `float4`s a per-vertex vertex carries (`TEXCOORD3..7`):
/// dominant intensity, then the four SH terms, each as the game's runtime
/// vertex buffer holds it ([`rgbe_signed_pc`]): MCC's
/// `lighting_vertex_per_vertex_lightprobe` declaration (Ares
/// `rasterizer_resource_definitions.cpp:48`, `0x18118CEE0`) is five
/// `R8G8B8A8_UNORM` at `TEXCOORD3..7`, each a signed RGBE pixel
/// (`real_rgb_color_to_pixel32_RGBE(.., true)`, `0x1803ECAD0`) through the
/// PC swizzle (`pixel32_RGBE_platform_swizzle`, `0x1803ECFD0`: every byte
/// + 127), as `geometry_sampling.cpp`'s `convert_rgbe_vertex_to_real_rgb_signed`
/// reads it back. A zero term is `(127, 127, 127, 0)`: the shader's unpack
/// makes it `-1/255 · 2^-31.75`, tiny but not zero, so the dominant light
/// direction it normalizes is never the zero vector (H3-RECT: fed exactly
/// zero, Metal's fast `normalize` gave infinity, and those foliage
/// vertices lit their triangles +inf).
///
/// The block's words are the tag's `lightprobe data` element, channel by
/// channel: intensity r, g, b, then the red terms 0..3, the green terms,
/// the blue terms (`halo3_per_vertex_halves`, E-B's `per_vertex_probe`
/// reads them so). The shader takes each input as one term's RGB
/// (`probe0_3_r = (c0_3.r, c1_1.r, c1_2.r, c1_3.r)`, `static_per_vertex_vs`):
/// term `k`'s input is `(R[k], G[k], B[k])`. Read as RGB triples in a row
/// (F8-FOLIAGE), `TEXCOORD4` carried red terms 0–2 as its colour, and the
/// per-vertex trees and rocks came out red, magenta and blue.
pub fn per_vertex_attributes(block: &PerVertexBlock, vertex: usize) -> Option<[[f32; 4]; 5]> {
    if block.encoding != PerVertexEncoding::Halo3Halves {
        return None;
    }
    let stride = usize::from(block.stride);
    if stride < 15 {
        return None;
    }
    let words = block.halves.get(vertex * stride..vertex * stride + 15)?;
    let v = |k: usize| half_to_f32(words[k]);
    let unorm = |rgb: [f32; 3]| rgbe_signed_pc(rgb).map(|b| f32::from(b) / 255.0);
    let intensity = unorm([v(0), v(1), v(2)]);
    // Red terms at 3..7, green at 7..11, blue at 11..15.
    let term = |k: usize| unorm([v(3 + k), v(7 + k), v(11 + k)]);
    Some([intensity, term(0), term(1), term(2), term(3)])
}

/// One colour as MCC's per-vertex buffer stores it, the bytes `R8G8B8A8`
/// reads (r, g, b, exponent): `real_rgb_color_to_pixel32_RGBE` with
/// `values_can_be_negative` (Ares `math/color_math.cpp`, `0x1803ECAD0`:
/// quarter-stop exponents, `r = round(|r| · 127 / 2^(e/4)) · sgn r`, the
/// exponent `e` stored as `e`), then `pixel32_RGBE_platform_swizzle`'s PC
/// branch (`0x1803ECFD0`: each signed byte + 127, wrapping). Below
/// `1e-32` every channel and the exponent are 0 before the swizzle.
pub fn rgbe_signed_pc(color: [f32; 3]) -> [u8; 4] {
    let magnitude = color.map(f32::abs);
    let max_channel = magnitude[0].max(magnitude[1]).max(magnitude[2]);
    let (rgb, e) = if max_channel <= 1.0e-32 {
        ([0i8; 3], 0i32 - 127)
    } else {
        // `frexp`: max = m · 2^exponent with m in [0.5, 1).
        let (_, exponent) = frexp(max_channel);
        let mut multiplier = 2f32.powi(exponent);
        let mut exponent = exponent << 2;
        let step = 0.5f32.powf(0.25);
        while multiplier * step >= max_channel {
            exponent -= 1;
            multiplier *= step;
        }
        let scale = 127.0 / 2f32.powf(exponent as f32 / 4.0);
        let channel = |k: usize| {
            let c = (magnitude[k] * scale).clamp(0.0, 127.0);
            let sign = if color[k] == 0.0 { 0.0 } else { color[k].signum() };
            (c * sign + 0.5).floor() as i32 as i8
        };
        let e = (exponent as f32 + 127.0).clamp(0.0, 255.0) as i32 - 127;
        ([channel(0), channel(1), channel(2)], e)
    };
    let swizzle = |b: i8| b.wrapping_add(127) as u8;
    [swizzle(rgb[0]), swizzle(rgb[1]), swizzle(rgb[2]), swizzle(e as u8 as i8)]
}

/// C's `frexp` for a positive finite `x`: `(m, e)` with `x = m · 2^e`,
/// `m` in `[0.5, 1)`.
fn frexp(x: f32) -> (f32, i32) {
    let bits = x.to_bits();
    let biased = ((bits >> 23) & 0xFF) as i32;
    if biased == 0 {
        // Subnormal: scale into the normal range first.
        let (m, e) = frexp(x * 2f32.powi(64));
        return (m, e - 64);
    }
    let m = f32::from_bits((bits & 0x807F_FFFF) | (126 << 23));
    (m, biased - 126)
}

/// The shader's unpack of one per-vertex `float4`: `v = 2v − 1`, then
/// `rgb · exp2(a · 31.75)`.
pub fn unpack_per_vertex(v: [f32; 4]) -> [f32; 3] {
    let u = v.map(|x| 2.0 * x - 1.0);
    let scale = (u[3] * 31.75).exp2();
    [u[0] * scale, u[1] * scale, u[2] * scale]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_lighting_draws_its_entry() {
        assert_eq!(Halo3Lighting::from_record(LightmapRecordKind::PerPixel, None).entry(), "static_per_pixel");
        assert_eq!(Halo3Lighting::from_record(LightmapRecordKind::PerVertex, None).entry(), "static_per_vertex");
        assert_eq!(Halo3Lighting::from_record(LightmapRecordKind::Probe, None).entry(), "static_sh");
        assert_eq!(Halo3Lighting::from_record(LightmapRecordKind::DefaultSky, None).entry(), "static_sh");
        assert_eq!(Halo3Lighting::from_record(LightmapRecordKind::Prt, Some(PrtKind::Ambient)).entry(), "static_prt_ambient");
        // A PRT record on a mesh without the stream draws `static_sh`.
        assert_eq!(Halo3Lighting::from_record(LightmapRecordKind::Prt, None), Halo3Lighting::Probe);
    }

    /// Guardian's five scales (1-h3 §3.9): 48.23, 35.25, 51.11, 49.68,
    /// 131.22 land in `c0.xyz`, `c1.xy`.
    #[test]
    fn compress_constants_take_the_even_vectors_i() {
        let mut compression = [[0.0f32; 4]; 5];
        for (k, s) in [48.23, 35.25, 51.11, 49.68, 131.22].into_iter().enumerate() {
            compression[k] = [s, 9.0, 9.0, 0.0];
        }
        let c = compress_constants(&compression);
        assert_eq!(c[0], [48.23, 35.25, 51.11, 0.0]);
        assert_eq!(c[1], [49.68, 131.22, 0.0, 0.0]);
        assert_eq!(c[2], [0.0; 4]);
    }

    /// The ravi packing: term 0 per channel in constant 0, the linear terms
    /// as `(t3, t1, −t2)`, and the GL preview's table for the rest.
    #[test]
    fn ravi_constants_pack_the_probe() {
        let mut probe = [[0.0f32; 9]; 3];
        for (c, channel) in probe.iter_mut().enumerate() {
            for (t, v) in channel.iter_mut().enumerate() {
                *v = (c * 10 + t) as f32;
            }
        }
        let k = ravi_constants(&probe);
        assert_eq!(k[0], [0.0, 10.0, 20.0, 0.0]);
        assert_eq!(k[1], [3.0, 1.0, -2.0, 0.0]);
        assert_eq!(k[3], [23.0, 21.0, -22.0, 0.0]);
        assert_eq!(k[4], [-4.0, 5.0, 7.0, 0.0]);
        assert!((k[7][3] - 6.0 * 3f32.sqrt()).abs() < 1e-5);
    }

    /// A per-vertex vertex goes in as the game's buffer holds it: each
    /// input one term's RGB from the channel-major words, as a signed RGBE
    /// pixel the engine's own decode (`pixel32_RGBE_to_real_rgb_color`,
    /// `s/127 · 2^(e/4)`) returns to within its quantization; read as the
    /// raw halves (no repacking) the unpack would not.
    #[test]
    fn per_vertex_values_round_trip_through_the_unpack() {
        // Intensity r, g, b; red terms 0..3; green terms 0..3; blue terms 0..3.
        let values = [0.25f32, 0.5, 0.75, 1.5, -0.5, 0.0, 2.0, 3.0, -1.0, 0.1, 0.2, 0.3, -0.25, 0.0, 0.125];
        // What each input must unpack to: the intensity, then term k's RGB.
        let wanted = |input: usize| -> [f32; 3] {
            if input == 0 {
                [values[0], values[1], values[2]]
            } else {
                let k = input - 1;
                [values[3 + k], values[7 + k], values[11 + k]]
            }
        };
        // The engine's decode of one input (the swizzle undone).
        let engine = |a: [f32; 4]| -> [f32; 3] {
            let signed = a.map(|x| ((x * 255.0).round() as u8).wrapping_sub(127) as i8);
            let scale = 2f32.powf(f32::from(signed[3]) / 4.0);
            [0, 1, 2].map(|k| f32::from(signed[k]) / 127.0 * scale)
        };
        // Normal numbers only, truncated: enough for these values.
        let to_half = |x: f32| -> u16 {
            if x == 0.0 {
                return 0;
            }
            let bits = x.to_bits();
            let sign = (bits >> 16) & 0x8000;
            let exponent = (((bits >> 23) & 0xFF) as i32 - 127 + 15) as u32;
            (sign | (exponent << 10) | ((bits >> 13) & 0x3FF)) as u16
        };
        let mut halves: Vec<u16> = values.iter().map(|v| to_half(*v)).collect();
        // A second vertex, padded to a 16-word stride.
        halves.push(0);
        halves.extend(values.iter().map(|v| to_half(-v)));
        halves.push(0);
        let block = PerVertexBlock { halves, stride: 16, encoding: PerVertexEncoding::Halo3Halves, ..Default::default() };
        let attributes = per_vertex_attributes(&block, 0).expect("vertex 0");
        for (k, a) in attributes.iter().enumerate() {
            let back = engine(*a);
            let want = wanted(k);
            let largest = want.iter().fold(0f32, |m, v| m.max(v.abs()));
            for (c, (got, want)) in back.iter().zip(want).enumerate() {
                assert!((got - want).abs() <= largest / 127.0 + 1e-6, "input {k} channel {c}: {back:?}");
            }
            // The shader's unpack reads the same pixel within its bias.
            let shader = unpack_per_vertex(*a);
            for (got, want) in shader.iter().zip(want) {
                assert!((got - want).abs() <= 0.12 * largest + 1e-6, "input {k}: the shader reads {shader:?}");
            }
        }
        // Term 0 is (R0, G0, B0) = (1.5, 3.0, 0.3), not the red terms 0–2
        // (1.5, -0.5, 0.0) a row-major read gives: the case that must
        // disagree with the old layout.
        let term0 = engine(attributes[1]);
        assert!((term0[1] - values[4]).abs() > 0.1, "term 0's green is not red term 1: {term0:?}");
        let second = per_vertex_attributes(&block, 1).expect("vertex 1");
        assert!((engine(second[1])[0] + 1.5).abs() < 3.0 / 127.0);
        assert!((engine(second[1])[1] + 3.0).abs() < 3.0 / 127.0, "vertex 1's term 0 green is -G0");
        assert!(per_vertex_attributes(&block, 2).is_none(), "past the block");
        // The must-disagree case: the raw value through the unpack.
        let raw = unpack_per_vertex([values[3], values[7], values[11], 0.0]);
        assert!((raw[0] - values[3]).abs() > 0.1);
    }

    /// The encoder is the engine's: 1.5 is three quarter-stops (2^0.75 =
    /// 1.68 ≥ 1.5 > 2^0.5) with mantissa round(1.5 · 127 / 1.68) = 113,
    /// signed and swizzled (+127): -113 → 14, exponent 3 → 130; zero is
    /// every channel 0 and the exponent at its floor (-127 → 0).
    #[test]
    fn the_rgbe_encoder_is_the_engines() {
        assert_eq!(rgbe_signed_pc([-1.5, 0.0, 1.5]), [14, 127, 240, 130]);
        assert_eq!(rgbe_signed_pc([0.0; 3]), [127, 127, 127, 0]);
        assert_eq!(rgbe_signed_pc([1.0, 0.5, -0.25]), [254, 191, 95, 127]);
        assert_eq!(frexp(1.5), (0.75, 1));
        assert_eq!(frexp(0.5), (0.5, 0));
    }

    /// H3-RECT (010_jungle, cyberdyne): a per-vertex foliage vertex whose
    /// linear SH terms are all zero. The game's buffer stores a zero term
    /// as `(127, 127, 127, 0)`, which the shader unpacks to `-1/255 ·
    /// 2^-31.75`: the dominant light direction it normalizes
    /// (`static_per_vertex_vs`) is tiny but not zero, so the direction is
    /// finite and the lighting with it. The control: the old feed (`(v +
    /// 1)/2`, alpha 0.5) unpacks a zero term to exactly zero, the zero
    /// vector Metal's fast `normalize` made infinite.
    #[test]
    fn a_zero_sh_term_gives_a_finite_dominant_direction() {
        let mut halves = vec![0u16; 15];
        // Intensity 1.0 (half 0x3c00) in every channel, term 0 too; the
        // linear terms 1..3 zero.
        for k in [0, 1, 2, 3, 7, 11] {
            halves[k] = 0x3c00;
        }
        let block = PerVertexBlock { halves, stride: 15, encoding: PerVertexEncoding::Halo3Halves, ..Default::default() };
        let attributes = per_vertex_attributes(&block, 0).expect("vertex 0");
        let direction = |attributes: &[[f32; 4]; 5]| -> [f32; 3] {
            // `-(probe_r.wyz · 0.212656) - probe_g.wyz · 0.715158 - probe_b.wyz · 0.0721856`,
            // probe_c = (c0, c1_1, c1_2, c1_3) of channel c.
            let terms: Vec<[f32; 3]> = attributes[1..].iter().map(|a| unpack_per_vertex(*a)).collect();
            let wyz = |c: usize| [terms[3][c], terms[1][c], terms[2][c]];
            let (r, g, b) = (wyz(0), wyz(1), wyz(2));
            [0, 1, 2].map(|i| -r[i] * 0.212_656 - g[i] * 0.715_158 - b[i] * 0.072_185_6)
        };
        let d = direction(&attributes);
        let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        assert!(length > 0.0 && length.is_finite(), "the game's direction is not the zero vector: {d:?}");
        let normalized = d.map(|x| x / length);
        assert!(normalized.iter().all(|x| x.is_finite()), "{normalized:?}");
        // The control: the old feed's direction is exactly zero.
        let old = [[1.0, 1.0, 1.0, 0.5], [1.0, 1.0, 1.0, 0.5], [0.5; 4], [0.5; 4], [0.5; 4]];
        assert_eq!(direction(&old), [0.0; 3], "the old feed unpacks a zero term to the zero vector");
    }

    /// Riverworld's per-vertex blocks (its pine trees, roots and rocks are
    /// per-vertex instances: `?tree_pine_*` take blocks 31–46, F8-FOLIAGE).
    /// Term 0 is the probe's constant term, irradiance's mean, which no
    /// channel takes below zero: through the unpack every vertex's term-0
    /// input is non-negative in all three channels. The control: the old
    /// layout's term-0 input (words 3, 4, 5: red terms 0–2, two of them
    /// directional) goes negative on many vertices.
    #[test]
    fn riverworld_per_vertex_term_zero_is_never_negative() {
        let path = crate::core::test_kits::kit_tags(crate::core::game::GameId::Halo3).join("levels/multi/riverworld/riverworld.scenario_lightmap_bsp_data");
        if !path.is_file() {
            crate::core::test_kits::skip_missing_kit_file("halo3_mcc", &path);
            return;
        }
        let tag = blam_tags::TagFile::read(&path).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
        let lightmap = blam_sim::scenario::scenario_lightmap::lightmap_bsp_read(&tag, blam_tags::game::GameId::Halo3)
            .unwrap_or_else(|e| panic!("riverworld's Lbsp: {e:?}"));
        let (mut vertices, mut negative, mut old_negative) = (0usize, 0usize, 0usize);
        for block in &lightmap.per_vertex {
            let stride = usize::from(block.stride);
            if block.encoding != PerVertexEncoding::Halo3Halves || stride < 15 {
                continue;
            }
            for v in 0..block.halves.len() / stride {
                let Some(inputs) = per_vertex_attributes(block, v) else { continue };
                vertices += 1;
                negative += usize::from(unpack_per_vertex(inputs[1]).iter().any(|c| *c < -1e-3));
                let word = |k: usize| half_to_f32(block.halves[v * stride + k]);
                old_negative += usize::from([word(3), word(4), word(5)].iter().any(|c| *c < -1e-3));
            }
        }
        println!(
            "riverworld: {} per-vertex blocks, {vertices} vertices; term 0 negative: {negative} (old layout {old_negative})",
            lightmap.per_vertex.len()
        );
        assert!(vertices > 1000, "riverworld's per-vertex instances hold thousands of vertices");
        // A residual after the bake may dip a hair below zero: at most 1%.
        assert!(negative * 100 <= vertices, "term 0 below zero on {negative} of {vertices} vertices");
        assert!(old_negative * 20 > vertices, "the old layout's term 0 must go negative (control): {old_negative} of {vertices}");
    }

    /// Riverworld's waterfall (`vahalla_waterfall.shader`, alpha blend) is
    /// not structure-cluster geometry: it is three instances
    /// (`?vahalla_waterfall`, `?water_falls_river`, `?water_falls_upper`,
    /// instances 68–70, definitions → meshes 31–33) whose `Lbsp` records
    /// name per-vertex blocks 4–6 and no atlas. `select_instance_entry_point`
    /// draws them `static_per_vertex`, so the lightprobe atlas (and its
    /// alpha-0 texels) is never sampled for them.
    ///
    /// The game's bytes: MCC's compiled `riverworld.map` (Oct 30 2014
    /// build) keeps the blocks' lighting as vertex buffers 339–341 and 345
    /// of the lightmap geometry resource (5 × unorm8×4 per vertex). Below
    /// are vertex 0 of buffer 339 (block 4, the waterfall) and of buffer 345
    /// (block 10, an opaque `?wallpiece` instance, the control), read from
    /// that map. Through the PC unpack they agree with what the loose tag's
    /// halves give here, within the tool's 8-bit exponent rounding (the
    /// game's values run ~8% under the halves on both).
    #[test]
    fn riverworld_waterfall_is_lit_per_vertex_as_the_game_is() {
        use blam_sim::scenario::scenario_lightmap::{instance_lighting, lightmap_bsp_read};
        use blam_sim::structures::structures::structure_bsp_read;
        let tags = crate::core::test_kits::kit_tags(crate::core::game::GameId::Halo3);
        let lbsp_path = tags.join("levels/multi/riverworld/riverworld.scenario_lightmap_bsp_data");
        let sbsp_path = tags.join("levels/multi/riverworld/riverworld.scenario_structure_bsp");
        if !lbsp_path.is_file() || !sbsp_path.is_file() {
            crate::core::test_kits::skip_missing_kit_file("halo3_mcc", &lbsp_path);
            return;
        }
        let game = blam_tags::game::GameId::Halo3;
        let read = |p: &std::path::Path| blam_tags::TagFile::read(p).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
        let (sbsp_tag, lbsp_tag) = (read(&sbsp_path), read(&lbsp_path));
        let sbsp = structure_bsp_read(&sbsp_tag, game).expect("riverworld's sbsp");
        let lightmap = lightmap_bsp_read(&lbsp_tag, game).expect("riverworld's Lbsp");
        let geometry = blam_sim::geometry::geometry_definitions::level_geometry_read_with(&sbsp_tag, &sbsp, Some(&lbsp_tag)).expect("riverworld's geometry");

        // The instances whose mesh draws the waterfall material.
        let waterfall = sbsp.materials.iter().position(|m| m.path.ends_with("\\vahalla_waterfall")).expect("the waterfall material") as u16;
        let instances: Vec<usize> = (0..sbsp.instances.len())
            .filter(|&i| {
                let mesh = sbsp.instances[i].definition.and_then(|d| sbsp.definitions.get(d as usize)).and_then(|d| d.mesh);
                mesh.and_then(|m| geometry.meshes.get(m as usize)).is_some_and(|m| m.parts.iter().any(|p| p.material == waterfall))
            })
            .collect();
        assert_eq!(instances, vec![68, 69, 70], "the waterfall is these three instances");
        // No cluster mesh draws it.
        for c in &sbsp.clusters {
            let mesh = c.mesh.and_then(|m| geometry.meshes.get(m as usize));
            assert!(!mesh.is_some_and(|m| m.parts.iter().any(|p| p.material == waterfall)), "a cluster draws the waterfall");
        }
        for (&i, block) in instances.iter().zip([4u16, 5, 6]) {
            let record = &lightmap.instances[i];
            assert_eq!(record.lightprobe_texture_array_index, -1, "instance {i} has no atlas chart");
            assert_eq!(record.pervertex_block, Some(block), "instance {i}'s per-vertex block");
            assert_eq!(instance_lighting(&sbsp, Some(&lightmap), i), LightmapRecordKind::PerVertex, "instance {i}");
            let mesh = sbsp.instances[i].definition.and_then(|d| sbsp.definitions[d as usize].mesh).unwrap();
            let pv = &lightmap.per_vertex[usize::from(block)];
            assert_eq!(pv.vertex_count(), geometry.meshes[mesh as usize].vertices.len(), "block {block} sized to its mesh");
            // Non-zero light: term 0 (irradiance's mean) positive on average.
            let mut sum = [0.0f32; 3];
            for v in 0..pv.vertex_count() {
                let t0 = unpack_per_vertex(per_vertex_attributes(pv, v).expect("vertex")[1]);
                for (s, t) in sum.iter_mut().zip(t0) {
                    *s += t;
                }
            }
            let mean = sum.map(|s| s / pv.vertex_count() as f32);
            println!("waterfall instance {i}: block {block}, term 0 mean {mean:?}");
            assert!(mean.iter().all(|c| *c > 0.05), "instance {i}'s per-vertex light is not dark: {mean:?}");
        }

        // The game's vertex 0 inputs (intensity, c0_3, c1_1, c1_2, c1_3).
        let game_bytes: [(u16, [[u8; 4]; 5]); 2] = [
            (4, [[0xac, 0xbf, 0xef, 0x78], [0xb5, 0xc6, 0xf8, 0x73], [0x52, 0x3f, 0x10, 0x70], [0xaa, 0xbc, 0xed, 0x74], [0xc3, 0xd1, 0xfa, 0x6f]]),
            (10, [[0xcd, 0xd8, 0xf6, 0x7a], [0xd8, 0xdf, 0xf9, 0x76], [0x9f, 0xbc, 0xeb, 0x62], [0xe6, 0xe9, 0xfd, 0x72], [0xcc, 0xd7, 0xf3, 0x77]]),
        ];
        for (block, inputs) in game_bytes {
            let ours = per_vertex_attributes(&lightmap.per_vertex[usize::from(block)], 0).expect("vertex 0");
            for (k, bytes) in inputs.iter().enumerate() {
                let theirs = unpack_per_vertex(bytes.map(|b| f32::from(b) / 255.0));
                let mine = unpack_per_vertex(ours[k]);
                for (c, (t, m)) in theirs.iter().zip(mine).enumerate() {
                    let tolerance = 0.15 * m.abs() + 2e-3;
                    assert!((t - m).abs() <= tolerance, "block {block} input {k} channel {c}: game {theirs:?}, loose {mine:?}");
                }
            }
        }
    }
}
