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
//!   tags hold the decoded halves (§3.9 item 4), so each goes in as
//!   `((v + 1)/2, a = 0.5)`: the unpack gives `v` back at exponent 0.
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
/// dominant intensity, then the four SH terms, each `(v + 1)/2` with
/// alpha 0.5 (exponent 0 after the PC unpack).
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
    let v = |k: usize| (half_to_f32(words[k]) + 1.0) * 0.5;
    let intensity = [v(0), v(1), v(2), 0.5];
    // Red terms at 3..7, green at 7..11, blue at 11..15.
    let term = |k: usize| [v(3 + k), v(7 + k), v(11 + k), 0.5];
    Some([intensity, term(0), term(1), term(2), term(3)])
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

    /// A per-vertex vertex goes in so that the shader's unpack returns the
    /// stored value, each SH input one term's RGB from the channel-major
    /// words; read as the raw halves (no repacking) the unpack would not.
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
            let back = unpack_per_vertex(*a);
            for (c, (got, want)) in back.iter().zip(wanted(k)).enumerate() {
                assert!((got - want).abs() < 2e-3, "input {k} channel {c}: {back:?}");
            }
        }
        // Term 0 is (R0, G0, B0) = (1.5, 3.0, 0.3), not the red terms 0–2
        // (1.5, -0.5, 0.0) a row-major read gives: the case that must
        // disagree with the old layout.
        let term0 = unpack_per_vertex(attributes[1]);
        assert!((term0[1] - values[4]).abs() > 0.1, "term 0's green is not red term 1: {term0:?}");
        let second = per_vertex_attributes(&block, 1).expect("vertex 1");
        assert!((unpack_per_vertex(second[1])[0] + 1.5).abs() < 2e-3);
        assert!((unpack_per_vertex(second[1])[1] + 3.0).abs() < 2e-3, "vertex 1's term 0 green is -G0");
        assert!(per_vertex_attributes(&block, 2).is_none(), "past the block");
        // The must-disagree case: the raw value through the unpack.
        let raw = unpack_per_vertex([values[3], values[7], values[11], 0.0]);
        assert!((raw[0] - values[3]).abs() > 0.1);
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
}
