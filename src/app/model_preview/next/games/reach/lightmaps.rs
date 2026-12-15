//! Reach's structure lighting as its passes read it (4-reach-digest.md
//! section 1a; kit `templated\lightmap_sampling.fx`, `templated\entry_points.fx`):
//! which entry a part lights with, the per-pixel dual-vMF decode and its
//! constant, and the per-vertex probe buffer and its constant.
//!
//! - **Per pixel** (`static_per_pixel`): per BSP the Lbsp's `light direction
//!   texture reference` (2D `dxn_mono_alpha`, read `.xyxy`: bandwidth in x,
//!   visibility in the second channel) and `light intensity texture
//!   reference` (3-layer `dxt5` array), bound as `lightprobe_dir_and_bandwidth_ps`
//!   and `lightprobe_hdr_color_ps`, and `p_lightmap_compress_constant_0.x` =
//!   `perpixel compression scalar` (`DecompressVMF`; its y and zw are the cloud
//!   scale and offset, commented out in `analytical_mask.fx`).
//! - **Per vertex** (`static_per_vertex`): `per_vertex_lightprobe_buffer`, a
//!   `ByteAddressBuffer` of 6-byte probes packed tight, read by
//!   `SV_VertexID − per_vertex_lighting_offset.x` (`fetch_stream`), with
//!   `per_vertex_lighting_offset.y` the `vertex buffer hdr scale`
//!   (`decompress_per_vertex_lighting_data`), and `g_direction_lut`
//!   (`rasterizer\direction_lut_1002`).
//! - **Probe** (`static_sh`): the four vMF constants from Lbsp `probes[]`.
//! - **No lightmap**: the mesh's `lighting policy`: 0 vertex colour
//!   (`static_per_vertex_color`), 1 single probe (`static_sh`), 2 PRT ambient
//!   (`static_prt_ambient`), 1-reach-level.md section 3.7.

/// How a Reach part is lit, from its lightmap record or its mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReachLighting {
    PerPixel,
    PerVertex,
    Probe,
    /// No lightmap: the mesh's `lighting policy` decides.
    Unlit(LightingPolicy),
}

/// A mesh's `lighting policy` (render geometry `meshes[]`), in its option
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightingPolicy {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    VertexColor,
    SingleProbe,
    #[allow(dead_code)]
    PrtAmbient,
}

impl LightingPolicy {
    /// The option at `index`; an index past the list is the single probe,
    /// the policy every kit mesh computes to (digest: "Policy is 0 on every
    /// mesh: compute").
    #[cfg(test)]
    pub fn from_index(index: usize) -> Self {
        match index {
            0 => Self::VertexColor,
            2 => Self::PrtAmbient,
            _ => Self::SingleProbe,
        }
    }
}

/// The two-pass entry a part draws in static lighting.
pub fn static_entry(lighting: ReachLighting) -> &'static str {
    match lighting {
        ReachLighting::PerPixel => "static_per_pixel",
        ReachLighting::PerVertex => "static_per_vertex",
        ReachLighting::Probe | ReachLighting::Unlit(LightingPolicy::SingleProbe) => "static_sh",
        ReachLighting::Unlit(LightingPolicy::VertexColor) => "static_per_vertex_color",
        ReachLighting::Unlit(LightingPolicy::PrtAmbient) => "static_prt_ambient",
    }
}

/// The single-pass twin MCC draws far instances and `cannot render two
/// pass` parts with (digest section 4: entries 18–21). Vertex colour and PRT
/// have none: they stay two-pass.
pub fn single_pass_entry(lighting: ReachLighting) -> Option<&'static str> {
    match lighting {
        ReachLighting::PerPixel => Some("single_pass_per_pixel"),
        ReachLighting::PerVertex => Some("single_pass_per_vertex"),
        ReachLighting::Probe | ReachLighting::Unlit(LightingPolicy::SingleProbe) => Some("single_pass_single_probe"),
        ReachLighting::Unlit(_) => None,
    }
}

/// `p_lightmap_compress_constant_0` for a BSP: the per-pixel compression
/// scalar in x; the rest is the cloud gel's (unused by the decode).
pub fn per_pixel_compress_constant(scalar: f32) -> [f32; 4] {
    [scalar, 0.0, 0.0, 0.0]
}

/// `per_vertex_lighting_offset` for a cluster or instance: the first raw
/// vertex of its probes in x, the BSP's `vertex buffer hdr scale` in y.
#[cfg(test)]
pub fn per_vertex_lighting_offset(first_vertex: u32, hdr_scale: f32) -> [f32; 4] {
    [first_vertex as f32, hdr_scale, 0.0, 0.0]
}

/// [`per_vertex_lighting_offset`] with the first probe's offset as a signed
/// value: `SV_VertexID − x` names the probe, and a draw whose vertices start
/// at 0 while its probes start at `k` sets `x = −k`.
pub fn per_vertex_lighting_offset_signed(x: f32, hdr_scale: f32) -> [f32; 4] {
    [x, hdr_scale, 0.0, 0.0]
}

/// `converted lightprobe[]` as `per_vertex_lightprobe_buffer` holds it: 6
/// bytes a probe, packed tight, `ceil(1.5 · N)` dwords (1-reach-level.md
/// section 3.4; probe `i` at bytes `6i..6i + 6`, as [`fetch_probe`] reads it).
#[cfg(test)]
pub fn pack_per_vertex_probes(probes: &[[u8; 6]]) -> Vec<u32> {
    let mut bytes: Vec<u8> = probes.iter().flatten().copied().collect();
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes.as_chunks::<4>().0.iter().map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]])).collect()
}

/// `fetch_stream` on the CPU (kit `lightmap_sampling.fx`, DX11 path): probe
/// `index`'s two vectors, as bytes (`vmf_light0`, `vmf_light1` with zw zero).
#[cfg(test)]
pub fn fetch_probe(buffer: &[u32], index: usize) -> Option<([u8; 4], [u8; 4])> {
    let unpack = |word: u32| word.to_le_bytes();
    // `UnpackUByte4(x).wzyx`: the bytes high to low.
    let part = index * 3 / 2;
    let [a0, a1, a2, a3] = unpack(*buffer.get(part)?);
    let seg0 = [a3, a2, a1, a0];
    let [b0, b1, b2, b3] = unpack(buffer.get(part + 1).copied().unwrap_or(0));
    let seg1 = [b3, b2, b1, b0];
    let (light0, light1) = if index % 2 == 1 {
        // `float4(seg0.yx, seg1.wz)`, `seg1.yxwz`.
        ([seg0[1], seg0[0], seg1[3], seg1[2]], [seg1[1], seg1[0], 0, 0])
    } else {
        // `seg0.wzyx`, `seg1.wzyx`.
        ([seg0[3], seg0[2], seg0[1], seg0[0]], [seg1[3], seg1[2], 0, 0])
    };
    Some((light0, light1))
}

/// `DecompressVMF` on the CPU: a per-pixel texel's dual vMF. `layers` are the
/// intensity array's three texels (RGBA in 0..1), `direction` the direction
/// map's (x the bandwidth, y the visibility mask: the shader reads `.xyxy`),
/// `scalar` the compression scalar.
#[cfg(test)]
pub fn decompress_vmf(layers: [[f32; 4]; 3], direction: [f32; 2], scalar: f32) -> [[f32; 4]; 4] {
    let [t0, t1, t2] = layers;
    let raw = [t0[3] * 2.0 - 1.0, t1[3] * 2.0 - 1.0, t2[3] * 2.0 - 1.0];
    let length = (raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2]).sqrt();
    let unit = raw.map(|axis| axis / length);
    let intensity = (-6.238_325 * direction[0]).exp();
    let first: [f32; 3] = std::array::from_fn(|c| (t0[c] + t1[c] * 2.0 - 1.0) * scalar * intensity);
    let second: [f32; 3] = std::array::from_fn(|c| t2[c] * scalar * intensity);
    [
        [unit[0], unit[1], unit[2], direction[1]],
        [first[0], first[1], first[2], length],
        [0.0, 0.0, 0.0, 1.0],
        [second[0], second[1], second[2], 0.0],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every probe comes back from where `fetch_stream` looks, odd and even,
    /// across dword edges; the buffer is `ceil(1.5 N)` dwords. The control: a
    /// packing with a 2-byte pad per probe (8 bytes) reads probe 1 wrong.
    #[test]
    fn per_vertex_probes_are_read_back_by_fetch_stream() {
        let probes: Vec<[u8; 6]> = (0..7u8).map(|i| std::array::from_fn(|b| i * 16 + b as u8 + 1)).collect();
        let buffer = pack_per_vertex_probes(&probes);
        assert_eq!(buffer.len(), (probes.len() * 3).div_ceil(2));
        for (index, probe) in probes.iter().enumerate() {
            let (light0, light1) = fetch_probe(&buffer, index).unwrap();
            assert_eq!(light0, [probe[0], probe[1], probe[2], probe[3]], "probe {index}");
            assert_eq!(light1, [probe[4], probe[5], 0, 0], "probe {index}");
        }
        let padded: Vec<u32> = probes
            .iter()
            .flat_map(|probe| [u32::from_le_bytes([probe[0], probe[1], probe[2], probe[3]]), u32::from_le_bytes([probe[4], probe[5], 0, 0])])
            .collect();
        assert_ne!(fetch_probe(&padded, 1).unwrap().0, [probes[1][0], probes[1][1], probes[1][2], probes[1][3]]);
    }

    /// A direction stored as +x decodes to unit +x with its length in the
    /// first lobe's w; bandwidth 0 keeps the colours at the scalar; a
    /// bandwidth dims them by `exp(-6.238325 b)`; the visibility rides the
    /// direction's w.
    #[test]
    fn the_dual_vmf_decodes_as_decompress_vmf() {
        let layers = [[0.5, 0.5, 0.5, 1.0], [0.5, 0.5, 0.5, 0.5], [0.25, 0.5, 1.0, 0.5]];
        let vmf = decompress_vmf(layers, [0.0, 0.75], 2.0);
        assert_eq!(vmf[0], [1.0, 0.0, 0.0, 0.75]);
        assert_eq!(vmf[1], [1.0, 1.0, 1.0, 1.0], "0.5 + 2·0.5 − 1 = 0.5, × 2");
        assert_eq!(vmf[3], [0.5, 1.0, 2.0, 0.0]);
        assert_eq!(vmf[2], [0.0, 0.0, 0.0, 1.0], "the cloud mask");
        let dimmed = decompress_vmf(layers, [0.5, 0.75], 2.0);
        assert!((dimmed[1][0] - (-6.238_325f32 * 0.5).exp()).abs() < 1e-6);
    }

    /// The lit entries by lighting kind and policy; vertex colour and PRT
    /// have no single-pass twin.
    #[test]
    fn entries_follow_the_lighting_kind() {
        assert_eq!(static_entry(ReachLighting::PerPixel), "static_per_pixel");
        assert_eq!(static_entry(ReachLighting::Unlit(LightingPolicy::from_index(0))), "static_per_vertex_color");
        assert_eq!(static_entry(ReachLighting::Unlit(LightingPolicy::from_index(1))), "static_sh");
        assert_eq!(static_entry(ReachLighting::Unlit(LightingPolicy::from_index(2))), "static_prt_ambient");
        assert_eq!(single_pass_entry(ReachLighting::PerVertex), Some("single_pass_per_vertex"));
        assert_eq!(single_pass_entry(ReachLighting::Unlit(LightingPolicy::PrtAmbient)), None);
        assert_eq!(per_vertex_lighting_offset(12, 3.5), [12.0, 3.5, 0.0, 0.0]);
    }
}
